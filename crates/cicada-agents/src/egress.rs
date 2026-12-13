//! A run's way out and the trifecta rule (ADR 0097, parts 1 and 2): the catalog's egress profiles
//! ([`EgressProfile`], [`EgressEntry`]), what a run gets of one ([`ResolvedEgress`]), and the marks ([`Mark`],
//! [`Marks`]) whose three together refuse a run.

use std::collections::BTreeSet;

use cicada_sandbox::door::{EGRESS_PORT, EgressHost};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::policy::Refusal;
use crate::spec::quoted;

/// An egress profile of a [`CatalogConfig`](crate::CatalogConfig): the hosts a run that names it may reach besides
/// the LLM, through its door's proxy, and its marks.
///
/// Without `marks` it counts as [`Mark::Untrusted`] and [`Mark::Exit`], and as [`Mark::Private`] too when one of its
/// entries allows private addresses, which reach the host's network. It counts as an `exit` whatever its `marks` say,
/// since any request carries data out: a host writes `marks = ["exit"]` for a profile whose hosts it trusts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[non_exhaustive]
pub struct EgressProfile {
    /// The hosts; at least one, each one the door accepts, and none the LLM upstream's host on any port.
    pub hosts: Vec<EgressEntry>,
    /// The marks, or none for the default above.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub marks: Option<BTreeSet<Mark>>,
}

impl EgressProfile {
    /// The profile of `hosts`, with the default marks.
    pub fn new(hosts: impl IntoIterator<Item = EgressEntry>) -> Self {
        EgressProfile { hosts: hosts.into_iter().collect(), marks: None }
    }

    /// The marks it counts with: its own or the default, and always [`Mark::Exit`].
    pub fn counted_marks(&self) -> BTreeSet<Mark> {
        let mut marks = match &self.marks {
            Some(marks) => marks.clone(),
            None if self.hosts.iter().any(|entry| entry.private) => [Mark::Private, Mark::Untrusted].into(),
            None => [Mark::Untrusted].into(),
        };
        marks.insert(Mark::Exit);
        marks
    }
}

/// One host of an [`EgressProfile`], as the door's [`EgressHost`] lists it, with a schema for the resolved run.
///
/// `host` is a DNS name, or `*.` and a name, which matches every name below that name but not the name itself. `port`
/// is 443 by default. `private` lets the name's private addresses be used besides its global ones; it is refused on a
/// `*.` entry. The catalog checks each entry by the door's own check ([`EgressHost::check`]) when it is made.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[non_exhaustive]
pub struct EgressEntry {
    /// The DNS name, or `*.` and a name for every name below it.
    pub host: String,
    /// The port, 1 to 65535; 443 by default.
    #[serde(default = "egress_port")]
    pub port: u16,
    /// Whether the name's private addresses may be used too; false by default.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub private: bool,
}

fn egress_port() -> u16 {
    EGRESS_PORT
}

impl EgressEntry {
    /// The host `host` on port 443, without its private addresses.
    pub fn new(host: impl Into<String>) -> Self {
        EgressEntry { host: host.into(), port: EGRESS_PORT, private: false }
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

    /// The door's entry of it.
    pub(crate) fn door_host(&self) -> EgressHost {
        let host = EgressHost::new(&self.host).port(self.port);
        if self.private { host.private() } else { host }
    }

    /// Checks it as the door does ([`EgressHost::check`]), and that it is not the LLM upstream's host `upstream` on
    /// any port, which a run reaches only through its door.
    pub(crate) fn check(&self, upstream: Option<&str>) -> Result<(), String> {
        let host = self.door_host();
        host.check().map_err(|why| format!("the door would refuse a host: {why}"))?;
        if let Some(upstream) = upstream
            && host.matches(upstream, host.port)
        {
            return Err(format!(
                "host {}: matches the LLM upstream's host {}, which a run reaches only through its door",
                quoted(&self.host),
                quoted(upstream)
            ));
        }
        Ok(())
    }
}

/// The host of the LLM upstream's URL `upstream`, if it has one.
pub(crate) fn upstream_host(upstream: &str) -> Option<String> {
    url::Url::parse(upstream).ok().and_then(|url| url.host_str().map(str::to_owned))
}

/// The egress profile a run gets: its name in the catalog and its hosts, for the node to give the run's door.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ResolvedEgress {
    /// The profile's name in the catalog.
    pub profile: String,
    /// Its hosts.
    pub hosts: Vec<EgressEntry>,
}

impl ResolvedEgress {
    /// The profile `profile` of `hosts`.
    pub fn new(profile: impl Into<String>, hosts: impl IntoIterator<Item = EgressEntry>) -> Self {
        ResolvedEgress { profile: profile.into(), hosts: hosts.into_iter().collect() }
    }
}

/// What a part of a run brings to it, by the trifecta rule: a run that has all three is refused (`trifecta`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum Mark {
    /// Private data: a mount's by default, and a profile's that reaches private addresses.
    Private,
    /// Content from others, which may hold instructions: a profile's and a server tool's by default.
    Untrusted,
    /// A way to send data out: every profile's and every server tool's.
    Exit,
}

/// The marks of a run, each the list of the parts that brought it, such as `mount mirror`, `egress registries` or
/// `serverTool web_search`, in the order they were added. The prompt, the instructions, the skills and the inputs by
/// value bring none: they are the author's own. The run that reads a stored input gains the part `input <name>` for
/// each of the `private` and `untrusted` marks the record of the run that made the file holds, never for `exit`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Marks {
    /// The parts that bring private data.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub private: Vec<String>,
    /// The parts that bring untrusted content.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub untrusted: Vec<String>,
    /// The parts that are a way out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exit: Vec<String>,
}

impl Marks {
    /// No marks.
    pub fn new() -> Self {
        Marks::default()
    }

    /// Adds `mark`, brought by `part`; a part already listed for it is not listed again.
    pub fn add(&mut self, mark: Mark, part: impl Into<String>) {
        let parts = match mark {
            Mark::Private => &mut self.private,
            Mark::Untrusted => &mut self.untrusted,
            Mark::Exit => &mut self.exit,
        };
        let part = part.into();
        if !parts.contains(&part) {
            parts.push(part);
        }
    }

    /// True when no part brings a mark.
    pub fn is_empty(&self) -> bool {
        self.private.is_empty() && self.untrusted.is_empty() && self.exit.is_empty()
    }

    /// The trifecta rule: refuses with `trifecta`, naming the parts, when all three marks are there. The catalog runs
    /// it last, on a spec's mounts, profile, tools of MCP servers and server tools; a run runs it again when its inputs
    /// by reference add their marks.
    pub fn check(&self) -> Result<(), Refusal> {
        if self.private.is_empty() || self.untrusted.is_empty() || self.exit.is_empty() {
            return Ok(());
        }
        Err(Refusal::new(
            "trifecta",
            format!(
                "the run would hold private data ({}), read untrusted content ({}) and have a way out ({}): the \
                 catalog must mark one of them otherwise",
                self.private.join(", "),
                self.untrusted.join(", "),
                self.exit.join(", ")
            ),
        ))
    }
}
