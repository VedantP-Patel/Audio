//! Parsing and formatting of `host:port` authority strings.
//!
//! Every receiver in this project is handed a target address by a human or by
//! discovery, in whatever shape it arrived: bare IP, IP with a port, an IPv6
//! literal with or without brackets. The obvious `rsplit_once(':')` is wrong for
//! the IPv6 cases — `fe80::1` splits into the host `fe80:`, and `contains(':')`
//! as a test for "already has a port" is true of every IPv6 address there is.
//! Both mistakes fail silently: the string simply never parses as a
//! `SocketAddr`, so the packet is never sent and nothing is logged.
//!
//! These two functions are the inverse of each other and are unit-tested on the
//! host, which matters because their original callers live in an
//! `#![cfg(target_os = "android")]` crate that a host `cargo test` compiles to
//! nothing.

/// Split an authority string into its host and, if one is present, its port.
///
/// The host is returned without brackets, so it can be fed straight back to
/// [`join_host_port`] or used as an HTTP `Host` header value. A malformed input
/// is handed back whole rather than guessed at.
///
/// ```
/// use hifi_core::net::split_host_port;
/// assert_eq!(split_host_port("192.168.1.5:41234"), ("192.168.1.5", Some(41234)));
/// assert_eq!(split_host_port("fe80::1"), ("fe80::1", None));
/// assert_eq!(split_host_port("[::1]:3001"), ("::1", Some(3001)));
/// ```
#[must_use]
pub fn split_host_port(authority: &str) -> (&str, Option<u16>) {
    let s = authority.trim();

    // `[2001:db8::1]` or `[2001:db8::1]:41234`. Brackets exist precisely to make
    // the port unambiguous, so trust them.
    if let Some(rest) = s.strip_prefix('[') {
        return match rest.split_once(']') {
            Some((host, tail)) => (host, tail.strip_prefix(':').and_then(|p| p.parse().ok())),
            // Unterminated bracket: not something to guess about.
            None => (s, None),
        };
    }

    // Two or more colons and no brackets means a bare IPv6 literal, where the
    // last colon belongs to the address. This is the case that used to be
    // mangled.
    if s.matches(':').count() > 1 {
        return (s, None);
    }

    if let Some((host, port)) = s.rsplit_once(':') {
        if let Ok(port) = port.parse::<u16>() {
            return (host, Some(port));
        }
    }

    (s, None)
}

/// The host part of an authority string, with any port and brackets removed.
#[must_use]
pub fn host_of(authority: &str) -> &str {
    split_host_port(authority).0
}

/// Format `host` and `port` into a string that parses as a `SocketAddr`.
///
/// An unbracketed IPv6 literal gets its brackets, which is the whole point:
/// `format!("{host}:{port}")` on `fe80::1` produces `fe80::1:3001`, and that is
/// a valid-looking address that means something else entirely (or nothing).
///
/// ```
/// use hifi_core::net::join_host_port;
/// assert_eq!(join_host_port("192.168.1.5", 41234), "192.168.1.5:41234");
/// assert_eq!(join_host_port("fe80::1", 3001), "[fe80::1]:3001");
/// ```
#[must_use]
pub fn join_host_port(host: &str, port: u16) -> String {
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "a panicking test is a failing test")]
mod tests {
    use super::{host_of, join_host_port, split_host_port};

    #[test]
    fn ipv4_with_and_without_port() {
        assert_eq!(
            split_host_port("192.168.1.5:41234"),
            ("192.168.1.5", Some(41234))
        );
        assert_eq!(split_host_port("192.168.1.5"), ("192.168.1.5", None));
        assert_eq!(split_host_port("  10.0.0.1:80  "), ("10.0.0.1", Some(80)));
    }

    #[test]
    fn hostnames() {
        assert_eq!(split_host_port("localhost:3001"), ("localhost", Some(3001)));
        assert_eq!(split_host_port("localhost"), ("localhost", None));
        assert_eq!(
            split_host_port("desktop.local:41234"),
            ("desktop.local", Some(41234))
        );
    }

    /// The regression this module exists for: a bare IPv6 literal must survive
    /// intact, and a bracketed one must give up its port.
    #[test]
    fn ipv6_is_not_mangled() {
        assert_eq!(split_host_port("fe80::1"), ("fe80::1", None));
        assert_eq!(split_host_port("::1"), ("::1", None));
        assert_eq!(
            split_host_port("2001:db8::dead:beef"),
            ("2001:db8::dead:beef", None)
        );
        assert_eq!(split_host_port("[::1]"), ("::1", None));
        assert_eq!(split_host_port("[::1]:3001"), ("::1", Some(3001)));
        assert_eq!(
            split_host_port("[2001:db8::1]:41234"),
            ("2001:db8::1", Some(41234))
        );
    }

    #[test]
    fn malformed_inputs_are_returned_whole() {
        // Unterminated bracket.
        assert_eq!(split_host_port("[::1"), ("[::1", None));
        // Not a port.
        assert_eq!(split_host_port("host:http"), ("host:http", None));
        // Out of range for u16.
        assert_eq!(split_host_port("host:70000"), ("host:70000", None));
        assert_eq!(split_host_port(""), ("", None));
    }

    #[test]
    fn join_brackets_only_bare_ipv6() {
        assert_eq!(join_host_port("192.168.1.5", 41234), "192.168.1.5:41234");
        assert_eq!(join_host_port("localhost", 3001), "localhost:3001");
        assert_eq!(join_host_port("fe80::1", 3001), "[fe80::1]:3001");
        assert_eq!(join_host_port("[fe80::1]", 3001), "[fe80::1]:3001");
    }

    /// The pair has to round-trip, because that is how it is used: split an
    /// operator-supplied string, then rebuild it against a different port.
    #[test]
    fn round_trips_into_a_parseable_socket_addr() {
        for (input, port) in [
            ("192.168.1.5", 41234u16),
            ("192.168.1.5:9", 41234),
            ("::1", 3001),
            ("[::1]:9", 3001),
            ("fe80::1234:5678", 41235),
            ("[2001:db8::1]", 80),
        ] {
            let joined = join_host_port(host_of(input), port);
            let addr: std::net::SocketAddr = joined
                .parse()
                .unwrap_or_else(|e| panic!("{input:?} -> {joined:?}: {e}"));
            assert_eq!(addr.port(), port);
        }
    }
}
