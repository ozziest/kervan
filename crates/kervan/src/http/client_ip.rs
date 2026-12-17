//! Which address is the client: the TCP peer, or a header set by a proxy the app trusts.
//!
//! A header is read only when the TCP peer is on the trusted list, so a client that connects
//! directly cannot choose its own address by sending one.

use std::net::IpAddr;

use axum::http::HeaderMap;

use crate::error::BuildError;

/// Cloudflare's edge ranges, from <https://www.cloudflare.com/ips-v4> and
/// <https://www.cloudflare.com/ips-v6> (read 2026-12-12). `ClientIp::cloudflare().with_ranges(..)`
/// replaces them if Cloudflare adds a range before Kervan is updated.
pub const CLOUDFLARE_RANGES: [&str; 22] = [
    "173.245.48.0/20",
    "103.21.244.0/22",
    "103.22.200.0/22",
    "103.31.4.0/22",
    "141.101.64.0/18",
    "108.162.192.0/18",
    "190.93.240.0/20",
    "188.114.96.0/20",
    "197.234.240.0/22",
    "198.41.128.0/17",
    "162.158.0.0/15",
    "104.16.0.0/13",
    "104.24.0.0/14",
    "172.64.0.0/13",
    "131.0.72.0/22",
    "2400:cb00::/32",
    "2606:4700::/32",
    "2803:f800::/32",
    "2405:b500::/32",
    "2405:8100::/32",
    "2a06:98c0::/29",
    "2c0f:f248::/32",
];

/// How Kervan finds the client address (`Request::client_ip`), set in `AppConfig::client_ip`.
/// Rate limits by IP, cache scopes by IP and the inspector all use the result.
///
/// ```
/// use kervan::{AppConfig, ClientIp};
/// // No proxy: the TCP peer (the default).
/// let direct = AppConfig { client_ip: ClientIp::direct(), ..AppConfig::default() };
/// // Behind nginx, Traefik or a load balancer at 10.0.0.0/8 that sets X-Forwarded-For.
/// let proxied = AppConfig { client_ip: ClientIp::forwarded_for(["10.0.0.0/8"]), ..AppConfig::default() };
/// // Behind Cloudflare; `.behind(..)` when a load balancer of yours sits between Cloudflare and the app.
/// let cloudflare = AppConfig { client_ip: ClientIp::cloudflare().behind(["10.0.0.0/8"]), ..AppConfig::default() };
/// ```
#[derive(Debug, Clone, Default)]
pub struct ClientIp {
    mode: Mode,
    /// Your own proxies (`forwarded_for`, `behind`).
    proxies: Vec<Range>,
    /// Cloudflare's edge (`cloudflare`, `with_ranges`).
    edge: Vec<Range>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Direct,
    ForwardedFor,
    Cloudflare,
}

/// Where `Request::client_ip` came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientIpSource {
    /// The TCP peer.
    Tcp,
    /// `X-Forwarded-For`, read from the right past the trusted proxies.
    ForwardedFor,
    /// `CF-Connecting-IP`, sent by a Cloudflare edge address.
    Cloudflare,
}

impl ClientIpSource {
    pub fn as_str(self) -> &'static str {
        match self {
            ClientIpSource::Tcp => "tcp",
            ClientIpSource::ForwardedFor => "x-forwarded-for",
            ClientIpSource::Cloudflare => "cf-connecting-ip",
        }
    }
}

impl ClientIp {
    /// The TCP peer; no header is read. The default.
    pub fn direct() -> Self {
        Self::default()
    }

    /// Behind your own proxies (addresses or CIDR ranges, e.g. `"10.0.0.0/8"`, `"fd00::/8"`).
    /// When the peer is one of them, `X-Forwarded-For` is read from the right and the first
    /// address that is not one of them is the client. The leftmost value, which the client
    /// can write, is never taken on trust.
    pub fn forwarded_for<T: Into<String>>(proxies: impl IntoIterator<Item = T>) -> Self {
        Self { mode: Mode::ForwardedFor, proxies: ranges(proxies), edge: Vec::new() }
    }

    /// Behind Cloudflare: `CF-Connecting-IP`, only when the request comes from one of
    /// `CLOUDFLARE_RANGES`. Block other traffic to the origin too (firewall, Authenticated
    /// Origin Pulls or Cloudflare Tunnel), or a client can skip Cloudflare.
    pub fn cloudflare() -> Self {
        Self { mode: Mode::Cloudflare, proxies: Vec::new(), edge: ranges(CLOUDFLARE_RANGES) }
    }

    /// Cloudflare's ranges in place of `CLOUDFLARE_RANGES`.
    pub fn with_ranges<T: Into<String>>(mut self, edge: impl IntoIterator<Item = T>) -> Self {
        self.edge = ranges(edge);
        self
    }

    /// Your own proxies between Cloudflare and the app (they append the Cloudflare address to
    /// `X-Forwarded-For`).
    pub fn behind<T: Into<String>>(mut self, proxies: impl IntoIterator<Item = T>) -> Self {
        self.proxies = ranges(proxies);
        self
    }

    /// KERVAN-E100: every range parses, none is `/0`, and the lists the mode needs are not empty.
    pub(crate) fn check(&self) -> Vec<BuildError> {
        let mut errors = Vec::new();
        let at = "AppConfig.client_ip";
        let mut push = |message: String, fix: &str| errors.push(BuildError::new("KERVAN-E100", at, message, fix));
        for range in self.proxies.iter().chain(&self.edge) {
            match range.cidr {
                None => push(
                    format!("`{}` is not an IP address or CIDR range.", range.text),
                    "write an address (\"10.0.0.7\") or a range (\"10.0.0.0/8\", \"fd00::/8\").",
                ),
                Some(cidr) if cidr.prefix == 0 => push(
                    format!("`{}` trusts every address, so any client could set its own IP.", range.text),
                    "list only the addresses of your own proxies.",
                ),
                Some(_) => {}
            }
        }
        if self.mode == Mode::ForwardedFor && self.proxies.is_empty() {
            push(
                "ClientIp::forwarded_for(..) has no proxies.".into(),
                "list your proxies' addresses, or use ClientIp::direct().",
            );
        }
        if self.mode == Mode::Cloudflare && self.edge.is_empty() {
            push(
                "ClientIp::cloudflare().with_ranges(..) has no ranges.".into(),
                "leave out .with_ranges(..) to use CLOUDFLARE_RANGES.",
            );
        }
        errors
    }

    /// Whether `peer` is one of the proxies or edge addresses this setting trusts (for headers
    /// such as `traceparent`).
    #[cfg_attr(not(feature = "otel"), allow(dead_code))]
    pub(crate) fn trusts(&self, peer: Option<IpAddr>) -> bool {
        peer.is_some_and(|p| {
            let p = p.to_canonical();
            contains(&self.proxies, p) || contains(&self.edge, p)
        })
    }

    /// The client address for a request from `peer` with `headers`.
    pub(crate) fn resolve(&self, peer: Option<IpAddr>, headers: &HeaderMap) -> Option<(IpAddr, ClientIpSource)> {
        let peer = peer?.to_canonical();
        let direct = Some((peer, ClientIpSource::Tcp));
        match self.mode {
            Mode::Direct => direct,
            Mode::ForwardedFor => {
                if !contains(&self.proxies, peer) {
                    return direct;
                }
                let (ip, through) = past_proxies(peer, &self.proxies, headers);
                Some((ip, if through { ClientIpSource::ForwardedFor } else { ClientIpSource::Tcp }))
            }
            Mode::Cloudflare => {
                let (hop, through) = if contains(&self.proxies, peer) {
                    past_proxies(peer, &self.proxies, headers)
                } else {
                    (peer, false)
                };
                if contains(&self.edge, hop)
                    && let Some(ip) = single(headers, "cf-connecting-ip")
                {
                    return Some((ip, ClientIpSource::Cloudflare));
                }
                Some((hop, if through { ClientIpSource::ForwardedFor } else { ClientIpSource::Tcp }))
            }
        }
    }
}

/// Walks `X-Forwarded-For` from the right while the addresses are trusted proxies. Returns the
/// first other address (and `true`), or the last trusted one when the list ends or holds
/// something that is not an address.
fn past_proxies(peer: IpAddr, proxies: &[Range], headers: &HeaderMap) -> (IpAddr, bool) {
    let mut last = peer;
    let mut through = false;
    let entries: Vec<&str> = headers
        .get_all("x-forwarded-for")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .collect();
    for entry in entries.into_iter().rev() {
        let Some(ip) = parse_ip(entry) else { break };
        last = ip;
        through = true;
        if !contains(proxies, ip) {
            break;
        }
    }
    (last, through)
}

/// A header that holds exactly one address.
fn single(headers: &HeaderMap, name: &str) -> Option<IpAddr> {
    let mut values = headers.get_all(name).iter();
    let value = values.next()?;
    if values.next().is_some() {
        return None;
    }
    parse_ip(value.to_str().ok()?)
}

/// An address as proxies write it: `1.2.3.4`, `2001:db8::1`, `1.2.3.4:5678` or `[2001:db8::1]:5678`.
fn parse_ip(text: &str) -> Option<IpAddr> {
    let text = text.trim();
    let ip = text
        .parse::<IpAddr>()
        .ok()
        .or_else(|| text.parse::<std::net::SocketAddr>().ok().map(|s| s.ip()))?;
    Some(ip.to_canonical())
}

#[derive(Debug, Clone)]
struct Range {
    text: String,
    cidr: Option<Cidr>,
}

fn ranges<T: Into<String>>(list: impl IntoIterator<Item = T>) -> Vec<Range> {
    list.into_iter()
        .map(|t| {
            let text = t.into();
            let cidr = Cidr::parse(&text);
            Range { text, cidr }
        })
        .collect()
}

fn contains(list: &[Range], ip: IpAddr) -> bool {
    list.iter().filter_map(|r| r.cidr).any(|c| c.contains(ip))
}

#[derive(Debug, Clone, Copy)]
struct Cidr {
    addr: IpAddr,
    prefix: u8,
}

impl Cidr {
    fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let (addr, prefix) = match text.split_once('/') {
            Some((addr, prefix)) => (addr.parse::<IpAddr>().ok()?, Some(prefix.parse::<u8>().ok()?)),
            None => (text.parse::<IpAddr>().ok()?, None),
        };
        let max = if addr.is_ipv4() { 32 } else { 128 };
        let prefix = prefix.unwrap_or(max);
        (prefix <= max).then_some(Self { addr, prefix })
    }

    fn contains(&self, ip: IpAddr) -> bool {
        match (self.addr, ip) {
            (IpAddr::V4(net), IpAddr::V4(ip)) => {
                same_prefix(u32::from(net).into(), u32::from(ip).into(), self.prefix, 32)
            }
            (IpAddr::V6(net), IpAddr::V6(ip)) => same_prefix(u128::from(net), u128::from(ip), self.prefix, 128),
            _ => false,
        }
    }
}

fn same_prefix(net: u128, ip: u128, prefix: u8, bits: u32) -> bool {
    let shift = bits - u32::from(prefix);
    if shift >= bits {
        return true;
    }
    (net >> shift) == (ip >> shift)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> Option<IpAddr> {
        Some(s.parse().unwrap())
    }

    fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (name, value) in pairs {
            map.append(axum::http::HeaderName::from_bytes(name.as_bytes()).unwrap(), value.parse().unwrap());
        }
        map
    }

    fn resolved(c: &ClientIp, peer: &str, h: &[(&str, &str)]) -> (String, &'static str) {
        let (ip, source) = c.resolve(ip(peer), &headers(h)).unwrap();
        (ip.to_string(), source.as_str())
    }

    #[test]
    fn direct_ignores_headers() {
        let c = ClientIp::direct();
        let h = [("x-forwarded-for", "1.1.1.1"), ("cf-connecting-ip", "2.2.2.2")];
        assert_eq!(resolved(&c, "9.9.9.9", &h), ("9.9.9.9".into(), "tcp"));
    }

    #[test]
    fn forwarded_for_from_an_untrusted_peer_is_ignored() {
        let c = ClientIp::forwarded_for(["10.0.0.0/8"]);
        assert_eq!(resolved(&c, "9.9.9.9", &[("x-forwarded-for", "1.1.1.1")]), ("9.9.9.9".into(), "tcp"));
    }

    #[test]
    fn forwarded_for_is_read_from_the_right() {
        let c = ClientIp::forwarded_for(["10.0.0.0/8"]);
        // The client forged "6.6.6.6"; the proxy appended the real address 5.5.5.5.
        let h = [("x-forwarded-for", "6.6.6.6, 5.5.5.5, 10.0.0.2")];
        assert_eq!(resolved(&c, "10.0.0.1", &h), ("5.5.5.5".into(), "x-forwarded-for"));
        // Several header lines are one list, in order.
        let h = [("x-forwarded-for", "6.6.6.6"), ("x-forwarded-for", "5.5.5.5")];
        assert_eq!(resolved(&c, "10.0.0.1", &h), ("5.5.5.5".into(), "x-forwarded-for"));
    }

    #[test]
    fn forwarded_for_without_header_or_with_garbage_stops_at_the_last_trusted_hop() {
        let c = ClientIp::forwarded_for(["10.0.0.0/8"]);
        assert_eq!(resolved(&c, "10.0.0.1", &[]), ("10.0.0.1".into(), "tcp"));
        let h = [("x-forwarded-for", "5.5.5.5, nonsense, 10.0.0.2")];
        assert_eq!(resolved(&c, "10.0.0.1", &h), ("10.0.0.2".into(), "x-forwarded-for"));
    }

    #[test]
    fn ipv6_and_mapped_addresses() {
        let c = ClientIp::forwarded_for(["fd00::/8", "127.0.0.1"]);
        let h = [("x-forwarded-for", "[2001:db8::7]:4431")];
        assert_eq!(resolved(&c, "fd00::1", &h), ("2001:db8::7".into(), "x-forwarded-for"));
        // A dual-stack socket reports 127.0.0.1 as ::ffff:127.0.0.1.
        let h = [("x-forwarded-for", "5.5.5.5")];
        assert_eq!(resolved(&c, "::ffff:127.0.0.1", &h), ("5.5.5.5".into(), "x-forwarded-for"));
    }

    #[test]
    fn cloudflare_header_only_from_cloudflare() {
        let c = ClientIp::cloudflare();
        let h = [("cf-connecting-ip", "5.5.5.5"), ("x-forwarded-for", "6.6.6.6")];
        assert_eq!(resolved(&c, "104.16.0.1", &h), ("5.5.5.5".into(), "cf-connecting-ip"));
        assert_eq!(resolved(&c, "2606:4700::1", &h), ("5.5.5.5".into(), "cf-connecting-ip"));
        assert_eq!(resolved(&c, "9.9.9.9", &h), ("9.9.9.9".into(), "tcp"));
        // Two values or no value: the edge address.
        let two = [("cf-connecting-ip", "5.5.5.5"), ("cf-connecting-ip", "6.6.6.6")];
        assert_eq!(resolved(&c, "104.16.0.1", &two), ("104.16.0.1".into(), "tcp"));
    }

    #[test]
    fn cloudflare_behind_a_load_balancer() {
        let c = ClientIp::cloudflare().behind(["10.0.0.0/8"]);
        let h = [("cf-connecting-ip", "5.5.5.5"), ("x-forwarded-for", "5.5.5.5, 104.16.0.1")];
        assert_eq!(resolved(&c, "10.0.0.1", &h), ("5.5.5.5".into(), "cf-connecting-ip"));
        // Someone reached the load balancer without Cloudflare: their own address.
        let h = [("cf-connecting-ip", "6.6.6.6"), ("x-forwarded-for", "9.9.9.9")];
        assert_eq!(resolved(&c, "10.0.0.1", &h), ("9.9.9.9".into(), "x-forwarded-for"));
    }

    #[test]
    fn checks() {
        assert!(ClientIp::direct().check().is_empty());
        assert!(ClientIp::cloudflare().check().is_empty());
        let codes = |c: ClientIp| {
            c.check()
                .iter()
                .map(|e| e.message.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(codes(ClientIp::forwarded_for(["0.0.0.0/0"])).len(), 1);
        assert_eq!(codes(ClientIp::forwarded_for(["::/0"])).len(), 1);
        assert_eq!(codes(ClientIp::forwarded_for(["10.0.0.0/33"])).len(), 1);
        assert_eq!(codes(ClientIp::forwarded_for(["nginx"])).len(), 1);
        assert_eq!(codes(ClientIp::forwarded_for(Vec::<String>::new())).len(), 1);
        assert_eq!(codes(ClientIp::cloudflare().with_ranges(Vec::<String>::new())).len(), 1);
    }

    #[test]
    fn cidr_edges() {
        let c = Cidr::parse("10.1.0.0/16").unwrap();
        assert!(c.contains("10.1.255.255".parse().unwrap()));
        assert!(!c.contains("10.2.0.0".parse().unwrap()));
        assert!(
            Cidr::parse("10.0.0.7")
                .unwrap()
                .contains("10.0.0.7".parse().unwrap())
        );
        assert!(
            !Cidr::parse("10.0.0.7")
                .unwrap()
                .contains("10.0.0.8".parse().unwrap())
        );
        assert!(
            Cidr::parse("2a06:98c0::/29")
                .unwrap()
                .contains("2a06:98c7::1".parse().unwrap())
        );
    }
}
