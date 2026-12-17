//! `McpProfile`: which routes one MCP endpoint offers as tools.

/// Most `.exclude(..)` patterns one profile may have.
const MAX_EXCLUDES: usize = 8;

/// An HTTP method a profile lets through. Its own small type, so a profile can be a `const`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum McpMethod {
    Get,
    Post,
    Put,
    Patch,
    Delete,
}

impl McpMethod {
    pub(crate) fn matches(self, method: &axum::http::Method) -> bool {
        use axum::http::Method;
        *method
            == match self {
                McpMethod::Get => Method::GET,
                McpMethod::Post => Method::POST,
                McpMethod::Put => Method::PUT,
                McpMethod::Patch => Method::PATCH,
                McpMethod::Delete => Method::DELETE,
            }
    }
}

/// One MCP endpoint (`{prefix}/mcp/{name}`) and the routes it offers as tools. Defined once, as
/// a `const`, and registered with `Api::mcp_profiles(default, others)`.
///
/// ```ignore
/// pub const PUBLIC: McpProfile = McpProfile::new("public");            // GET only
/// pub const STAFF: McpProfile = McpProfile::new("staff")
///     .methods(&[McpMethod::Get, McpMethod::Post, McpMethod::Patch])
///     .exclude("/api/admin/*")
///     .requires_scopes(&["staff"]);
///
/// api.mcp_profiles(PUBLIC, [STAFF, mcp::RESTRICTED]);
/// users.paginate(..).mcp("Lists users, 20 per page.");               // the default profile
/// users.patch().mcp(McpTool::new("Changes a user's name.").profile(STAFF));
/// ```
///
/// A new profile lets only `GET` through and offers only the routes that name it (or, for the
/// default profile, every route with `.mcp(..)` that names no profile). `.all_routes()` offers
/// every route; the method list and the exclusions still apply.
#[derive(Clone, Copy, Debug)]
pub struct McpProfile {
    pub(crate) name: &'static str,
    pub(crate) methods: &'static [McpMethod],
    pub(crate) all_routes: bool,
    excludes: [Option<&'static str>; MAX_EXCLUDES],
    pub(crate) scopes: &'static [&'static str],
}

impl McpProfile {
    /// A profile that lets `GET` through and offers the routes that name it. The name is the
    /// last segment of its URL: lowercase letters, digits, `_` and `-` (else `KERVAN-E064`).
    pub const fn new(name: &'static str) -> Self {
        Self { name, methods: &[McpMethod::Get], all_routes: false, excludes: [None; MAX_EXCLUDES], scopes: &[] }
    }

    /// The methods it lets through (replaces). A route with another method is left out; a route
    /// that names this profile is `KERVAN-E064` then.
    pub const fn methods(mut self, methods: &'static [McpMethod]) -> Self {
        self.methods = methods;
        self
    }

    /// Offers every route of the app, not only those that name it: a route without `.mcp(..)`
    /// becomes a tool too, so it needs a description (`KERVAN-E063`) or `.no_mcp()`.
    pub const fn all_routes(mut self) -> Self {
        self.all_routes = true;
        self
    }

    /// Leaves out the routes whose path (as `kervan routes` prints it) is `pattern`, or starts
    /// with it when it ends with `*`: `.exclude("/api/admin/*")`. At most 8.
    pub const fn exclude(mut self, pattern: &'static str) -> Self {
        let mut i = 0;
        while i < MAX_EXCLUDES {
            if self.excludes[i].is_none() {
                self.excludes[i] = Some(pattern);
                return self;
            }
            i += 1;
        }
        panic!("an McpProfile has at most 8 exclusions")
    }

    /// OAuth scopes every tool of this profile needs (with `Api::mcp_auth`; `KERVAN-E065`
    /// without it). A token without them gets `403 insufficient_scope`.
    pub const fn requires_scopes(mut self, scopes: &'static [&'static str]) -> Self {
        self.scopes = scopes;
        self
    }

    pub fn name(&self) -> &'static str {
        self.name
    }

    pub(crate) fn excludes(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.excludes.iter().flatten().copied()
    }

    pub(crate) fn excluded(&self, path: &str) -> bool {
        self.excludes()
            .any(|pattern| match pattern.strip_suffix('*') {
                Some(start) => path.starts_with(start),
                None => path == pattern,
            })
    }

    pub(crate) fn allows(&self, method: &axum::http::Method) -> bool {
        self.methods.iter().any(|m| m.matches(method))
    }

    /// `restricted (GET; every route)`, for `kervan mcp tools`.
    pub(crate) fn describe(&self) -> String {
        let methods: Vec<String> = self
            .methods
            .iter()
            .map(|m| format!("{m:?}").to_uppercase())
            .collect();
        let routes = if self.all_routes { "every route" } else { "routes that name it" };
        format!("{} ({}; {routes})", self.name, methods.join(", "))
    }
}

/// Every route, `GET` only: reading, nothing else.
pub const RESTRICTED: McpProfile = McpProfile::new("restricted").all_routes();

/// Every route, `GET` and `POST`: reading and adding. Nothing that exists is changed or deleted.
pub const CAUTIOUS: McpProfile = McpProfile::new("cautious")
    .methods(&[McpMethod::Get, McpMethod::Post])
    .all_routes();

/// Every route, every method, deletes included. A model can then change and delete whatever the
/// caller may: prefer `CAUTIOUS` or your own profile.
pub const AUTO: McpProfile = McpProfile::new("auto")
    .methods(&[McpMethod::Get, McpMethod::Post, McpMethod::Put, McpMethod::Patch, McpMethod::Delete])
    .all_routes();

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::Method;

    #[test]
    fn presets() {
        assert!(RESTRICTED.allows(&Method::GET) && !RESTRICTED.allows(&Method::POST));
        assert!(CAUTIOUS.allows(&Method::POST) && !CAUTIOUS.allows(&Method::PUT));
        assert!(!CAUTIOUS.allows(&Method::PATCH) && !CAUTIOUS.allows(&Method::DELETE));
        assert!(AUTO.allows(&Method::DELETE));
    }

    #[test]
    fn exclusions() {
        let p = McpProfile::new("x")
            .exclude("/api/admin/*")
            .exclude("/api/health");
        assert!(p.excluded("/api/admin/users") && p.excluded("/api/health"));
        assert!(!p.excluded("/api/health/deep") && !p.excluded("/api/users"));
    }
}
