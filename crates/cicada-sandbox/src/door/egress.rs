//! The hosts besides the LLM a run may reach through the door's `CONNECT` proxy (ADR 0097, part 7): [`EgressHost`],
//! its rule, and, with the feature `door`, which addresses a name may be connected to.

use serde::{Deserialize, Serialize};

/// The port of an entry that names none: HTTPS.
pub const EGRESS_PORT: u16 = 443;

/// The most characters of a host name.
const NAME_CHARS: usize = 253;

/// The most characters of one label of a host name.
const LABEL_CHARS: usize = 63;

/// One host the door's `CONNECT` proxy lets the agent reach, by name and port, as `DoorFile.egress` lists it.
///
/// `host` is a DNS name, or `*.` and a name, which matches every name below that name but not the name itself; names
/// are compared without regard to case. `port` is 443 by default. `private` lets the name's private addresses
/// (RFC 1918, `100.64.0.0/10` and `fc00::/7`) be used besides its global ones; it is refused on a `*.` entry, whose
/// names others may control.
///
/// ```
/// use cicada_sandbox::door::EgressHost;
///
/// let registry = EgressHost::new("registry.npmjs.org");
/// assert!(registry.check().is_ok());
/// assert!(registry.matches("Registry.NPMJS.org.", 443));
/// assert!(!registry.matches("registry.npmjs.org", 80));
///
/// let docs = EgressHost::new("*.docs.rs");
/// assert!(docs.matches("serde.docs.rs", 443));
/// assert!(!docs.matches("docs.rs", 443));
/// assert!(docs.clone().private().check().is_err());
/// assert!(EgressHost::new("10.0.0.5").check().is_err());
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[non_exhaustive]
pub struct EgressHost {
    /// The DNS name, or `*.` and a name for every name below it.
    pub host: String,
    /// The port, 1 to 65535; [`EGRESS_PORT`] by default.
    #[serde(default = "egress_port")]
    pub port: u16,
    /// Whether the name's private addresses may be used too; false by default.
    #[serde(default, skip_serializing_if = "is_false")]
    pub private: bool,
}

fn egress_port() -> u16 {
    EGRESS_PORT
}

fn is_false(value: &bool) -> bool {
    !*value
}

impl EgressHost {
    /// The host `host`, lowercase, on port 443, without its private addresses.
    pub fn new(host: impl Into<String>) -> Self {
        EgressHost { host: host.into().to_ascii_lowercase(), port: EGRESS_PORT, private: false }
    }

    /// The same host on `port`.
    pub fn port(mut self, port: u16) -> Self {
        self.port = port;
        self
    }

    /// The same host with its private addresses allowed.
    pub fn private(mut self) -> Self {
        self.private = true;
        self
    }

    /// `Err` with why, unless `host` is a DNS name or `*.` and one, `port` is above 0, and `private` is not set on a
    /// `*.` entry. A DNS name has letters, digits, `-` and `.`, at most 253 characters, labels of 1 to 63 characters
    /// that neither start nor end with `-`, and a last label that is not all digits, so it is never an IP address.
    pub fn check(&self) -> Result<(), String> {
        let (wildcard, name) = match self.host.strip_prefix("*.") {
            Some(name) => (true, name),
            None => (false, self.host.as_str()),
        };
        name_rule(name).map_err(|why| format!("door.json's egress host {:?} {why}", self.host))?;
        if self.port == 0 {
            return Err(format!("door.json's egress host {:?} has port 0", self.host));
        }
        if wildcard && self.private {
            return Err(format!(
                "door.json's egress host {:?} is a wildcard with private, whose names others may control",
                self.host
            ));
        }
        Ok(())
    }

    /// Whether this entry lets `name` through on `port`: `name` is compared lowercase without a trailing dot, to the
    /// entry's name or, for a `*.` entry, to the names below it.
    pub fn matches(&self, name: &str, port: u16) -> bool {
        if port != self.port {
            return false;
        }
        let name = normal_name(name);
        let host = self.host.to_ascii_lowercase();
        match host.strip_prefix("*.") {
            Some(parent) => name.strip_suffix(parent).is_some_and(|below| below.len() > 1 && below.ends_with('.')),
            None => name == host,
        }
    }
}

/// `name` lowercase without a trailing dot, as the door compares a target's name.
pub(super) fn normal_name(name: &str) -> String {
    name.strip_suffix('.').unwrap_or(name).to_ascii_lowercase()
}

/// `Err` completing "the egress host … ", unless `name` is a DNS name by [`EgressHost::check`]'s rule.
pub(super) fn name_rule(name: &str) -> Result<(), String> {
    if name.is_empty() || name.len() > NAME_CHARS {
        return Err(format!("is not a name of 1 to {NAME_CHARS} characters"));
    }
    for label in name.split('.') {
        let fits = !label.is_empty()
            && label.len() <= LABEL_CHARS
            && label.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            && !label.starts_with('-')
            && !label.ends_with('-');
        if !fits {
            return Err(format!(
                "has a label {label:?} that is not 1 to {LABEL_CHARS} letters, digits and inner hyphens"
            ));
        }
    }
    if name.rsplit('.').next().is_some_and(|last| last.bytes().all(|byte| byte.is_ascii_digit())) {
        return Err("is an IP address, or ends in a label of digits only".to_owned());
    }
    Ok(())
}

#[cfg(feature = "door")]
pub(super) use addresses::allowed;

#[cfg(feature = "door")]
mod addresses {
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

    /// Whether the door may connect to `address`: a global unicast address by IANA's special-purpose registries, or,
    /// with `private`, also an RFC 1918 address, one of `100.64.0.0/10` or one of `fc00::/7`. IPv4 in IPv6 (mapped or
    /// compatible) is checked as IPv4; NAT64 and 6to4 addresses are not allowed.
    pub(in crate::door) fn allowed(address: IpAddr, private: bool) -> bool {
        match address {
            IpAddr::V4(address) => allowed_v4(address, private),
            IpAddr::V6(address) => match address.to_ipv4() {
                Some(address) => allowed_v4(address, private),
                None => allowed_v6(address, private),
            },
        }
    }

    /// Whether `address` is in `network`/`bits`.
    fn in_v4(address: Ipv4Addr, network: [u8; 4], bits: u32) -> bool {
        let mask = u32::MAX.checked_shl(32 - bits).unwrap_or(0);
        u32::from(address) & mask == u32::from(Ipv4Addr::from(network)) & mask
    }

    fn allowed_v4(address: Ipv4Addr, private: bool) -> bool {
        // Not globally reachable: this network, loopback, link-local (the cloud metadata address), the IETF's
        // protocol assignments, documentation, the 6to4 relay, benchmarking, multicast, reserved and broadcast.
        const SPECIAL: [([u8; 4], u32); 11] = [
            ([0, 0, 0, 0], 8),
            ([127, 0, 0, 0], 8),
            ([169, 254, 0, 0], 16),
            ([192, 0, 0, 0], 24),
            ([192, 0, 2, 0], 24),
            ([192, 88, 99, 0], 24),
            ([198, 18, 0, 0], 15),
            ([198, 51, 100, 0], 24),
            ([203, 0, 113, 0], 24),
            ([224, 0, 0, 0], 4),
            ([240, 0, 0, 0], 4),
        ];
        const PRIVATE: [([u8; 4], u32); 4] =
            [([10, 0, 0, 0], 8), ([172, 16, 0, 0], 12), ([192, 168, 0, 0], 16), ([100, 64, 0, 0], 10)];
        if SPECIAL.iter().any(|&(network, bits)| in_v4(address, network, bits)) {
            return false;
        }
        private || !PRIVATE.iter().any(|&(network, bits)| in_v4(address, network, bits))
    }

    /// Whether `address` is in `network`/`bits`.
    fn in_v6(address: Ipv6Addr, network: [u16; 8], bits: u32) -> bool {
        let mask = u128::MAX.checked_shl(128 - bits).unwrap_or(0);
        u128::from(address) & mask == u128::from(Ipv6Addr::from(network)) & mask
    }

    fn allowed_v6(address: Ipv6Addr, private: bool) -> bool {
        // Global unicast is `2000::/3`, less the IETF's protocol assignments (Teredo among them), documentation and
        // 6to4; NAT64, discard, SRv6, link-local, multicast, loopback and the unspecified address are outside it.
        const SPECIAL: [([u16; 8], u32); 4] = [
            ([0x2001, 0, 0, 0, 0, 0, 0, 0], 23),
            ([0x2001, 0xdb8, 0, 0, 0, 0, 0, 0], 32),
            ([0x2002, 0, 0, 0, 0, 0, 0, 0], 16),
            ([0x3fff, 0, 0, 0, 0, 0, 0, 0], 20),
        ];
        if in_v6(address, [0xfc00, 0, 0, 0, 0, 0, 0, 0], 7) {
            return private;
        }
        in_v6(address, [0x2000, 0, 0, 0, 0, 0, 0, 0], 3)
            && !SPECIAL.iter().any(|&(network, bits)| in_v6(address, network, bits))
    }
}

#[cfg(test)]
mod tests {
    use super::super::DoorFile;
    use super::*;

    #[test]
    fn a_name_passes_by_its_rule() {
        for name in ["registry.npmjs.org", "a", "x-1.example", "*.docs.rs", "Example.COM", "1password.com"] {
            assert!(EgressHost::new(name).check().is_ok(), "{name}");
            assert!(EgressHost { host: name.to_owned(), port: 1, private: false }.check().is_ok(), "{name}");
        }
        let long = format!("{}.com", ["a".repeat(63), "b".repeat(63), "c".repeat(63), "d".repeat(57)].join("."));
        assert_eq!(long.len(), 253);
        assert!(EgressHost::new(&long).check().is_ok());
        assert!(EgressHost::new(format!("e{long}")).check().is_err(), "254 characters");
    }

    #[test]
    fn a_bad_entry_is_refused() {
        let bad = [
            "",
            ".",
            "example.com.",
            ".example.com",
            "a..b",
            "-a.com",
            "a-.com",
            "a_b.com",
            "a b.com",
            "10.0.0.5",
            "127.1",
            "::1",
            "[::1]",
            "example.com:443",
            "*",
            "*.",
            "**.example.com",
            "a.*.example.com",
            "*.10.0.0.5",
            "http://example.com",
        ];
        for host in bad {
            assert!(EgressHost::new(host).check().is_err(), "{host:?}");
        }
        assert!(EgressHost::new(format!("{}.com", "a".repeat(64))).check().is_err(), "a label of 64");
        assert!(EgressHost::new("example.com").port(0).check().is_err());
        assert!(EgressHost::new("example.com").private().check().is_ok());
        let error = EgressHost::new("*.example.com").private().check().unwrap_err();
        assert!(error.contains("wildcard"), "{error}");
    }

    #[test]
    fn a_wildcard_matches_names_below_it_and_not_itself() {
        let entry = EgressHost::new("*.example.com");
        assert!(entry.matches("a.example.com", 443));
        assert!(entry.matches("a.b.example.com", 443));
        assert!(entry.matches("A.Example.Com.", 443));
        assert!(!entry.matches("example.com", 443));
        assert!(!entry.matches("badexample.com", 443));
        assert!(!entry.matches(".example.com", 443));
        assert!(!entry.matches("a.example.com", 8443));
        let exact = EgressHost::new("example.com").port(8443);
        assert!(exact.matches("example.com", 8443));
        assert!(!exact.matches("a.example.com", 8443));
        assert!(!exact.matches("example.com", 443));
    }

    #[test]
    fn an_entry_reads_its_defaults_and_writes_without_them() {
        let entry: EgressHost = serde_json::from_str(r#"{"host": "example.com"}"#).unwrap();
        assert_eq!(entry, EgressHost::new("example.com"));
        assert_eq!(serde_json::to_string(&entry).unwrap(), r#"{"host":"example.com","port":443}"#);
        let private: EgressHost =
            serde_json::from_str(r#"{"host": "git.internal", "port": 22, "private": true}"#).unwrap();
        assert_eq!(private, EgressHost::new("git.internal").port(22).private());
        assert!(serde_json::from_str::<EgressHost>(r#"{"host": "example.com", "port": 70000}"#).is_err());
        assert!(serde_json::from_str::<EgressHost>(r#"{"host": "example.com", "scheme": "https"}"#).is_err());
    }

    /// A door's file with `egress`, or without the field when it is `None`.
    fn door_file(egress: Option<&str>) -> String {
        let egress = egress.map_or_else(String::new, |egress| format!(r#", "egress": {egress}"#));
        format!(
            r#"{{"format": 1, "token": "t", "upstream": "https://api.anthropic.com", "keyFile": "k", "budget": 1,
            "prices": {{"m": {{"input": 1, "output": 1, "cacheWrite5m": 1, "cacheWrite1h": 1, "cacheRead": 1,
            "serverToolRequest": 0, "contextTokens": 1}}}}{egress}}}"#
        )
    }

    #[test]
    fn a_door_file_with_a_bad_entry_fails_to_parse() {
        for egress in [
            r#"[{"host": "10.0.0.5"}]"#,
            r#"[{"host": "bad_name.com"}]"#,
            r#"[{"host": "example.com", "port": 0}]"#,
            r#"[{"host": "example.com", "port": 65536}]"#,
            r#"[{"host": "*.example.com", "private": true}]"#,
            r#"[{"host": "example.com", "proto": "tcp"}]"#,
            r#"["example.com:443"]"#,
        ] {
            assert!(DoorFile::parse(&door_file(Some(egress))).is_err(), "{egress}");
        }
        let file = DoorFile::parse(&door_file(Some(
            r#"[{"host": "*.example.com"}, {"host": "git.internal", "port": 22, "private": true}]"#,
        )))
        .unwrap();
        assert_eq!(file.egress, [EgressHost::new("*.example.com"), EgressHost::new("git.internal").port(22).private()]);
    }

    #[test]
    fn a_door_file_without_egress_parses_and_writes_as_before() {
        let file = DoorFile::parse(&door_file(None)).unwrap();
        assert!(file.egress.is_empty());
        let written = serde_json::to_value(&file).unwrap();
        assert!(written.get("egress").is_none(), "{written}");
        assert_eq!(DoorFile::parse(&written.to_string()).unwrap(), file);
        assert_eq!(DoorFile::parse(&door_file(Some("[]"))).unwrap(), file);
    }

    #[cfg(feature = "door")]
    #[test]
    fn only_global_addresses_are_allowed_and_private_ones_with_private() {
        let parse = |text: &str| text.parse::<std::net::IpAddr>().unwrap();
        for global in ["93.184.215.14", "1.1.1.1", "192.31.196.1", "2606:4700::1111", "::ffff:93.184.215.14"] {
            assert!(allowed(parse(global), false), "{global}");
            assert!(allowed(parse(global), true), "{global}");
        }
        for private in
            ["10.0.0.5", "172.16.0.1", "172.31.255.255", "192.168.1.1", "100.64.0.1", "fd00::1", "::ffff:10.0.0.5"]
        {
            assert!(!allowed(parse(private), false), "{private}");
            assert!(allowed(parse(private), true), "{private}");
        }
        let never = [
            "127.0.0.1",
            "169.254.169.254",
            "0.0.0.0",
            "0.1.2.3",
            "192.0.0.8",
            "192.0.2.1",
            "192.88.99.1",
            "198.18.0.1",
            "198.19.255.255",
            "198.51.100.1",
            "203.0.113.1",
            "224.0.0.1",
            "239.1.1.1",
            "240.0.0.1",
            "255.255.255.255",
            "::",
            "::1",
            "::ffff:127.0.0.1",
            "::ffff:169.254.169.254",
            "::127.0.0.1",
            "fe80::1",
            "ff02::1",
            "64:ff9b::a00:5",
            "64:ff9b:1::1",
            "100::1",
            "2001::1",
            "2001:db8::1",
            "2002:a00:5::1",
            "3fff::1",
            "5f00::1",
        ];
        for address in never {
            assert!(!allowed(parse(address), true), "{address}");
        }
        assert!(allowed(parse("172.32.0.1"), false), "outside 172.16.0.0/12");
    }
}
