//! What `Api::build()` checks about each auth:
//!
//! | Code | Problem |
//! |---|---|
//! | KERVAN-E030 | a route method called twice |
//! | KERVAN-E070 | the name is not one lowercase segment, two auths share it, or a reason is empty |
//! | KERVAN-E071 | an auth middleware names an auth the app does not define |
//! | KERVAN-E072 | cookies without CSRF protection: neither `.trusted_origins(..)` nor `.csrf_disabled(reason)`; `SameSite=None` without `Secure` |
//! | KERVAN-E073 | unusable JWT keys (short HS256 secret, unreadable PEM, a JWKS URL that is not https) |
//! | KERVAN-E074 | an `AuthUsers` or `SessionTable` column that is not in its table or has the wrong type |
//! | KERVAN-E075 | a route or setting the guard cannot serve |

use super::AuthParts;
use super::guard::Carrier;
use super::resource::{RouteKind, RouteSpec};
use crate::error::BuildError;
use crate::schema::{Column, ColumnType, Table};

fn error(code: &'static str, at: &str, message: impl Into<String>, fix: impl Into<String>) -> BuildError {
    BuildError::new(code, at, message, fix)
}

fn plain_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

fn texty(ty: &ColumnType) -> bool {
    matches!(ty, ColumnType::Text | ColumnType::Varchar(_))
}

/// A column of `table` of a fitting type and nullability.
fn column_check(
    at: &str,
    table: &Table,
    role: &str,
    column: Column,
    fits: impl Fn(&ColumnType) -> bool,
    wanted: &str,
    nullable: Option<bool>,
) -> Option<BuildError> {
    if table.find(column.name).is_none() || column.table != table.name {
        return Some(error(
            "KERVAN-E074",
            at,
            format!("{role}: {} is not a column of {}.", column.qualified(), table.name),
            format!("use a column of {}.", table.name),
        ));
    }
    if !fits(&column.ty) {
        return Some(error(
            "KERVAN-E074",
            at,
            format!("{role}: {} is {:?}; it must be {wanted}.", column.qualified(), column.ty),
            "change the column in a migration, then run `kervan schema pull`.",
        ));
    }
    match nullable {
        Some(true) if !column.nullable => Some(error(
            "KERVAN-E074",
            at,
            format!("{role}: {} must be nullable.", column.qualified()),
            "drop NOT NULL in a migration, then run `kervan schema pull`.",
        )),
        _ => None,
    }
}

pub(crate) fn auth<S: Send + Sync + 'static>(
    parts: &AuthParts,
    specs: &[RouteSpec<S>],
    earlier: &[&'static str],
) -> Vec<BuildError> {
    let at = format!("auth {}", parts.name);
    let at = at.as_str();
    let guard = &parts.guard;
    let mut out = Vec::new();

    if !plain_name(parts.name) {
        out.push(error(
            "KERVAN-E070",
            at,
            format!("the auth name `{}` is not one lowercase path segment.", parts.name),
            "use letters, digits, `-` and `_`, e.g. `api.auth(\"auth\", guard)`.",
        ));
    }
    if earlier.contains(&parts.name) {
        out.push(error("KERVAN-E070", at, "two auths have this name.", "give each `api.auth(..)` its own name."));
    }
    for (setting, reason) in
        [(".insecure_cookies(..)", guard.insecure_reason), (".csrf_disabled(..)", guard.csrf_disabled)]
    {
        if reason.is_some_and(|r| r.trim().is_empty()) {
            out.push(error("KERVAN-E070", at, format!("{setting} has an empty reason."), "write why, in a sentence."));
        }
    }

    for spec in specs.iter().filter(|s| s.calls > 1) {
        out.push(error(
            "KERVAN-E030",
            at,
            format!("`{}()` is called {} times.", spec.kind.method_name(), spec.calls),
            "write one statement per route and chain its settings on it.",
        ));
    }

    // E072: cookies and CSRF.
    if guard.uses_cookies() && guard.trusted_origins.is_empty() && guard.csrf_disabled.is_none() {
        out.push(error(
            "KERVAN-E072",
            at,
            "the guard uses cookies, which browsers send from any site, but has no CSRF protection.",
            "add `.trusted_origins([\"https://app.example.com\"])` (your app's origins), or `.csrf_disabled(\"<why>\")`.",
        ));
    }
    if guard.uses_cookies() && guard.cookies.same_site == super::SameSite::None && !guard.cookies.secure {
        out.push(error(
            "KERVAN-E072",
            at,
            "`SameSite=None` cookies without `Secure` are refused by browsers.",
            "drop `.insecure_cookies(..)`, or use `SameSite::Lax`.",
        ));
    }
    for origin in &guard.trusted_origins {
        if !(origin.starts_with("https://") || origin.starts_with("http://")) || origin.trim_end_matches('/') != *origin
        {
            out.push(error(
                "KERVAN-E072",
                at,
                format!("`{origin}` is not an origin."),
                "write scheme and host (and port), no path: `https://app.example.com`.",
            ));
        }
    }

    // E073: JWT keys.
    #[cfg(feature = "jwt")]
    if let Carrier::Jwt { keys, .. } = &guard.carrier
        && let Some(problem) = keys.problem()
    {
        out.push(error("KERVAN-E073", at, problem.to_string(), "fix the key (see the guide for agents, llm/auth.md)."));
    }

    // E074: columns.
    if let Some(users) = &parts.users {
        let table = users.table;
        out.extend(column_check(at, table, "AuthUsers.login", users.login, texty, "text", None));
        out.extend(column_check(at, table, "AuthUsers.password", users.password, texty, "text", None));
        if let Some(column) = users.verified_at {
            out.extend(column_check(
                at,
                table,
                "AuthUsers.verified_at",
                column,
                |t| *t == ColumnType::Timestamp,
                "a Timestamp",
                Some(true),
            ));
        }
    }
    if let Some(sessions) = guard.store.as_ref().and_then(super::Store::session_table) {
        let table = sessions.table;
        for (role, column) in sessions.columns() {
            let role = format!("SessionTable.{role}");
            let check = match role.as_str() {
                "SessionTable.created_at" => {
                    column_check(at, table, &role, column, |t| *t == ColumnType::Timestamp, "a Timestamp", None)
                }
                "SessionTable.expires_at" | "SessionTable.used_at" => {
                    column_check(at, table, &role, column, |t| *t == ColumnType::Timestamp, "a Timestamp", Some(true))
                }
                "SessionTable.label" => column_check(at, table, &role, column, texty, "text", Some(true)),
                "SessionTable.user_id" => match &parts.users {
                    Some(users) => {
                        let pk = users.table.primary_key.ty;
                        column_check(at, table, &role, column, move |t| *t == pk, "the users primary key's type", None)
                    }
                    None => column_check(at, table, &role, column, |_| true, "", None),
                },
                _ => column_check(at, table, &role, column, texty, "text", None),
            };
            out.extend(check);
        }
    }

    // E075: what the guard can serve.
    let needs = |message: String, fix: &str| error("KERVAN-E075", at, message, fix.to_string());
    let is_jwt = !guard.is_api_key() && !matches!(guard.carrier, Carrier::SessionCookie { .. } | Carrier::Bearer);
    if guard.refresh.is_some() && !matches!(guard.carrier, Carrier::Bearer) && !is_jwt {
        out.push(needs(
            "`.refresh(..)` on a guard that is not `bearer` or `jwt`.".into(),
            "remove it: sessions last their `.ttl(..)`.",
        ));
    }
    if guard.store.is_none() && (guard.refresh.is_some() || specs.iter().any(|s| needs_store(s.kind))) {
        out.push(needs(
            "the guard has no store, but its refresh tokens or routes keep entries.".into(),
            "add `.store(Store::table(SESSIONS))` (or `Store::redis(..)`).",
        ));
    }
    for spec in specs {
        let route = spec.kind.method_name();
        let key_route = matches!(spec.kind, RouteKind::CreateKey | RouteKind::Keys | RouteKind::DeleteKey);
        if key_route != guard.is_api_key() && (key_route || !matches!(spec.kind, RouteKind::Logout)) {
            out.push(needs(
                if key_route {
                    format!("`{route}()` manages API keys, but this guard is not `Guard::api_key`.")
                } else {
                    format!("`{route}()` on an API key guard: keys are created with `create_key()`, not by signing in.")
                },
                "put the route on an auth of the right guard.",
            ));
        }
        if needs_users(spec.kind) && parts.users.is_none() {
            out.push(needs(
                format!("`{route}()` reads users, but the auth has no `.users(..)`."),
                "add `auth.users(USERS);`.",
            ));
        }
        if issues(spec.kind) && !guard.can_issue() && !guard.is_api_key() {
            out.push(needs(
                format!("`{route}()` hands out tokens, but the guard's JWT keys only verify."),
                "use keys that can sign (`JwtKeys::hs256`, `eddsa_pem`, `es256_pem`), or remove the route.",
            ));
        }
        if spec.kind == RouteKind::Refresh && guard.refresh.is_none() {
            out.push(needs(
                "`refresh()` on a guard without `.refresh(..)`.".into(),
                "add `.refresh(Refresh::rotating(..))` to the guard.",
            ));
        }
        if (matches!(spec.kind, RouteKind::SendVerification | RouteKind::VerifyEmail) || spec.require_verified)
            && parts.users.is_some_and(|u| u.verified_at.is_none())
        {
            out.push(needs(
                format!("`{route}()` needs `AuthUsers.verified_at`."),
                "set `verified_at: Some(users::EMAIL_VERIFIED_AT)` (a nullable timestamp).",
            ));
        }
        if matches!(spec.kind, RouteKind::PasswordForgot | RouteKind::SendVerification) && spec.send.is_none() {
            out.push(needs(
                format!("`{route}()` makes a token to mail, but has no `.send_with(..)`."),
                "add `.send_with(mail_token)`: `async fn mail_token(mail: TokenMail) -> TaskResult`.",
            ));
        }
        if spec.kind == RouteKind::Register
            && let Some(users) = &parts.users
        {
            for column in spec.form.fillable_columns() {
                if *column == users.password || *column == users.login || users.verified_at == Some(*column) {
                    out.push(needs(
                        format!("`register().fillable(..)` lists {}; the auth sets it.", column.qualified()),
                        "remove it from fillable.",
                    ));
                }
            }
        }
    }
    out
}

fn needs_users(kind: RouteKind) -> bool {
    !matches!(kind, RouteKind::Logout | RouteKind::LogoutEverywhere | RouteKind::Sessions | RouteKind::EndSession)
        && !matches!(kind, RouteKind::CreateKey | RouteKind::Keys | RouteKind::DeleteKey)
}

fn needs_store(kind: RouteKind) -> bool {
    !matches!(kind, RouteKind::Me | RouteKind::Login | RouteKind::Register)
}

fn issues(kind: RouteKind) -> bool {
    matches!(kind, RouteKind::Login | RouteKind::Register | RouteKind::Refresh)
}

#[cfg(test)]
mod tests {
    use super::plain_name;

    #[test]
    fn names() {
        assert!(plain_name("auth"));
        assert!(plain_name("api-keys"));
        assert!(!plain_name("Auth"));
        assert!(!plain_name("a/b"));
        assert!(!plain_name(""));
    }
}
