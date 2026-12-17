//! Cookies a guard sets and reads. Always `HttpOnly` (scripts never see them) and, unless the
//! guard says `.insecure_cookies(reason)`, `Secure` (browsers treat `http://localhost` as secure,
//! so development works with it on).

use std::time::Duration;

use crate::http::Request;

/// The `SameSite` attribute of a guard's cookies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SameSite {
    /// Sent on same-site requests and top-level links from other sites (default).
    Lax,
    /// Sent on same-site requests only.
    Strict,
    /// Sent on every request, from any site; needs `Secure`. For an app on another site
    /// (`app.example.com` calling `api.other.com`).
    None,
}

impl SameSite {
    fn text(self) -> &'static str {
        match self {
            SameSite::Lax => "Lax",
            SameSite::Strict => "Strict",
            SameSite::None => "None",
        }
    }
}

/// How a guard writes its cookies.
#[derive(Clone, Debug)]
pub(crate) struct CookieSettings {
    pub same_site: SameSite,
    pub domain: Option<&'static str>,
    pub secure: bool,
}

impl Default for CookieSettings {
    fn default() -> Self {
        Self { same_site: SameSite::Lax, domain: None, secure: true }
    }
}

impl CookieSettings {
    /// `Set-Cookie` that stores `value` for `max_age` (a session cookie when `None`).
    pub fn set(&self, name: &str, value: &str, path: &str, max_age: Option<Duration>) -> String {
        let mut out = format!("{name}={value}; Path={path}; HttpOnly; SameSite={}", self.same_site.text());
        if self.secure {
            out.push_str("; Secure");
        }
        if let Some(domain) = self.domain {
            out.push_str("; Domain=");
            out.push_str(domain);
        }
        if let Some(age) = max_age {
            out.push_str(&format!("; Max-Age={}", age.as_secs()));
        }
        out
    }

    /// `Set-Cookie` that removes the cookie.
    pub fn clear(&self, name: &str, path: &str) -> String {
        let mut out = self.set(name, "", path, Some(Duration::ZERO));
        out.push_str("; Expires=Thu, 01 Jan 1970 00:00:00 GMT");
        out
    }
}

/// The value of cookie `name` in the request's `Cookie` header(s): the first one (browsers send
/// the cookie with the most specific path first).
pub(crate) fn read<'a>(req: &'a Request, name: &str) -> Option<&'a str> {
    req.cookie_values(name)
        .into_iter()
        .map(|value| value.trim_matches('"'))
        .find(|value| !value.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_safe_cookies() {
        let settings = CookieSettings::default();
        assert_eq!(
            settings.set("session", "kvs_x", "/", Some(Duration::from_secs(60))),
            "session=kvs_x; Path=/; HttpOnly; SameSite=Lax; Secure; Max-Age=60"
        );
        let cross = CookieSettings { same_site: SameSite::None, domain: Some("example.com"), secure: true };
        assert_eq!(
            cross.set("refresh", "v", "/api/auth", None),
            "refresh=v; Path=/api/auth; HttpOnly; SameSite=None; Secure; Domain=example.com"
        );
        assert!(settings.clear("session", "/").contains("Max-Age=0"));
    }

    #[test]
    fn reads_one_cookie() {
        let req = Request::test().with_header("cookie", "a=1; session=kvs_abc; b=2");
        assert_eq!(read(&req, "session"), Some("kvs_abc"));
        assert_eq!(read(&req, "missing"), None);
        let empty = Request::test().with_header("cookie", "session=");
        assert_eq!(read(&empty, "session"), None);
    }
}
