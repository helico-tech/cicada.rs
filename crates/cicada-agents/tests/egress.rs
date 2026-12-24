//! A run's egress profile and the trifecta rule (`specs/agent-spec`, "A run's egress profile" and "The trifecta
//! rule").

use std::collections::BTreeSet;

use cicada_agents::{
    Author, Catalog, CatalogConfig, EgressEntry, EgressProfile, Mark, Marks, MountKind, Resolved, ResolvedEgress,
    RunSpec,
};
use serde_json::{Value, json};

/// A catalog with a mount, a profile `registries` and an LLM section, each with its default marks.
fn sample() -> Value {
    json!({
        "images": {"node-agent": {"reference": "registry.example.com/agents/node@sha256:abc"}},
        "mounts": {"mirror": {"kind": "volume", "source": "factory-mirror", "target": "/mnt/mirror"}},
        "egress": {"registries": {"hosts": [
            {"host": "registry.npmjs.org"}, {"host": "*.crates.io"}, {"host": "proxy.golang.org", "port": 8443}
        ]}},
        "limits": {
            "default": {"time": "PT30M", "cpuMillis": 2000, "memoryBytes": 4294967296u64, "outputBytes": 104857600},
            "max": {"time": "PT2H", "cpuMillis": 4000, "memoryBytes": 8589934592u64, "outputBytes": 1073741824}
        },
        "door": {
            "image": {"reference": "registry.example.com/agents/door@sha256:9b1d"},
            "egressNetwork": "agents-egress"
        },
        "llm": {
            "upstream": "https://api.anthropic.com",
            "keySecret": "anthropic-key",
            "defaultModel": "claude-opus-5-5",
            "budget": {"default": 20},
            "models": {"claude-opus-5-5": {
                "input": 5, "output": 25, "cacheWrite5m": 6.25, "cacheWrite1h": 10, "cacheRead": 0.5,
                "serverToolRequest": 0.01, "contextTokens": 1000000
            }}
        }
    })
}

fn catalog(config: Value) -> Catalog {
    Catalog::new(serde_json::from_value(config).expect("a config")).expect("a catalog")
}

/// The entry and the message of a catalog that fails to load.
fn fails(config: Value) -> (String, String) {
    let error = Catalog::new(serde_json::from_value(config).expect("a config")).expect_err("a bad catalog");
    (error.entry, error.message)
}

fn spec(extra: Value) -> RunSpec {
    let mut json = json!({"harness": {"kind": "claudeCode"}, "image": "node-agent", "prompt": "Fix it"});
    json.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    serde_json::from_value(json).expect("a spec")
}

fn writer() -> Author {
    Author::new("ann", ["writers"])
}

fn resolve(catalog: &Catalog, spec: &RunSpec) -> Resolved {
    catalog.resolve(spec, &writer()).expect("resolved")
}

/// The rule and the message of a refusal.
fn refused(catalog: &Catalog, spec: &RunSpec) -> (String, String) {
    let refusal = catalog.resolve(spec, &writer()).expect_err("a refusal");
    (refusal.rule, refusal.message)
}

fn parts(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|part| part.to_string()).collect()
}

/// Scenario: A known profile.
#[test]
fn a_known_profile_resolves_its_hosts_and_marks() {
    let resolved = resolve(&catalog(sample()), &spec(json!({"egress": "registries"})));
    let hosts = [
        EgressEntry::new("registry.npmjs.org"),
        EgressEntry::new("*.crates.io"),
        EgressEntry::new("proxy.golang.org").port(8443),
    ];
    assert_eq!(resolved.egress, Some(ResolvedEgress::new("registries", hosts)));
    assert_eq!(resolved.marks.private, Vec::<String>::new());
    assert_eq!(resolved.marks.untrusted, parts(&["egress registries"]));
    assert_eq!(resolved.marks.exit, parts(&["egress registries"]));
    let json = serde_json::to_value(&resolved).unwrap();
    assert_eq!(
        json["egress"],
        json!({"profile": "registries", "hosts": [
            {"host": "registry.npmjs.org", "port": 443}, {"host": "*.crates.io", "port": 443},
            {"host": "proxy.golang.org", "port": 8443}
        ]})
    );
    assert_eq!(json["marks"], json!({"untrusted": ["egress registries"], "exit": ["egress registries"]}));
    assert_eq!(serde_json::from_value::<Resolved>(json).unwrap(), resolved);

    // Without a profile: no egress, and a mount's private mark alone.
    let plain = resolve(&catalog(sample()), &spec(json!({"mounts": ["mirror"]})));
    assert_eq!(plain.egress, None);
    assert_eq!(plain.marks.private, parts(&["mount mirror"]));
    assert!(plain.marks.untrusted.is_empty() && plain.marks.exit.is_empty());
    let json = serde_json::to_value(&plain).unwrap();
    assert!(json.get("egress").is_none(), "left out when none");
    let bare = resolve(&catalog(sample()), &spec(json!({})));
    assert!(bare.marks.is_empty());
    assert!(serde_json::to_value(&bare).unwrap().get("marks").is_none(), "left out when empty");
}

/// Scenario: An unknown profile. After `mount.unknown`, before the limits.
#[test]
fn an_unknown_profile_is_refused() {
    let catalog = catalog(sample());
    let (rule, message) = refused(&catalog, &spec(json!({"egress": "everything"})));
    assert_eq!(rule, "egress.unknown");
    assert_eq!(message, r#"egress profile "everything": not in the catalog"#);
    let both = spec(json!({"egress": "everything", "mounts": ["secrets"], "limits": {"time": "PT9H"}}));
    assert_eq!(refused(&catalog, &both).0, "mount.unknown");
    let after = spec(json!({"egress": "everything", "limits": {"time": "PT9H"}}));
    assert_eq!(refused(&catalog, &after).0, "egress.unknown", "before the limits");
    assert_eq!(refused(&catalog, &spec(json!({"egress": "a b"}))).0, "egress.name", "the spec's own check first");
}

/// Scenario: A bad profile: no host, a host the door refuses, the LLM upstream's host on any port.
#[test]
fn a_bad_profile_fails_to_load() {
    let with_hosts = |hosts: Value| {
        let mut config = sample();
        config["egress"]["registries"]["hosts"] = hosts;
        config
    };
    let (entry, message) = fails(with_hosts(json!([])));
    assert_eq!((entry.as_str(), message.as_str()), ("egress.registries", "it lists no host"));
    for (host, why) in [
        (json!({"host": "10.0.0.5"}), "IP address"),
        (json!({"host": "bad_name.example.com"}), "label"),
        (json!({"host": "example.com", "port": 0}), "port 0"),
        (json!({"host": "*.example.com", "private": true}), "wildcard"),
    ] {
        let (entry, message) = fails(with_hosts(json!([{"host": "registry.npmjs.org"}, host.clone()])));
        assert_eq!(entry, "egress.registries", "{host}");
        assert!(message.contains("the door would refuse a host") && message.contains(why), "{host}: {message}");
    }
    for host in [
        json!({"host": "api.anthropic.com"}),
        json!({"host": "API.Anthropic.com", "port": 8443}),
        json!({"host": "*.anthropic.com", "port": 80}),
    ] {
        let (entry, message) = fails(with_hosts(json!([host.clone()])));
        assert_eq!(entry, "egress.registries", "{host}");
        assert!(message.contains(r#"the LLM upstream's host "api.anthropic.com""#), "{host}: {message}");
    }
    // Without an LLM section there is no upstream to keep out; a name beside it is fine.
    let mut config = with_hosts(json!([{"host": "api.anthropic.com"}]));
    config.as_object_mut().unwrap().remove("llm");
    catalog(config);
    catalog(with_hosts(json!([{"host": "anthropic.com"}, {"host": "docs.anthropic.com.example.org"}])));
    // An entry with unknown fields fails to parse.
    let config = with_hosts(json!([{"host": "registry.npmjs.org", "path": "/"}]));
    assert!(serde_json::from_value::<CatalogConfig>(config).is_err());
}

/// Scenario: Private data and a way out. A mount and a profile with their default marks, for every author and
/// harness, after the limits and `llm.*`: the catalog's last rule.
#[test]
fn private_data_and_a_way_out_are_refused() {
    let catalog = catalog(sample());
    let both = spec(json!({"mounts": ["mirror"], "egress": "registries"}));
    let (rule, message) = refused(&catalog, &both);
    assert_eq!(rule, "trifecta");
    assert_eq!(
        message,
        "the run would hold private data (mount mirror), read untrusted content (egress registries) and have a way \
         out (egress registries): the catalog must mark one of them otherwise"
    );
    let admin = Author::new("bo", ["admins"]);
    assert_eq!(catalog.resolve(&both, &admin).unwrap_err().rule, "trifecta", "for every author");
    let command =
        spec(json!({"harness": {"kind": "command", "argv": ["make"]}, "mounts": ["mirror"], "egress": "registries"}));
    assert_eq!(refused(&catalog, &command).0, "trifecta", "for a command spec with a profile too");
    let over = spec(json!({"mounts": ["mirror"], "egress": "registries", "limits": {"time": "PT9H"}}));
    assert_eq!(refused(&catalog, &over).0, "limits.time", "after the limits");
    let model =
        spec(json!({"harness": {"kind": "claudeCode", "model": "gpt"}, "mounts": ["mirror"], "egress": "registries"}));
    assert_eq!(refused(&catalog, &model).0, "llm.model", "after llm.model");
}

/// Scenario: A mount marked public. And a profile marked `exit` alone.
#[test]
fn a_mount_marked_public_or_a_trusted_profile_resolves() {
    let mut config = sample();
    config["mounts"]["mirror"]["marks"] = json!([]);
    let resolved = resolve(&catalog(config), &spec(json!({"mounts": ["mirror"], "egress": "registries"})));
    assert!(resolved.marks.private.is_empty());
    assert_eq!(resolved.marks.exit, parts(&["egress registries"]));

    let mut config = sample();
    config["egress"]["registries"]["marks"] = json!(["exit"]);
    let resolved = resolve(&catalog(config), &spec(json!({"mounts": ["mirror"], "egress": "registries"})));
    assert_eq!(resolved.marks.private, parts(&["mount mirror"]));
    assert!(resolved.marks.untrusted.is_empty());
    assert_eq!(resolved.marks.exit, parts(&["egress registries"]));
}

/// Scenario: A profile is always a way out.
#[test]
fn a_profile_is_always_a_way_out() {
    let mut config = sample();
    config["egress"]["registries"]["marks"] = json!([]);
    config["mounts"]["issues"] =
        json!({"kind": "bind", "source": "/srv/issues", "target": "/mnt/issues", "marks": ["untrusted"]});
    let catalog = catalog(config);
    let (rule, message) = refused(&catalog, &spec(json!({"mounts": ["mirror", "issues"], "egress": "registries"})));
    assert_eq!(rule, "trifecta");
    assert!(message.contains("(mount mirror)") && message.contains("(mount issues)"), "{message}");
    assert!(message.contains("a way out (egress registries)"), "{message}");
    // Without the profile, the two mounts have no way out.
    let resolved = resolve(&catalog, &spec(json!({"mounts": ["mirror", "issues"]})));
    assert_eq!(resolved.marks.private, parts(&["mount mirror"]));
    assert_eq!(resolved.marks.untrusted, parts(&["mount issues"]));
}

/// Scenario: A profile that reaches private addresses.
#[test]
fn a_profile_that_reaches_private_addresses_is_refused_alone() {
    let mut config = sample();
    config["egress"]["intranet"] = json!({"hosts": [{"host": "git.corp.example.com", "private": true}]});
    let (rule, message) = refused(&catalog(config.clone()), &spec(json!({"egress": "intranet"})));
    assert_eq!(rule, "trifecta");
    assert!(message.contains("private data (egress intranet)"), "{message}");
    // Marked otherwise, it resolves.
    config["egress"]["intranet"]["marks"] = json!(["untrusted", "exit"]);
    let resolved = resolve(&catalog(config), &spec(json!({"egress": "intranet"})));
    assert_eq!(resolved.egress.unwrap().hosts, [EgressEntry::new("git.corp.example.com").private()]);
}

/// `Marks::check` alone, as a run calls it, and a part listed once per mark.
#[test]
fn marks_check_refuses_the_three() {
    let mut marks = Marks::new();
    assert!(marks.is_empty() && marks.check().is_ok());
    marks.add(Mark::Private, "mount mirror");
    marks.add(Mark::Private, "mount mirror");
    marks.add(Mark::Exit, "egress registries");
    assert!(marks.check().is_ok());
    assert_eq!(marks.private, parts(&["mount mirror"]));
    marks.add(Mark::Untrusted, "input issue.json");
    let refusal = marks.check().unwrap_err();
    assert_eq!(refusal.rule, "trifecta");
    assert!(refusal.message.contains("read untrusted content (input issue.json)"), "{}", refusal.message);
    assert_eq!(
        serde_json::to_value(&marks).unwrap(),
        json!({"private": ["mount mirror"], "untrusted": ["input issue.json"], "exit": ["egress registries"]})
    );
    assert_eq!(serde_json::to_value(Mark::Untrusted).unwrap(), json!("untrusted"));
}

/// The profiles' and the mounts' marks, and their defaults, read from TOML.
#[test]
fn the_marks_and_their_defaults_read_from_toml() {
    let config: CatalogConfig = toml::from_str(
        r#"
        [mounts.mirror]
        kind = "volume"
        source = "factory-mirror"
        target = "/mnt/mirror"
        [mounts.docs]
        kind = "bind"
        source = "/srv/docs"
        target = "/mnt/docs"
        marks = []
        [egress.registries]
        hosts = [{ host = "registry.npmjs.org" }, { host = "proxy.golang.org", port = 8443 }]
        [egress.intranet]
        hosts = [{ host = "git.corp.example.com", private = true }]
        [egress.trusted]
        hosts = [{ host = "pypi.org" }]
        marks = []
        [limits]
        default = { time = "PT30M", cpuMillis = 2000, memoryBytes = 4294967296, outputBytes = 104857600 }
        max = { time = "PT2H", cpuMillis = 4000, memoryBytes = 8589934592, outputBytes = 1073741824 }
        "#,
    )
    .unwrap();
    assert_eq!(config.mounts["mirror"].marks, BTreeSet::from([Mark::Private]));
    assert_eq!(config.mounts["docs"].marks, BTreeSet::new());
    assert_eq!(config.mounts["docs"].kind, MountKind::Bind);
    let registries = &config.egress["registries"];
    assert_eq!(
        registries.hosts,
        [EgressEntry::new("registry.npmjs.org"), EgressEntry::new("proxy.golang.org").port(8443)]
    );
    assert_eq!(registries.marks, None);
    assert_eq!(registries.counted_marks(), BTreeSet::from([Mark::Untrusted, Mark::Exit]));
    assert_eq!(config.egress["intranet"].counted_marks(), BTreeSet::from([Mark::Private, Mark::Untrusted, Mark::Exit]));
    assert_eq!(config.egress["trusted"].counted_marks(), BTreeSet::from([Mark::Exit]));
    assert_eq!(EgressProfile::new([EgressEntry::new("pypi.org")]), {
        let mut trusted = config.egress["trusted"].clone();
        trusted.marks = None;
        trusted
    });
    // The default marks are left out of the config's JSON.
    let json = serde_json::to_value(&config).unwrap();
    assert!(json["mounts"]["mirror"].get("marks").is_none());
    assert_eq!(json["mounts"]["docs"]["marks"], json!([]));
    assert!(json["egress"]["registries"].get("marks").is_none());
    assert_eq!(serde_json::from_value::<CatalogConfig>(json).unwrap(), config);
    Catalog::new(config).unwrap();
}

/// The docs handoff's catalog: a private mount with an untrusted profile is refused; a public mount with it, or the
/// private mount with a trusted profile, resolves.
#[test]
fn the_guides_catalog_refuses_and_resolves() {
    let catalog = Catalog::new(
        toml::from_str::<CatalogConfig>(
            r#"
            [images.node-agent]
            reference = "registry.example.com/agents/node@sha256:4f2a9c1e"
            [limits]
            default = { time = "PT30M", cpuMillis = 2000, memoryBytes = 4294967296, outputBytes = 104857600 }
            max = { time = "PT2H", cpuMillis = 4000, memoryBytes = 8589934592, outputBytes = 1073741824 }

            [mounts.mirror]          # private by default
            kind = "volume"
            source = "factory-mirror"
            target = "/mnt/mirror"

            [mounts.docs]            # public data: no marks
            kind = "bind"
            source = "/srv/docs"
            target = "/mnt/docs"
            marks = []

            [egress.registries]      # untrusted and exit by default
            hosts = [{ host = "registry.npmjs.org" }, { host = "*.crates.io" }, { host = "proxy.golang.org", port = 8443 }]

            [egress.internal-registry]   # trusted: only a way out
            hosts = [{ host = "npm.corp.example.com", private = true }]
            marks = ["exit"]
            "#,
        )
        .unwrap(),
    )
    .unwrap();
    let (rule, message) = refused(&catalog, &spec(json!({"mounts": ["mirror"], "egress": "registries"})));
    assert_eq!(rule, "trifecta");
    assert!(message.starts_with("the run would hold private data (mount mirror), read untrusted content (egress"));
    resolve(&catalog, &spec(json!({"mounts": ["docs"], "egress": "registries"})));
    let trusted = resolve(&catalog, &spec(json!({"mounts": ["mirror"], "egress": "internal-registry"})));
    assert_eq!(trusted.marks.private, parts(&["mount mirror"]));
    assert_eq!(trusted.marks.exit, parts(&["egress internal-registry"]));
}
