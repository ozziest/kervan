//! `OpenSearch`: the search engine over OpenSearch's HTTP API (feature `opensearch`).
//!
//! - Each `SearchIndex` is an **alias** (`<prefix>-<name>`) pointing at one real index
//!   (`<alias>-<millis>`). Reindex fills a new real index and moves the alias in one step.
//! - Mapping is strict (`"dynamic": "strict"`): `fields` are `text`, `keys` and the id keep
//!   their type (`long`, `double`, `boolean`, else `keyword`). A field the mapping does not know
//!   is an error, not a silent new field.
//! - Date and time keys are stored as `long` (days since 1970-01-01, microseconds since midnight),
//!   so range filters work as numbers. A range query on a `keyword` field is refused when the
//!   cluster sets `search.allow_expensive_queries: false`; a `long` one never is.
//! - The search text goes into `multi_match` as a value (`operator: and`, `fuzziness: AUTO`
//!   unless `.exact()`). It is never parsed as Lucene syntax (`query_string`), so `*`, `AND`,
//!   `field:x` or a regex are plain words, not expensive or broken queries.
//! - TLS: rustls with the `ring` provider and the Mozilla root certificates (`webpki-roots`);
//!   certificates are always verified. A private CA is added with `ca_certificate_pem`.
//! - Timeouts: 2 s to connect, 5 s per request. Credentials (`https://user:pass@host`) are sent
//!   as basic auth and never logged.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Map, Value, json};

use super::{SearchDoc, SearchEngine, SearchError, SearchFilter, SearchFuture, SearchHits, SearchIndex, SearchQuery};
use crate::query::Op;
use crate::schema::{Column, ColumnType};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
/// How much of an error body ends up in a message.
const BODY_SNIPPET: usize = 300;

/// An OpenSearch cluster: `api.search_engine(OpenSearch::connect("https://localhost:9200")?)`.
#[derive(Clone)]
pub struct OpenSearch {
    client: reqwest::Client,
    /// `scheme://host:port`, without credentials or a trailing `/`.
    base: String,
    user: Option<(String, String)>,
    prefix: Option<String>,
    roots: Arc<rustls::RootCertStore>,
    wait_for_refresh: bool,
}

impl std::fmt::Debug for OpenSearch {
    // Credentials stay out of debug output.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenSearch")
            .field("base", &self.base)
            .field("prefix", &self.prefix)
            .finish_non_exhaustive()
    }
}

impl OpenSearch {
    /// `http(s)://[user:password@]host:port`. Opens no connection (the first request does).
    pub fn connect(url: &str) -> Result<Self, SearchError> {
        let parsed = reqwest::Url::parse(url).map_err(|e| SearchError::Rejected(format!("bad OpenSearch URL: {e}")))?;
        if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
            return Err(SearchError::Rejected("the OpenSearch URL must be http(s)://host[:port]".into()));
        }
        let user = match parsed.username() {
            "" => None,
            name => Some((decode(name), parsed.password().map(decode).unwrap_or_default())),
        };
        let host = parsed.host_str().unwrap_or_default();
        let base = match parsed.port() {
            Some(port) => format!("{}://{host}:{port}", parsed.scheme()),
            None => format!("{}://{host}", parsed.scheme()),
        };
        let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
        let roots = Arc::new(roots);
        Ok(Self { client: client(&roots)?, base, user, prefix: None, roots, wait_for_refresh: false })
    }

    /// Engine-side names become `<prefix>-<index name>`, so apps can share a cluster.
    pub fn index_prefix(mut self, prefix: &str) -> Self {
        self.prefix = Some(prefix.to_string());
        self
    }

    /// Trusts a private certificate authority too (PEM, one or more certificates).
    pub fn ca_certificate_pem(mut self, pem: &[u8]) -> Result<Self, SearchError> {
        let mut roots = (*self.roots).clone();
        let mut added = 0;
        for cert in rustls_pki_types_certs(pem)? {
            roots
                .add(cert)
                .map_err(|e| SearchError::Rejected(format!("bad CA certificate: {e}")))?;
            added += 1;
        }
        if added == 0 {
            return Err(SearchError::Rejected("no certificate in the CA PEM".into()));
        }
        self.roots = Arc::new(roots);
        self.client = client(&self.roots)?;
        Ok(self)
    }

    /// Every write waits until it is searchable (`refresh=wait_for`). For tests: it slows writes
    /// down to the refresh interval (1 s by default).
    pub fn wait_for_refresh(mut self) -> Self {
        self.wait_for_refresh = true;
        self
    }

    /// The alias searches use.
    fn alias(&self, index: &SearchIndex) -> String {
        match &self.prefix {
            Some(prefix) => format!("{prefix}-{}", index.name),
            None => index.name.to_string(),
        }
    }

    async fn call(&self, method: reqwest::Method, path: &str, body: Option<Body>) -> Result<(u16, Value), SearchError> {
        let mut request = self.client.request(method, format!("{}/{path}", self.base));
        if let Some((user, password)) = &self.user {
            request = request.basic_auth(user, Some(password));
        }
        request = match body {
            Some(Body::Json(value)) => request
                .header("content-type", "application/json")
                .body(value.to_string()),
            Some(Body::Lines(text)) => request
                .header("content-type", "application/x-ndjson")
                .body(text),
            None => request,
        };
        let response = request
            .send()
            .await
            .map_err(|e| SearchError::Unavailable(without_url(&e)))?;
        let status = response.status().as_u16();
        let text = response
            .text()
            .await
            .map_err(|e| SearchError::Unavailable(without_url(&e)))?;
        let value =
            if text.is_empty() { Value::Null } else { serde_json::from_str(&text).unwrap_or(Value::String(text)) };
        match status {
            429 | 500.. => Err(SearchError::Unavailable(format!("HTTP {status}: {}", snippet(&value)))),
            _ => Ok((status, value)),
        }
    }

    async fn ok(&self, method: reqwest::Method, path: &str, body: Option<Body>) -> Result<Value, SearchError> {
        let (status, value) = self.call(method, path, body).await?;
        if (200..300).contains(&status) {
            Ok(value)
        } else {
            Err(SearchError::Rejected(format!("HTTP {status}: {}", snippet(&value))))
        }
    }

    async fn create(&self, index: &SearchIndex, name: &str, alias: bool) -> Result<(), SearchError> {
        let mut body = json!({ "mappings": mapping(index) });
        if alias {
            body["aliases"] = json!({ self.alias(index): {} });
        }
        self.ok(reqwest::Method::PUT, name, Some(Body::Json(body)))
            .await
            .map(|_| ())
    }

    async fn bulk(&self, lines: String) -> Result<(), SearchError> {
        if lines.is_empty() {
            return Ok(());
        }
        let path = if self.wait_for_refresh { "_bulk?refresh=wait_for" } else { "_bulk" };
        let answer = self
            .ok(reqwest::Method::POST, path, Some(Body::Lines(lines)))
            .await?;
        if answer["errors"].as_bool() != Some(true) {
            return Ok(());
        }
        // A delete of a missing document is fine; anything else is reported.
        let failed = answer["items"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|item| {
                let (action, result) = item
                    .as_object()
                    .and_then(|o| o.iter().next())
                    .map(|(k, v)| (k.as_str(), v))
                    .unwrap_or(("", &Value::Null));
                let status = result["status"].as_u64().unwrap_or(0);
                !(200..300).contains(&status) && !(action == "delete" && status == 404)
            });
        match failed {
            Some(item) => Err(SearchError::Rejected(format!("bulk write failed: {}", snippet(item)))),
            None => Ok(()),
        }
    }
}

enum Body {
    Json(Value),
    Lines(String),
}

impl SearchEngine for OpenSearch {
    fn ping(&self) -> SearchFuture<'_, ()> {
        Box::pin(async move { self.ok(reqwest::Method::GET, "", None).await.map(|_| ()) })
    }

    fn ensure_index<'a>(&'a self, index: &'a SearchIndex) -> SearchFuture<'a, ()> {
        Box::pin(async move {
            let alias = self.alias(index);
            let (status, value) = self.call(reqwest::Method::HEAD, &alias, None).await?;
            match status {
                200 => Ok(()),
                404 => {
                    self.create(index, &format!("{alias}-{}", millis()), true)
                        .await
                }
                _ => Err(SearchError::Rejected(format!("HTTP {status}: {}", snippet(&value)))),
            }
        })
    }

    fn upsert<'a>(&'a self, index: &'a SearchIndex, docs: &'a [SearchDoc]) -> SearchFuture<'a, ()> {
        Box::pin(async move {
            self.bulk(index_lines(&self.alias(index), index, docs))
                .await
        })
    }

    fn remove<'a>(&'a self, index: &'a SearchIndex, ids: &'a [Value]) -> SearchFuture<'a, ()> {
        Box::pin(async move {
            let alias = self.alias(index);
            let mut lines = String::new();
            for id in ids {
                lines.push_str(&json!({ "delete": { "_index": alias, "_id": doc_id(id) } }).to_string());
                lines.push('\n');
            }
            self.bulk(lines).await
        })
    }

    fn search<'a>(&'a self, index: &'a SearchIndex, query: &'a SearchQuery) -> SearchFuture<'a, SearchHits> {
        Box::pin(async move {
            let body = search_body(index, query);
            let path = format!("{}/_search", self.alias(index));
            let answer = self
                .ok(reqwest::Method::POST, &path, Some(Body::Json(body)))
                .await?;
            let hits = &answer["hits"];
            let total = hits["total"]["value"].as_u64().unwrap_or(0);
            let ids = hits["hits"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|hit| hit["_source"].get("id").cloned())
                .collect();
            Ok(SearchHits { ids, total })
        })
    }

    fn begin_rebuild<'a>(&'a self, index: &'a SearchIndex) -> SearchFuture<'a, String> {
        Box::pin(async move {
            let name = format!("{}-{}", self.alias(index), millis());
            self.create(index, &name, false).await?;
            Ok(name)
        })
    }

    fn rebuild_upsert<'a>(
        &'a self,
        index: &'a SearchIndex,
        target: &'a str,
        docs: &'a [SearchDoc],
    ) -> SearchFuture<'a, ()> {
        Box::pin(async move { self.bulk(index_lines(target, index, docs)).await })
    }

    fn finish_rebuild<'a>(&'a self, index: &'a SearchIndex, target: &'a str) -> SearchFuture<'a, ()> {
        Box::pin(async move {
            let alias = self.alias(index);
            let (status, current) = self
                .call(reqwest::Method::GET, &format!("_alias/{alias}"), None)
                .await?;
            let mut actions = vec![json!({ "add": { "index": target, "alias": alias } })];
            if status == 200
                && let Some(old) = current.as_object()
            {
                for name in old.keys().filter(|n| n.as_str() != target) {
                    actions.push(json!({ "remove_index": { "index": name } }));
                }
            }
            if self.ok(reqwest::Method::GET, &alias, None).await.is_ok() && status == 404 {
                // A real index (not an alias) has the alias's name: it cannot be replaced safely.
                return Err(SearchError::Rejected(format!(
                    "`{alias}` is an index, not an alias; delete it and run reindex again"
                )));
            }
            self.ok(reqwest::Method::POST, "_aliases", Some(Body::Json(json!({ "actions": actions }))))
                .await
                .map(|_| ())
        })
    }

    fn check<'a>(&'a self, index: &'a SearchIndex) -> SearchFuture<'a, Vec<String>> {
        Box::pin(async move {
            let alias = self.alias(index);
            let (status, answer) = self
                .call(reqwest::Method::GET, &format!("{alias}/_mapping"), None)
                .await?;
            if status == 404 {
                return Ok(vec![format!("index `{alias}` does not exist (run `kervan search create`)")]);
            }
            if !(200..300).contains(&status) {
                return Err(SearchError::Rejected(format!("HTTP {status}: {}", snippet(&answer))));
            }
            let Some((_, found)) = answer.as_object().and_then(|o| o.iter().next()) else {
                return Ok(vec![format!("index `{alias}` has no mapping")]);
            };
            Ok(compare(&mapping(index), &found["mappings"]))
        })
    }
}

/// The mapping a definition asks for.
fn mapping(index: &SearchIndex) -> Value {
    let mut properties = Map::new();
    properties.insert("id".into(), json!({ "type": key_type(index.table.primary_key) }));
    for column in index.fields {
        properties.insert(column.name.into(), json!({ "type": "text" }));
    }
    for column in index.keys {
        properties.insert(column.name.into(), json!({ "type": key_type(*column) }));
    }
    json!({ "dynamic": "strict", "properties": properties })
}

fn key_type(column: Column) -> &'static str {
    match column.ty {
        ColumnType::Integer | ColumnType::BigInt => "long",
        ColumnType::Real => "double",
        ColumnType::Boolean => "boolean",
        ColumnType::Date | ColumnType::Time => "long",
        _ => "keyword",
    }
}

/// A key's value as the index stores it: dates and times as numbers (see the module notes),
/// everything else as the row has it. A value that does not parse stays as it is, so OpenSearch
/// refuses the document instead of indexing a wrong number.
fn stored(column: Column, value: &Value) -> Value {
    let Some(text) = value.as_str() else { return value.clone() };
    match column.ty {
        ColumnType::Date => crate::value::parse_date(text)
            .map(|day| {
                Value::from(
                    day.signed_duration_since(chrono::NaiveDate::default())
                        .num_days(),
                )
            })
            .unwrap_or_else(|| value.clone()),
        ColumnType::Time => crate::value::parse_time(text)
            .map(|at| {
                Value::from(
                    (at - chrono::NaiveTime::MIN)
                        .num_microseconds()
                        .unwrap_or_default(),
                )
            })
            .unwrap_or_else(|| value.clone()),
        _ => value.clone(),
    }
}

/// Differences between the wanted and the found mapping, one line each.
fn compare(wanted: &Value, found: &Value) -> Vec<String> {
    let mut problems = Vec::new();
    if found["dynamic"].as_str() != Some("strict") {
        problems.push("the mapping is not strict (`dynamic: strict`)".to_string());
    }
    let empty = Map::new();
    let have = found["properties"].as_object().unwrap_or(&empty);
    let want = wanted["properties"].as_object().unwrap_or(&empty);
    for (name, spec) in want {
        match have.get(name) {
            None => problems.push(format!("field `{name}` is missing")),
            Some(found) if found["type"] != spec["type"] => problems
                .push(format!("field `{name}` is {} in the engine, {} in the definition", found["type"], spec["type"])),
            Some(_) => {}
        }
    }
    for name in have.keys().filter(|n| !want.contains_key(*n)) {
        problems.push(format!("field `{name}` is in the engine but not in the definition"));
    }
    problems
}

/// The `_search` body. The text is a value inside `multi_match`, never query syntax. The handler
/// never sends a blank text (an empty `must` would match every document).
fn search_body(index: &SearchIndex, query: &SearchQuery) -> Value {
    let fields: Vec<String> = index
        .fields
        .iter()
        .map(|c| match index.weight(*c) {
            1 => c.name.to_string(),
            w => format!("{}^{w}", c.name),
        })
        .collect();
    // One clause per word, all required: every word must match, each in any field. (A single
    // `multi_match` with `operator: and` would need every word in the same field.) Words are
    // split on spaces only; the engine's analyzer splits each one as it split the documents.
    let words: Vec<Value> = query
        .text
        .split_whitespace()
        .map(|word| {
            let mut matching = json!({ "query": word, "fields": fields, "operator": "and" });
            if !index.exact {
                matching["fuzziness"] = json!("AUTO");
            }
            json!({ "multi_match": matching })
        })
        .collect();
    let mut filters: Vec<Value> = query
        .equals
        .iter()
        .map(|(column, value)| json!({ "term": { column.name: value } }))
        .collect();
    filters.extend(query.filter.as_ref().map(clause));
    // The asked order (missing and null last, as in the database), then relevance, then the id.
    let mut sort: Vec<Value> = query
        .sort
        .iter()
        .map(|(column, order)| {
            let order = match order {
                crate::query::Order::Asc => "asc",
                crate::query::Order::Desc => "desc",
            };
            json!({ column.name: { "order": order, "missing": "_last" } })
        })
        .collect();
    sort.push(json!({ "_score": "desc" }));
    sort.push(json!({ "id": "asc" }));
    json!({
        "from": query.from,
        "size": query.size,
        "track_total_hits": true,
        "_source": ["id"],
        "query": { "bool": { "must": words, "filter": filters } },
        "sort": sort,
    })
}

/// A `?q=` filter as an OpenSearch query, with SQL's meaning: a missing value matches only
/// `Null`, so every negative condition also requires the field to exist.
fn clause(filter: &SearchFilter) -> Value {
    match filter {
        SearchFilter::All(items) => json!({ "bool": { "filter": items.iter().map(clause).collect::<Vec<_>>() } }),
        SearchFilter::Any(items) => json!({ "bool": {
            "should": items.iter().map(clause).collect::<Vec<_>>(),
            "minimum_should_match": 1,
        } }),
        SearchFilter::Cond { column, op, values } => {
            let name = column.name;
            let values: Vec<Value> = values.iter().map(|v| stored(*column, v)).collect();
            let first = values.first().cloned().unwrap_or(Value::Null);
            let second = values.get(1).cloned().unwrap_or(Value::Null);
            let exists = json!({ "exists": { "field": name } });
            let not = |inner: Value| json!({ "bool": { "filter": [exists.clone()], "must_not": [inner] } });
            let range = |bounds: Value| json!({ "range": { name: bounds } });
            match op {
                Op::Null => json!({ "bool": { "must_not": [exists] } }),
                Op::NotNull => exists,
                Op::Eq => json!({ "term": { name: first } }),
                Op::NotEq => not(json!({ "term": { name: first } })),
                Op::Gt => range(json!({ "gt": first })),
                Op::Gte => range(json!({ "gte": first })),
                Op::Lt => range(json!({ "lt": first })),
                Op::Lte => range(json!({ "lte": first })),
                Op::In => json!({ "terms": { name: values } }),
                Op::NotIn => not(json!({ "terms": { name: values } })),
                Op::Between => range(json!({ "gte": first, "lte": second })),
                Op::NotBetween => not(range(json!({ "gte": first, "lte": second }))),
                // Never sent to an engine (KERVAN-E051): match nothing rather than guess.
                Op::Like | Op::NotLike | Op::ILike | Op::NotILike => {
                    json!({ "bool": { "must_not": [{ "match_all": {} }] } })
                }
            }
        }
    }
}

fn index_lines(target: &str, index: &SearchIndex, docs: &[SearchDoc]) -> String {
    let mut lines = String::new();
    for doc in docs {
        let mut source = doc.values.clone();
        for column in index.keys {
            if let Some(value) = source.get_mut(column.name) {
                *value = stored(*column, value);
            }
        }
        source.insert("id".into(), doc.id.clone());
        lines.push_str(&json!({ "index": { "_index": target, "_id": doc_id(&doc.id) } }).to_string());
        lines.push('\n');
        lines.push_str(&Value::Object(source).to_string());
        lines.push('\n');
    }
    lines
}

/// `_id` is a string: `7` → `"7"`, `"a-b"` → `"a-b"`.
fn doc_id(id: &Value) -> String {
    match id {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn client(roots: &rustls::RootCertStore) -> Result<reqwest::Client, SearchError> {
    // ring, the provider sqlx uses too. rustls marks it deprecated because ring has no
    // post-quantum key exchange; the provider that has one (aws-lc-rs) adds a C build.
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let tls = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| SearchError::Rejected(format!("TLS setup failed: {e}")))?
        .with_root_certificates(roots.clone())
        .with_no_client_auth();
    reqwest::Client::builder()
        .tls_backend_preconfigured(tls)
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(REQUEST_TIMEOUT)
        .build()
        .map_err(|e| SearchError::Rejected(format!("HTTP client setup failed: {e}")))
}

/// Certificates of a PEM text.
fn rustls_pki_types_certs(pem: &[u8]) -> Result<Vec<rustls::pki_types::CertificateDer<'static>>, SearchError> {
    use rustls::pki_types::pem::PemObject;
    rustls::pki_types::CertificateDer::pem_slice_iter(pem)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| SearchError::Rejected(format!("bad CA PEM: {e}")))
}

/// A reqwest error without the URL (it may carry credentials).
fn without_url(error: &reqwest::Error) -> String {
    let kind = if error.is_timeout() {
        "timed out"
    } else if error.is_connect() {
        "cannot connect"
    } else {
        "request failed"
    };
    let mut source = std::error::Error::source(error);
    let mut detail = String::new();
    while let Some(inner) = source {
        detail = inner.to_string();
        source = inner.source();
    }
    if detail.is_empty() { kind.to_string() } else { format!("{kind}: {detail}") }
}

fn snippet(value: &Value) -> String {
    let text = match value {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    text.chars().take(BODY_SNIPPET).collect()
}

fn decode(part: &str) -> String {
    // Userinfo is percent-encoded in a URL (`p%40ss` = `p@ss`).
    let bytes = part.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(byte) = u8::from_str_radix(&part[i + 1..i + 3], 16)
        {
            out.push(byte);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn millis() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::Table;

    const ID: Column = Column::new("posts", "id", ColumnType::BigInt);
    const USER: Column = Column::new("posts", "user_id", ColumnType::BigInt);
    const TITLE: Column = Column::new("posts", "title", ColumnType::Text);
    const TABLE: Table = Table::new("posts", ID, &[ID, USER, TITLE]);
    const INDEX: SearchIndex = SearchIndex::new("posts", &TABLE)
        .fields(&[TITLE])
        .keys(&[USER]);

    #[test]
    fn the_text_is_a_value_never_syntax() {
        let query = SearchQuery {
            text: "title:x OR /.*/ \"} *".into(),
            equals: vec![(USER, 7.into())],
            filter: None,
            sort: Vec::new(),
            from: 20,
            size: 10,
        };
        let body = search_body(&INDEX, &query);
        let words = body["query"]["bool"]["must"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let sent: Vec<&str> = words
            .iter()
            .filter_map(|w| w["multi_match"]["query"].as_str())
            .collect();
        assert_eq!(sent, ["title:x", "OR", "/.*/", "\"}", "*"], "each word a plain value of its own clause");
        assert_eq!(words[0]["multi_match"]["fuzziness"], "AUTO");
        assert_eq!(words[0]["multi_match"]["fields"], json!(["title"]));
        assert!(!body.to_string().contains("query_string"));
        assert_eq!(body["sort"], json!([{ "_score": "desc" }, { "id": "asc" }]), "relevance by default");
        let sorted = SearchQuery { sort: vec![(USER, crate::query::Order::Desc)], ..query.clone() };
        assert_eq!(
            search_body(&INDEX, &sorted)["sort"],
            json!([{ "user_id": { "order": "desc", "missing": "_last" } }, { "_score": "desc" }, { "id": "asc" }])
        );
        assert_eq!(body["query"]["bool"]["filter"][0], json!({ "term": { "user_id": 7 } }));
        assert_eq!((body["from"].clone(), body["size"].clone()), (json!(20), json!(10)));
        assert!(search_body(&INDEX.exact(), &query)["query"]["bool"]["must"][0]["multi_match"]["fuzziness"].is_null());
        let weighted = INDEX.weights(&[(TITLE, 3)]);
        assert_eq!(
            search_body(&weighted, &query)["query"]["bool"]["must"][0]["multi_match"]["fields"],
            json!(["title^3"])
        );
    }

    #[test]
    fn a_negative_filter_needs_the_value_like_sql() {
        let cond = |op, values: Vec<Value>| SearchFilter::Cond { column: USER, op, values };
        assert_eq!(
            clause(&cond(Op::NotEq, vec![7.into()])),
            json!({ "bool": { "filter": [{ "exists": { "field": "user_id" } }], "must_not": [{ "term": { "user_id": 7 } }] } })
        );
        assert_eq!(
            clause(&cond(Op::Between, vec![1.into(), 5.into()])),
            json!({ "range": { "user_id": { "gte": 1, "lte": 5 } } })
        );
        let any = clause(&SearchFilter::Any(vec![cond(Op::Null, vec![]), cond(Op::In, vec![1.into(), 2.into()])]));
        assert_eq!(any["bool"]["minimum_should_match"], 1);
        assert_eq!(any["bool"]["should"][1], json!({ "terms": { "user_id": [1, 2] } }));
    }

    #[test]
    fn strict_mapping_and_check() {
        let wanted = mapping(&INDEX);
        assert_eq!(wanted["dynamic"], "strict");
        assert_eq!(wanted["properties"]["title"]["type"], "text");
        assert_eq!(wanted["properties"]["user_id"]["type"], "long");
        assert!(compare(&wanted, &wanted).is_empty());
        let mut found = wanted.clone();
        found["properties"]["title"]["type"] = json!("keyword");
        found["properties"]["extra"] = json!({ "type": "text" });
        assert_eq!(compare(&wanted, &found).len(), 2);
    }

    #[test]
    fn credentials_leave_the_url() {
        let engine = OpenSearch::connect("https://admin:p%40ss@search.local:9200/").unwrap();
        assert_eq!(engine.base, "https://search.local:9200");
        assert_eq!(engine.user, Some(("admin".into(), "p@ss".into())));
        assert!(!format!("{engine:?}").contains("p@ss"));
        assert!(OpenSearch::connect("ftp://x").is_err());
        assert_eq!(engine.index_prefix("blog").alias(&INDEX), "blog-posts");
        assert_eq!(doc_id(&json!(7)), "7");
        assert_eq!(doc_id(&json!("a")), "a");
    }
}
