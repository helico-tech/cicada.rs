//! The policy's types and the ready-made catalog (`specs/agent-spec`, the second requirement).

use std::time::Duration;

use cicada_agents::{
    Author, Catalog, CatalogConfig, Limits, MountKind, PolicyError, Pull, Refusal, Resolved, ResolvedCheckout,
    ResolvedImage, ResolvedMount, RunPolicy, RunSpec,
};
use serde_json::{Value, json};

const MIB: u64 = 1024 * 1024;

/// The catalog of the design, as JSON.
fn sample() -> Value {
    json!({
        "images": {"node-agent": {"reference": "registry.example.com/agents/node@sha256:abc"}},
        "mounts": {"mirror": {"kind": "volume", "source": "factory-mirror", "target": "/mnt/mirror"}},
        "limits": {
            "default": {"time": "PT30M", "cpuMillis": 2000, "memoryBytes": 4294967296u64, "outputBytes": 104857600},
            "max": {"time": "PT2H", "cpuMillis": 4000, "memoryBytes": 8589934592u64, "outputBytes": 1073741824}
        },
        "groups": {"admins": {"max": {"time": "PT8H"}}}
    })
}

fn catalog(config: Value) -> Catalog {
    Catalog::new(serde_json::from_value(config).expect("a config")).expect("a catalog")
}

fn spec(extra: Value) -> RunSpec {
    let mut json = json!({"harness": {"kind": "claudeCode"}, "image": "node-agent", "prompt": "Fix it"});
    json.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    serde_json::from_value(json).expect("a spec")
}

fn writer() -> Author {
    Author::new("ann", ["writers"])
}

fn refused(catalog: &Catalog, spec: &RunSpec, author: &Author) -> String {
    catalog.resolve(spec, author).expect_err("a refusal").rule
}

#[test]
fn a_resolved_and_a_refusal_round_trip_as_json() {
    let mut resolved = Resolved::new(
        ResolvedImage::new("registry.example.com/agents/node@sha256:abc", Pull::IfMissing),
        Limits::new(Duration::from_secs(1800), 2000, 4096 * MIB, 100 * MIB),
    );
    resolved.mounts.push(ResolvedMount::new("mirror", MountKind::Volume, "factory-mirror", "/mnt/mirror"));
    resolved.checkout = Some(ResolvedCheckout::new("/mnt/mirror", "4f2a9c1"));
    let mut sample = json!({
        "image": {"reference": "registry.example.com/agents/node@sha256:abc", "pull": "ifMissing"},
        "mounts": [{"name": "mirror", "kind": "volume", "source": "factory-mirror", "target": "/mnt/mirror", "readOnly": true}],
        "checkout": {"target": "/mnt/mirror", "commit": "4f2a9c1"},
        "limits": {"time": "PT30M", "cpuMillis": 2000, "memoryBytes": 4294967296u64, "outputBytes": 104857600,
            "inputBytes": 16777216}
    });
    assert_eq!(serde_json::to_value(&resolved).unwrap(), sample);
    assert_eq!(serde_json::from_value::<Resolved>(sample.clone()).unwrap(), resolved);
    // Saved before 0.37.0: 16 MiB.
    sample["limits"].as_object_mut().unwrap().remove("inputBytes");
    assert_eq!(serde_json::from_value::<Resolved>(sample).unwrap(), resolved);

    let refusal = Refusal::new("image.unknown", r#"image "x": not in the catalog"#);
    let sample = json!({"rule": "image.unknown", "message": "image \"x\": not in the catalog"});
    assert_eq!(serde_json::to_value(&refusal).unwrap(), sample);
    assert_eq!(serde_json::from_value::<Refusal>(sample).unwrap(), refusal);
    let author = Author::new("ann", ["writers", "admins"]);
    let sample = json!({"id": "ann", "groups": ["admins", "writers"]});
    assert_eq!(serde_json::to_value(&author).unwrap(), sample);
    assert_eq!(serde_json::from_value::<Author>(sample).unwrap(), author);
}

#[tokio::test]
async fn a_resolved_spec_has_the_reference_the_read_only_mount_and_the_default_limits() {
    let catalog = catalog(sample());
    let spec = spec(json!({"mounts": ["mirror"], "checkout": {"mount": "mirror", "commit": "4f2a9c1"}}));
    let resolved = RunPolicy::check(&catalog, &spec, &writer()).await.unwrap();
    assert_eq!(resolved.image, ResolvedImage::new("registry.example.com/agents/node@sha256:abc", Pull::IfMissing));
    assert_eq!(resolved.mounts, [ResolvedMount::new("mirror", MountKind::Volume, "factory-mirror", "/mnt/mirror")]);
    assert!(resolved.mounts[0].read_only);
    assert_eq!(resolved.checkout, Some(ResolvedCheckout::new("/mnt/mirror", "4f2a9c1")));
    assert_eq!(resolved.limits, Limits::new(Duration::from_secs(1800), 2000, 4096 * MIB, 100 * MIB));
}

#[tokio::test]
async fn unknown_names_are_refused() {
    let catalog = catalog(sample());
    let error = RunPolicy::check(&catalog, &spec(json!({"image": "python-agent"})), &writer()).await.unwrap_err();
    let PolicyError::Refused(refusal) = error else { panic!("a refusal") };
    assert_eq!(refusal.rule, "image.unknown");
    assert!(refusal.message.contains(r#""python-agent""#), "{}", refusal.message);
    assert_eq!(refused(&catalog, &spec(json!({"mounts": ["mirror", "secrets"]})), &writer()), "mount.unknown");
    // The spec's own check comes first.
    assert_eq!(
        refused(&catalog, &spec(json!({"image": "x", "inputs": {"run.json": ""}})), &writer()),
        "input.reserved"
    );
}

#[test]
fn a_limit_of_zero_or_under_its_floor_is_refused() {
    let catalog = catalog(sample());
    let cases = [
        (json!({"memoryBytes": 0}), "limits.memory"),
        (json!({"memoryBytes": 6 * MIB - 1}), "limits.memory"),
        (json!({"cpuMillis": 0}), "limits.cpu"),
        (json!({"cpuMillis": 9}), "limits.cpu"),
        (json!({"time": "PT0S"}), "limits.time"),
        (json!({"outputBytes": 0}), "limits.output"),
        (json!({"cpuMillis": 4001}), "limits.cpu"),
        (json!({"outputBytes": 1073741825u64}), "limits.output"),
    ];
    for (limits, rule) in cases {
        assert_eq!(refused(&catalog, &spec(json!({"limits": limits.clone()})), &writer()), rule, "{limits}");
    }
    let floors = spec(json!({"limits": {"time": "PT1S", "cpuMillis": 10, "memoryBytes": 6 * MIB, "outputBytes": 1}}));
    assert_eq!(
        catalog.resolve(&floors, &writer()).unwrap().limits,
        Limits::new(Duration::from_secs(1), 10, 6 * MIB, 1)
    );
}

/// Scenario: Over the author's maximum, of `inputBytes`; 16 MiB when the config leaves it out, and 0 allowed.
#[test]
fn input_bytes_has_a_maximum_per_author_and_may_be_zero() {
    let catalog = catalog(sample());
    let resolved = catalog.resolve(&spec(json!({})), &writer()).unwrap();
    assert_eq!(resolved.limits.input_bytes, 16 * MIB, "the config leaves it out");
    let refusal = catalog.resolve(&spec(json!({"limits": {"inputBytes": 16 * MIB + 1}})), &writer()).unwrap_err();
    assert_eq!(refusal.rule, "limits.input");
    assert_eq!(refusal.message, format!("inputBytes {}: over the author's maximum, {}", 16 * MIB + 1, 16 * MIB));
    let zero = catalog.resolve(&spec(json!({"limits": {"inputBytes": 0}})), &writer()).unwrap();
    assert_eq!(zero.limits.input_bytes, 0);

    let mut config = sample();
    config["limits"]["default"]["inputBytes"] = json!(MIB);
    config["limits"]["max"]["inputBytes"] = json!(4 * MIB);
    config["groups"]["admins"]["max"]["inputBytes"] = json!(64 * MIB);
    let catalog = self::catalog(config.clone());
    assert_eq!(catalog.resolve(&spec(json!({})), &writer()).unwrap().limits.input_bytes, MIB);
    assert_eq!(refused(&catalog, &spec(json!({"limits": {"inputBytes": 5 * MIB}})), &writer()), "limits.input");
    let admin = Author::new("bo", ["admins"]);
    let asked = catalog.resolve(&spec(json!({"limits": {"inputBytes": 64 * MIB}})), &admin).unwrap();
    assert_eq!(asked.limits.input_bytes, 64 * MIB);

    config["limits"]["default"]["inputBytes"] = json!(5 * MIB);
    let error = Catalog::new(serde_json::from_value(config).unwrap()).unwrap_err();
    assert_eq!(error.entry, "limits.default");
    assert_eq!(error.message, format!("inputBytes {} over the maximum {}", 5 * MIB, 4 * MIB));
    let mut limits = Limits::new(Duration::from_secs(1), 10, 6 * MIB, 1);
    assert_eq!(limits.input_bytes, 16 * MIB);
    limits.input_bytes = 0;
    assert_eq!(serde_json::to_value(&limits).unwrap()["inputBytes"], 0);
}

#[test]
fn a_limit_per_group() {
    let catalog = catalog(sample());
    let four_hours = spec(json!({"limits": {"time": "PT4H"}}));
    let admin = Author::new("bo", ["writers", "admins"]);
    assert_eq!(catalog.resolve(&four_hours, &admin).unwrap().limits.time, Duration::from_secs(4 * 3600));
    let refusal = catalog.resolve(&four_hours, &writer()).unwrap_err();
    assert_eq!(refusal.rule, "limits.time");
    assert_eq!(refusal.message, "time PT4H: over the author's maximum, PT2H");
    assert_eq!(refused(&catalog, &spec(json!({"limits": {"time": "PT9H"}})), &admin), "limits.time");
}

#[test]
fn a_group_that_lowers_a_limit() {
    let mut config = sample();
    config["groups"]["guests"] = json!({"max": {"time": "PT10M"}});
    let catalog = catalog(config);
    let guest = Author::new("cy", ["guests"]);
    assert_eq!(catalog.resolve(&spec(json!({})), &guest).unwrap().limits.time, Duration::from_secs(600));
    assert_eq!(refused(&catalog, &spec(json!({"limits": {"time": "PT11M"}})), &guest), "limits.time");
    // The largest of the author's groups wins.
    let both = Author::new("di", ["guests", "admins"]);
    assert_eq!(catalog.resolve(&spec(json!({})), &both).unwrap().limits.time, Duration::from_secs(1800));
}

#[test]
fn a_bad_catalog_names_the_entry() {
    let fails = |config: Value| -> (String, String) {
        let error = Catalog::new(serde_json::from_value(config).expect("a config")).expect_err("a bad catalog");
        (error.entry, error.message)
    };
    for target in ["/out/x", "/", "/tmp", "/in", "/work/a", "mnt", "/mnt/", "/mnt//a", "/mnt/./a", "/mnt/../in"] {
        let mut config = sample();
        config["mounts"]["mirror"]["target"] = json!(target);
        assert_eq!(fails(config).0, "mounts.mirror", "{target}");
    }
    let mut config = sample();
    config["mounts"]["cache"] = json!({"kind": "bind", "source": "/srv/cache", "target": "/mnt/mirror/cache"});
    let (entry, message) = fails(config);
    assert!(entry == "mounts.cache" || entry == "mounts.mirror", "{entry}");
    assert!(message.contains("mount"), "{message}");
    let mut config = sample();
    config["limits"]["default"]["time"] = json!("PT3H");
    assert_eq!(fails(config).0, "limits.default");
    let mut config = sample();
    config["limits"]["max"]["memoryBytes"] = json!(MIB);
    let (entry, message) = fails(config);
    assert_eq!(entry, "limits.max");
    assert!(message.contains("memoryBytes"), "{message}");
    let mut config = sample();
    config["groups"]["guests"] = json!({"max": {"cpuMillis": 0}});
    assert_eq!(fails(config).0, "groups.guests.max");
    // Mounts side by side, and a target that shares only a prefix of characters, are fine.
    let mut config = sample();
    config["mounts"]["cache"] = json!({"kind": "bind", "source": "/srv/cache", "target": "/mnt/mirror-cache"});
    config["mounts"]["tools"] = json!({"kind": "volume", "source": "tools", "target": "/opt/tools"});
    Catalog::new(serde_json::from_value(config).unwrap()).unwrap();
}

/// Scenario: A malformed runtime in the catalog.
#[test]
fn a_malformed_runtime_in_the_catalog_names_the_image() {
    for runtime in ["run sc", "runsc.v1", ""] {
        let mut config = sample();
        config["images"]["node-agent"]["runtime"] = json!(runtime);
        let error = Catalog::new(serde_json::from_value(config).unwrap()).expect_err("a bad catalog");
        assert_eq!(error.entry, "images.node-agent", "{runtime:?}");
        assert!(error.message.contains(&format!("runtime {runtime:?}")), "{}", error.message);
    }
}

/// Scenario: An image under runsc. The catalog's runtime is the resolved image's, and the JSON names it only when set.
#[tokio::test]
async fn an_images_runtime_is_resolved_with_it() {
    let mut config = sample();
    config["images"]["gvisor-agent"] =
        json!({"reference": "registry.example.com/agents/node@sha256:abc", "runtime": "runsc"});
    let catalog = catalog(config);
    let resolved = RunPolicy::check(&catalog, &spec(json!({"image": "gvisor-agent"})), &writer()).await.unwrap();
    assert_eq!(resolved.image.runtime.as_deref(), Some("runsc"));
    assert_eq!(serde_json::to_value(&resolved.image).unwrap()["runtime"], json!("runsc"));
    let plain = catalog.resolve(&spec(json!({})), &writer()).unwrap();
    assert_eq!(plain.image.runtime, None);
    assert!(serde_json::to_value(&plain.image).unwrap().get("runtime").is_none(), "left out when none");
    assert_eq!(catalog.config().images["node-agent"].runtime, None);
}

#[test]
fn a_config_refuses_unknown_fields_and_pulls_when_missing() {
    let mut json = sample();
    json["images"]["node-agent"]["tag"] = json!("latest");
    assert!(serde_json::from_value::<CatalogConfig>(json).is_err());
    let mut json = sample();
    json["owners"] = json!([]);
    assert!(serde_json::from_value::<CatalogConfig>(json).is_err());
    let config: CatalogConfig = serde_json::from_value(sample()).unwrap();
    assert_eq!(config.images["node-agent"].pull, Pull::IfMissing);
}

#[test]
fn the_designs_catalog_reads_from_toml() {
    let config: CatalogConfig = toml::from_str(
        r#"
        [images.node-agent]
        reference = "registry.example.com/agents/node@sha256:abc"
        pull = "never"
        [mounts.mirror]
        kind = "volume"
        source = "factory-mirror"
        target = "/mnt/mirror"
        [limits]
        default = { time = "PT30M", cpuMillis = 2000, memoryBytes = 4294967296, outputBytes = 104857600 }
        max = { time = "PT2H", cpuMillis = 4000, memoryBytes = 8589934592, outputBytes = 1073741824 }
        [groups.admins.max]
        time = "PT8H"
        "#,
    )
    .unwrap();
    let mut expected: CatalogConfig = serde_json::from_value(self::sample()).unwrap();
    expected.images.get_mut("node-agent").unwrap().pull = Pull::Never;
    assert_eq!(config, expected);
    Catalog::new(config).unwrap();
}
