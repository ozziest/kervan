use crate::http::Request;

/// Most parts one scope may have.
const MAX_PARTS: usize = 8;

/// Who shares a cached response: the parts of the request that go into the cache key. Defined
/// once, as a `const`, and registered with `Api::cache_scopes(default, others)`.
///
/// ```ignore
/// pub const PER_USER: CacheScope = CacheScope::new("per_user")
///     .cookie("session")
///     .header("authorization")
///     .header("accept-language");
/// pub const PER_TENANT: CacheScope = CacheScope::new("per_tenant").from("tenant", tenant_of);
/// pub const EVERYONE: CacheScope = CacheScope::new("everyone");   // no part: everyone shares
///
/// api.cache_store(MemoryStore::new()).cache_scopes(PER_USER, [PER_TENANT, EVERYONE]);
/// posts.paginate(..).cache(Cache::ttl(300));                       // the default scope
/// tags.list_all().cache(Cache::ttl(600).scope(EVERYONE));
/// ```
///
/// Nothing goes into the key unless a scope names it: no header, cookie or address is added by
/// Kervan. Only what the request asks for is always there: the method, the path and the query
/// string. A scope without parts is shared by every client.
#[derive(Clone, Copy)]
pub struct CacheScope {
    pub(crate) name: &'static str,
    parts: [Option<ScopePart>; MAX_PARTS],
}

#[derive(Clone, Copy)]
enum ScopePart {
    Header(&'static str),
    Cookie(&'static str),
    Ip,
    /// The name (for `--explain`) and the function.
    From(&'static str, fn(&Request) -> Option<String>),
}

impl CacheScope {
    /// A scope with no parts yet. The name is part of every key, so two scopes never share an
    /// entry; it shows in `--explain`.
    pub const fn new(name: &'static str) -> Self {
        Self { name, parts: [None; MAX_PARTS] }
    }

    /// The value of this request header (all its values, in order). A missing header is an
    /// empty value: every request without it shares one entry.
    pub const fn header(self, name: &'static str) -> Self {
        self.with(ScopePart::Header(name))
    }

    /// The value of this one cookie (not the whole `Cookie` header, so other cookies do not
    /// split the entries). A missing cookie is an empty value.
    pub const fn cookie(self, name: &'static str) -> Self {
        self.with(ScopePart::Cookie(name))
    }

    /// The client address (`Request::client_ip`). A missing address is an empty value.
    pub const fn ip(self) -> Self {
        self.with(ScopePart::Ip)
    }

    /// A value your function reads from the request, e.g. what a middleware stored with
    /// `insert_extension`: `.from("tenant", tenant_of)`. The name shows in `--explain` (a
    /// function pointer has none of its own). `None` means "do not cache this request": the
    /// response is neither read from nor written to the cache (`X-Kervan-Cache: Bypass`).
    pub const fn from(self, name: &'static str, part: fn(&Request) -> Option<String>) -> Self {
        self.with(ScopePart::From(name, part))
    }

    const fn with(mut self, part: ScopePart) -> Self {
        let mut i = 0;
        while i < MAX_PARTS {
            if self.parts[i].is_none() {
                self.parts[i] = Some(part);
                return self;
            }
            i += 1;
        }
        panic!("a CacheScope has at most 8 parts")
    }

    pub fn name(&self) -> &'static str {
        self.name
    }

    fn parts(&self) -> impl Iterator<Item = &ScopePart> {
        self.parts.iter().flatten()
    }

    /// This request's values, in order; `None` when a `.from(..)` part says not to cache.
    pub(crate) fn values(&self, req: &Request) -> Option<Vec<String>> {
        let mut values = Vec::new();
        for part in self.parts() {
            match part {
                ScopePart::Header(name) => values.push(req.header_values(name).join("\n")),
                ScopePart::Cookie(name) => values.push(req.cookie_values(name).join("\n")),
                ScopePart::Ip => values.push(req.client_ip().map(|ip| ip.to_string()).unwrap_or_default()),
                ScopePart::From(_, part) => values.push(part(req)?),
            }
        }
        Some(values)
    }

    /// `per_user (cookie session, header authorization)`, for `--explain`.
    pub fn describe(&self) -> String {
        let parts: Vec<String> = self
            .parts()
            .map(|part| match part {
                ScopePart::Header(name) => format!("header {name}"),
                ScopePart::Cookie(name) => format!("cookie {name}"),
                ScopePart::Ip => "ip".to_string(),
                ScopePart::From(name, _) => format!("from {name}"),
            })
            .collect();
        if parts.is_empty() {
            format!("{} (no parts: shared by every client)", self.name)
        } else {
            format!("{} ({})", self.name, parts.join(", "))
        }
    }

    /// Problems with the parts' names: a header or cookie name no request can carry (empty,
    /// spaces, ...), or a `.from(..)` without a name.
    /// No part: every client shares one entry.
    pub(crate) fn is_shared(&self) -> bool {
        self.parts[0].is_none()
    }

    pub(crate) fn bad_names(&self) -> Vec<String> {
        self.parts()
            .filter_map(|part| match part {
                ScopePart::Header(name) if axum::http::HeaderName::from_bytes(name.as_bytes()).is_err() => {
                    Some(format!("header `{name}` can never be in a request."))
                }
                ScopePart::From(name, _) if name.trim().is_empty() => {
                    Some("a `.from(..)` part has no name; `--explain` shows it.".to_string())
                }
                ScopePart::Cookie(name)
                    if name.is_empty()
                        || name
                            .chars()
                            .any(|c| !c.is_ascii_graphic() || "=;,".contains(c)) =>
                {
                    Some(format!("cookie `{name}` can never be in a request."))
                }
                _ => None,
            })
            .collect()
    }
}

impl std::fmt::Debug for CacheScope {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.describe())
    }
}
