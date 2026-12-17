//! `Store::redis(..)`. Keys (`<ns>` is the store's namespace):
//!
//! - `<ns>-auth:t:<digest>`: the entry as JSON, expiring with the token;
//! - `<ns>-auth:used:<digest>`: set once (`SET NX`) when a one-use token is used;
//! - `<ns>-auth:f:<family>` and `<ns>-auth:u:<user id>`: sets of digests, to end a sign-in or
//!   every sign-in of a user.

use serde_json::{Value, json};

use super::{Entry, Kind, id_text};
use crate::error::Halt;
use crate::redis::RedisStore;
use crate::value::{format_timestamp, parse_timestamp};

fn key(store: &RedisStore, part: &str, name: &str) -> String {
    format!("{}-auth:{part}:{name}", store.namespace_name())
}

fn failed(e: redis::RedisError) -> Halt {
    Halt::internal(format!("auth store: Redis failed: {e}"))
}

fn encode(entry: &Entry) -> String {
    json!({
        "kind": entry.kind.as_str(),
        "user_id": entry.user_id,
        "family": entry.family,
        "label": entry.label,
        "created_at": format_timestamp(&entry.created_at),
        "expires_at": entry.expires_at.as_ref().map(format_timestamp),
    })
    .to_string()
}

fn decode(hash: &str, text: &str, used: bool) -> Option<Entry> {
    let v: Value = serde_json::from_str(text).ok()?;
    let time = |name: &str| v[name].as_str().and_then(parse_timestamp);
    Some(Entry {
        kind: Kind::parse(v["kind"].as_str()?)?,
        hash: hash.to_string(),
        user_id: v["user_id"].clone(),
        family: v["family"].as_str()?.to_string(),
        label: v["label"].as_str().map(str::to_string),
        created_at: time("created_at")?,
        expires_at: time("expires_at"),
        used_at: used.then(crate::value::now),
    })
}

pub(super) async fn insert(store: &RedisStore, entry: &Entry) -> Result<(), Halt> {
    let token = key(store, "t", &entry.hash);
    let family = key(store, "f", &entry.family);
    let user = key(store, "u", &id_text(&entry.user_id));
    let mut pipe = redis::pipe();
    pipe.atomic();
    match entry.seconds_left() {
        Some(seconds) => pipe
            .cmd("SET")
            .arg(&token)
            .arg(encode(entry))
            .arg("EX")
            .arg(seconds)
            .ignore(),
        None => pipe.cmd("SET").arg(&token).arg(encode(entry)).ignore(),
    };
    for set in [&family, &user] {
        pipe.cmd("SADD").arg(set).arg(&entry.hash).ignore();
        match entry.seconds_left() {
            // The set lives as long as its longest entry.
            Some(seconds) => {
                pipe.cmd("EXPIRE").arg(set).arg(seconds).arg("NX").ignore();
                pipe.cmd("EXPIRE").arg(set).arg(seconds).arg("GT").ignore();
            }
            None => {
                pipe.cmd("PERSIST").arg(set).ignore();
            }
        }
    }
    pipe.query_async::<()>(&mut store.connection())
        .await
        .map_err(failed)
}

pub(super) async fn find(store: &RedisStore, kind: Kind, hash: &str) -> Result<Option<Entry>, Halt> {
    let (text, used): (Option<String>, bool) = redis::pipe()
        .cmd("GET")
        .arg(key(store, "t", hash))
        .cmd("EXISTS")
        .arg(key(store, "used", hash))
        .query_async(&mut store.connection())
        .await
        .map_err(failed)?;
    Ok(text
        .and_then(|t| decode(hash, &t, used))
        .filter(|e| e.kind == kind))
}

pub(super) async fn consume(store: &RedisStore, kind: Kind, hash: &str) -> Result<bool, Halt> {
    let Some(entry) = find(store, kind, hash).await? else { return Ok(false) };
    let seconds = entry.seconds_left().unwrap_or(30 * 24 * 3600);
    let set: Option<String> = redis::cmd("SET")
        .arg(key(store, "used", hash))
        .arg(1)
        .arg("NX")
        .arg("EX")
        .arg(seconds)
        .query_async(&mut store.connection())
        .await
        .map_err(failed)?;
    Ok(set.is_some())
}

async fn delete_hashes(store: &RedisStore, hashes: &[String]) -> Result<(), Halt> {
    if hashes.is_empty() {
        return Ok(());
    }
    let mut pipe = redis::pipe();
    for hash in hashes {
        pipe.cmd("DEL")
            .arg(key(store, "t", hash))
            .arg(key(store, "used", hash))
            .ignore();
    }
    pipe.query_async::<()>(&mut store.connection())
        .await
        .map_err(failed)
}

async fn members(store: &RedisStore, set: &str) -> Result<Vec<String>, Halt> {
    redis::cmd("SMEMBERS")
        .arg(set)
        .query_async(&mut store.connection())
        .await
        .map_err(failed)
}

pub(super) async fn delete_family(store: &RedisStore, family: &str) -> Result<(), Halt> {
    let set = key(store, "f", family);
    let hashes = members(store, &set).await?;
    delete_hashes(store, &hashes).await?;
    redis::cmd("DEL")
        .arg(&set)
        .query_async::<()>(&mut store.connection())
        .await
        .map_err(failed)
}

pub(super) async fn list_user(store: &RedisStore, user_id: &Value) -> Result<Vec<Entry>, Halt> {
    let hashes = members(store, &key(store, "u", &id_text(user_id))).await?;
    let mut out = Vec::new();
    for hash in hashes {
        for kind in [Kind::Session, Kind::Access, Kind::Refresh, Kind::Reset, Kind::Verify, Kind::ApiKey] {
            if let Some(entry) = find(store, kind, &hash).await? {
                out.push(entry);
                break;
            }
        }
    }
    Ok(out)
}

pub(super) async fn delete_user(store: &RedisStore, user_id: &Value, kinds: &[Kind]) -> Result<(), Halt> {
    let entries = list_user(store, user_id).await?;
    let hashes: Vec<String> = entries
        .into_iter()
        .filter(|e| kinds.contains(&e.kind))
        .map(|e| e.hash)
        .collect();
    delete_hashes(store, &hashes).await?;
    if !hashes.is_empty() {
        redis::cmd("SREM")
            .arg(key(store, "u", &id_text(user_id)))
            .arg(&hashes)
            .query_async::<()>(&mut store.connection())
            .await
            .map_err(failed)?;
    }
    Ok(())
}
