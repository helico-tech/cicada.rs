//! The door's `CONNECT` proxy, in-process with `door::serve` on a loopback port: names are resolved and connected
//! through the door's test seam, to a local echo server.

use std::collections::BTreeMap;
use std::io;
use std::net::{IpAddr, SocketAddr};

use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use cicada_sandbox::door::{Door, DoorUsage, REFUSED_HOSTS, ServeError, TUNNELS};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const TOKEN: &str = "run-token-7f3a";

/// An address the seam's connect never answers, as none of `93.184.215.0/24`.
const SILENT: &str = "93.184.215.14";

/// Whether the seam's connect never answers `address`.
fn silent(address: IpAddr) -> bool {
    matches!(address, IpAddr::V4(address) if address.octets()[..3] == [93, 184, 215])
}

fn config(egress: Value) -> Value {
    let price = json!({"input": 5, "output": 25, "cacheWrite5m": 6.25, "cacheWrite1h": 10, "cacheRead": 0.5,
        "serverToolRequest": 0.01, "contextTokens": 200000});
    let mut config = json!({"format": 1, "token": TOKEN, "upstream": "https://api.anthropic.com",
        "keyFile": "anthropic.key", "budget": 10, "prices": {"claude-opus-5-5": price}});
    if !egress.is_null() {
        config["egress"] = egress;
    }
    config
}

/// The hosts of most tests: a registry on 443 whose private address is allowed, a wildcard, and a name that only
/// has private addresses without `private`.
fn hosts() -> Value {
    json!([
        {"host": "registry.example.com", "private": true},
        {"host": "*.docs.example.com"},
        {"host": "internal.example.com"},
        {"host": "loopback.example.com", "private": true},
        {"host": "metadata.example.com", "private": true},
        {"host": "mapped.example.com"},
        {"host": "slow.example.com"},
        {"host": "many.example.com"},
        {"host": "nowhere.example.com"},
    ])
}

/// What the seam resolves each name to; a name not here does not resolve.
fn names() -> BTreeMap<&'static str, Vec<IpAddr>> {
    let parse = |text: &str| text.parse::<IpAddr>().unwrap();
    BTreeMap::from([
        ("registry.example.com", vec![parse("10.0.0.5")]),
        ("api.docs.example.com", vec![parse("10.0.0.6"), parse("1.1.1.1")]),
        ("internal.example.com", vec![parse("10.0.0.5")]),
        ("loopback.example.com", vec![parse("127.0.0.1")]),
        ("metadata.example.com", vec![parse("169.254.169.254")]),
        ("mapped.example.com", vec![parse("::ffff:10.0.0.5"), parse("::ffff:127.0.0.1")]),
        ("slow.example.com", vec![parse(SILENT)]),
        (
            "many.example.com",
            vec![parse("93.184.215.1"), parse("93.184.215.2"), parse("93.184.215.3"), parse("1.1.1.1")],
        ),
    ])
}

/// A door served in-process before an echo server, with the addresses its proxy connected to.
struct Served {
    address: SocketAddr,
    input: tempfile::TempDir,
    out: tempfile::TempDir,
    connected: Arc<Mutex<Vec<SocketAddr>>>,
    stop: tokio::sync::oneshot::Sender<()>,
    served: tokio::task::JoinHandle<Result<DoorUsage, ServeError>>,
}

impl Served {
    fn connected(&self) -> Vec<SocketAddr> {
        self.connected.lock().unwrap().clone()
    }

    /// The usage file as the door first writes it, before it is ready, within 5 seconds.
    async fn written(&self) -> Value {
        let path = self.out.path().join("usage.json");
        for _ in 0..500 {
            if let Some(written) = std::fs::read(&path).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()) {
                return written;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("no usage.json");
    }

    async fn end(self) -> DoorUsage {
        let _ = self.stop.send(());
        self.served.await.unwrap().unwrap()
    }
}

/// A server that echoes each connection's bytes back.
async fn echo() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let (mut read, mut write) = stream.split();
                let _ = tokio::io::copy(&mut read, &mut write).await;
            });
        }
    });
    address
}

async fn serve(config: Value) -> Served {
    let input = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    std::fs::write(input.path().join("door.json"), config.to_string()).unwrap();
    // No key file for a door without the LLM part, which reads none.
    if config.get("keyFile").is_some() {
        std::fs::write(input.path().join("anthropic.key"), "sk-ant-real-key\n").unwrap();
    }
    let echo = echo().await;
    let connected = Arc::new(Mutex::new(Vec::new()));
    let seen = connected.clone();
    let door = Door::open(input.path()).unwrap().with_seam(
        |name, _port| async move {
            names().remove(name.as_str()).ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no such name"))
        },
        move |address: SocketAddr| {
            seen.lock().unwrap().push(address);
            async move {
                if silent(address.ip()) {
                    std::future::pending::<()>().await;
                }
                TcpStream::connect(echo).await
            }
        },
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let shutdown = async move {
        let _ = stopped.await;
    };
    let served = tokio::spawn(cicada_sandbox::door::serve(door, listener, out.path().to_owned(), shutdown));
    Served { address, input, out, connected, stop, served }
}

/// Sends `head` and reads the answer's status line and headers, byte by byte so that no tunnel byte is taken.
async fn ask(door: &Served, head: &str) -> (u16, String, TcpStream) {
    let mut stream = TcpStream::connect(door.address).await.unwrap();
    stream.write_all(head.as_bytes()).await.unwrap();
    let mut answer = Vec::new();
    while !answer.ends_with(b"\r\n\r\n") {
        let mut byte = [0u8];
        assert_eq!(stream.read(&mut byte).await.unwrap(), 1, "{}", String::from_utf8_lossy(&answer));
        answer.push(byte[0]);
    }
    let answer = String::from_utf8(answer).unwrap();
    let status = answer[9..12].parse().unwrap();
    (status, answer, stream)
}

/// A `CONNECT` to `target` with `password` as the password of `Proxy-Authorization: Basic`, or without the header.
async fn connect_with(door: &Served, target: &str, password: Option<&str>) -> (u16, String, TcpStream) {
    let authorization = password.map_or_else(String::new, |password| {
        format!("Proxy-Authorization: Basic {}\r\n", STANDARD.encode(format!("run:{password}")))
    });
    ask(door, &format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n{authorization}\r\n")).await
}

/// A `CONNECT` to `target` with the run token: its status and the stream.
async fn connect(door: &Served, target: &str) -> (u16, TcpStream) {
    let (status, _, stream) = connect_with(door, target, Some(TOKEN)).await;
    (status, stream)
}

/// Sends `text` through a tunnel and reads it back from the echo server.
async fn echoes(stream: &mut TcpStream, text: &str) {
    stream.write_all(text.as_bytes()).await.unwrap();
    let mut back = vec![0u8; text.len()];
    stream.read_exact(&mut back).await.unwrap();
    assert_eq!(back, text.as_bytes());
}

fn refusals(usage: &DoorUsage) -> BTreeMap<String, u64> {
    usage.refusals.clone()
}

fn refused_hosts(usage: &DoorUsage) -> BTreeMap<String, u64> {
    usage.egress.clone().unwrap().refused_hosts
}

/// Scenario: Only the proxy. A door's file with hosts and no LLM part starts without a key file, tunnels to an allowed
/// host, answers the LLM endpoints with 404 with the token, and its usage counts the tunnel and no request.
#[tokio::test]
async fn a_door_without_the_llm_tunnels_and_answers_the_llm_endpoints_404() {
    let door = serve(json!({"format": 1, "token": TOKEN, "egress": hosts()})).await;
    let (status, mut stream) = connect(&door, "api.docs.example.com:443").await;
    assert_eq!(status, 200);
    echoes(&mut stream, "through").await;
    drop(stream);
    let client = reqwest::Client::new();
    for path in ["/v1/messages", "/v1/messages/count_tokens"] {
        let answer = client
            .post(format!("http://{}{path}", door.address))
            .header("x-api-key", TOKEN)
            .header("anthropic-version", "2023-06-01")
            .json(&json!({"model": "claude-opus-5-5", "max_tokens": 10, "messages": []}))
            .send()
            .await
            .unwrap();
        assert_eq!(answer.status(), 404, "{path}");
        let body: Value = answer.json().await.unwrap();
        assert_eq!(body["error"]["type"], "not_found_error", "{body}");
    }
    let usage = door.end().await;
    assert_eq!(usage.egress.as_ref().map(|egress| egress.tunnels), Some(1));
    assert!(usage.requests.is_empty() && usage.models.is_empty(), "{usage:?}");
    assert_eq!((usage.cost_nano_usd, usage.budget_exceeded), (0, false));
    assert_eq!(refusals(&usage), BTreeMap::from([("path".to_owned(), 2)]));
}

/// Scenario: Ready without the LLM. A door from a `door.json` with only `format`, `token` and `egress`, and no key file
/// in its input folder, answers `GET /ready` without a token once it listens, as a door with the LLM part does (204).
#[tokio::test]
async fn a_door_without_the_llm_is_ready() {
    let door = serve(json!({"format": 1, "token": TOKEN, "egress": hosts()})).await;
    let inputs: Vec<_> =
        std::fs::read_dir(door.input.path()).unwrap().map(|entry| entry.unwrap().file_name()).collect();
    assert_eq!(inputs, ["door.json"], "no key file to read");
    let answer = reqwest::get(format!("http://{}/ready", door.address)).await.unwrap();
    assert_eq!(answer.status(), 204);
    let usage = door.end().await;
    assert!(usage.requests.is_empty() && usage.refusals.is_empty(), "{usage:?}");
}

#[tokio::test]
async fn a_listed_host_passes_both_ways_through_a_tunnel() {
    let door = serve(config(hosts())).await;
    let (status, answer, mut stream) = connect_with(&door, "Registry.Example.com.:443", Some(TOKEN)).await;
    assert_eq!(status, 200);
    let answer = answer.to_ascii_lowercase();
    assert!(!answer.contains("content-length") && !answer.contains("transfer-encoding"), "{answer}");
    echoes(&mut stream, "hello through the door").await;
    echoes(&mut stream, "and again").await;
    assert_eq!(door.connected(), ["10.0.0.5:443".parse().unwrap()]);
    let (status, mut below) = connect(&door, "api.docs.example.com:443").await;
    assert_eq!(status, 200, "a name below a wildcard; its private address is skipped");
    echoes(&mut below, "below").await;
    assert_eq!(door.connected()[1], "1.1.1.1:443".parse().unwrap());
    drop((stream, below));
    let usage = door.end().await;
    assert_eq!(usage.egress.unwrap().tunnels, 2);
    assert!(usage.refusals.is_empty(), "{:?}", usage.refusals);
}

#[tokio::test]
async fn an_unlisted_host_port_or_address_is_refused_and_counted() {
    let door = serve(config(hosts())).await;
    for target in
        ["registry.example.com:8443", "other.example.com:443", "10.0.0.5:443", "[::1]:443", "docs.example.com:443"]
    {
        let (status, answer, _) = connect_with(&door, target, Some(TOKEN)).await;
        assert_eq!(status, 403, "{target}: {answer}");
    }
    assert!(door.connected().is_empty());
    let usage = door.end().await;
    assert_eq!(refusals(&usage), BTreeMap::from([("egressHost".to_owned(), 5)]));
    let listed = BTreeMap::from(
        [("registry.example.com", 1), ("other.example.com", 1), ("10.0.0.5", 1), ("::1", 1), ("docs.example.com", 1)]
            .map(|(name, count)| (name.to_owned(), count)),
    );
    assert_eq!(refused_hosts(&usage), listed);
}

#[tokio::test]
async fn a_private_address_is_refused_without_private_and_some_never() {
    let door = serve(config(hosts())).await;
    for target in
        ["internal.example.com:443", "loopback.example.com:443", "metadata.example.com:443", "mapped.example.com:443"]
    {
        let (status, answer, _) = connect_with(&door, target, Some(TOKEN)).await;
        assert_eq!(status, 403, "{target}: {answer}");
    }
    assert!(door.connected().is_empty(), "no connection opened");
    let usage = door.end().await;
    assert_eq!(refusals(&usage), BTreeMap::from([("egressPrivate".to_owned(), 4)]));
    assert_eq!(refused_hosts(&usage).len(), 4);
}

#[tokio::test]
async fn a_wrong_token_is_407_counted_and_none_407_uncounted() {
    let door = serve(config(hosts())).await;
    let (status, answer, _) = connect_with(&door, "registry.example.com:443", None).await;
    assert_eq!(status, 407);
    assert!(answer.to_ascii_lowercase().contains("proxy-authenticate: basic realm=\"door\""), "{answer}");
    let (status, answer, _) = connect_with(&door, "registry.example.com:443", Some("another")).await;
    assert_eq!(status, 407);
    assert!(answer.to_ascii_lowercase().contains("proxy-authenticate"), "{answer}");
    let bearer = "CONNECT registry.example.com:443 HTTP/1.1\r\nProxy-Authorization: Bearer run-token-7f3a\r\n\r\n";
    assert_eq!(ask(&door, bearer).await.0, 407);
    assert!(door.connected().is_empty());
    let usage = door.end().await;
    assert_eq!(refusals(&usage), BTreeMap::from([("egressToken".to_owned(), 2)]));
    assert_eq!(usage.egress.unwrap().tunnels, 0);
}

#[tokio::test]
async fn the_tunnel_past_the_most_is_503() {
    let door = serve(config(hosts())).await;
    let mut open = Vec::new();
    for _ in 0..TUNNELS {
        let (status, stream) = connect(&door, "registry.example.com:443").await;
        assert_eq!(status, 200);
        open.push(stream);
    }
    assert_eq!(connect(&door, "registry.example.com:443").await.0, 503);
    let mut first = open.remove(0);
    first.shutdown().await.unwrap();
    let mut rest = Vec::new();
    // The closed tunnel's place comes free once the door sees its end.
    let reopened = loop {
        let (status, stream) = connect(&door, "registry.example.com:443").await;
        if status == 200 {
            break stream;
        }
        assert_eq!(status, 503);
        rest.push(stream);
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    drop((open, reopened, first));
    let usage = door.end().await;
    assert_eq!(usage.egress.unwrap().tunnels, TUNNELS as u64 + 1);
    assert_eq!(usage.refusals["egressBusy"], 1 + rest.len() as u64);
}

#[tokio::test]
async fn a_name_that_does_not_resolve_is_502_and_not_counted() {
    let door = serve(config(hosts())).await;
    assert_eq!(connect(&door, "nowhere.example.com:443").await.0, 502);
    let usage = door.end().await;
    assert!(usage.refusals.is_empty(), "{:?}", usage.refusals);
    assert!(refused_hosts(&usage).is_empty());
}

#[tokio::test(start_paused = true)]
async fn an_address_that_does_not_answer_is_504_after_10_seconds() {
    let door = serve(config(hosts())).await;
    let start = tokio::time::Instant::now();
    assert_eq!(connect(&door, "slow.example.com:443").await.0, 504);
    assert!(start.elapsed() >= Duration::from_secs(10), "{:?}", start.elapsed());
    let usage = door.end().await;
    assert!(usage.refusals.is_empty(), "{:?}", usage.refusals);
}

#[tokio::test(start_paused = true)]
async fn each_attempt_has_its_own_10_seconds_and_at_most_3_addresses_are_tried() {
    let door = serve(config(hosts())).await;
    let start = tokio::time::Instant::now();
    assert_eq!(connect(&door, "many.example.com:443").await.0, 504);
    assert!(start.elapsed() >= Duration::from_secs(30), "{:?}", start.elapsed());
    let tried: Vec<SocketAddr> =
        ["93.184.215.1:443", "93.184.215.2:443", "93.184.215.3:443"].map(|address| address.parse().unwrap()).into();
    assert_eq!(door.connected(), tried, "the fourth address is not tried");
    door.end().await;
}

#[tokio::test]
async fn plain_http_is_refused() {
    let door = serve(config(hosts())).await;
    let (status, answer, _) =
        ask(&door, "GET http://registry.example.com/ HTTP/1.1\r\nHost: registry.example.com\r\n\r\n").await;
    assert_eq!(status, 403, "{answer}");
    assert!(door.connected().is_empty());
    let usage = door.end().await;
    assert_eq!(refusals(&usage), BTreeMap::from([("egressPlainHttp".to_owned(), 1)]));
}

#[tokio::test]
async fn refused_hosts_stop_at_32_names_and_list_no_junk() {
    let door = serve(config(hosts())).await;
    for index in 0..=REFUSED_HOSTS {
        assert_eq!(connect(&door, &format!("host{index}.example.com:443")).await.0, 403);
    }
    assert_eq!(connect(&door, "host0.example.com:443").await.0, 403, "a listed name counts on");
    assert_eq!(connect(&door, "bad_name.example.com:443").await.0, 403);
    assert_eq!(connect(&door, "noport.example.com").await.0, 403);
    let usage = door.end().await;
    assert_eq!(usage.refusals["egressHost"], REFUSED_HOSTS as u64 + 4);
    let listed = refused_hosts(&usage);
    assert_eq!(listed.len(), REFUSED_HOSTS);
    assert_eq!(listed["host0.example.com"], 2);
    assert!(!listed.contains_key(&format!("host{REFUSED_HOSTS}.example.com")), "the 33rd name");
    assert!(listed.keys().all(|name| name.starts_with("host")), "{listed:?}");
}

#[tokio::test]
async fn the_usage_has_egress_once_hosts_are_listed_or_a_connect_came() {
    let listed = serve(config(hosts())).await;
    assert_eq!(listed.written().await["egress"], json!({"tunnels": 0, "refusedHosts": {}}));
    listed.end().await;

    let without = serve(config(Value::Null)).await;
    let written = without.written().await;
    assert!(written.get("egress").is_none(), "{written}");
    let (status, _, _) = ask(&without, "GET http://example.com/ HTTP/1.1\r\nHost: example.com\r\n\r\n").await;
    assert_eq!(status, 403, "plain HTTP is no CONNECT");
    assert_eq!(without.end().await.egress, None);

    let asked = serve(config(Value::Null)).await;
    assert_eq!(connect(&asked, "registry.example.com:443").await.0, 403);
    let usage = asked.end().await;
    assert_eq!(usage.egress.unwrap().refused_hosts["registry.example.com"], 1);
}

#[tokio::test]
async fn the_stop_cuts_a_tunnel_still_open_after_its_grace() {
    let door = serve(config(hosts())).await;
    let (status, mut stream) = connect(&door, "registry.example.com:443").await;
    assert_eq!(status, 200);
    echoes(&mut stream, "open").await;
    // Virtual time from here, once the tunnel is open: paused from the start, the time would pass on while the door
    // connects to the echo server, and its connect time-out could end the connection first.
    tokio::time::pause();
    let start = tokio::time::Instant::now();
    let usage = door.end().await;
    assert!(start.elapsed() >= Duration::from_secs(5), "{:?}", start.elapsed());
    assert_eq!(usage.egress.unwrap().tunnels, 1);
    let mut rest = Vec::new();
    assert_eq!(stream.read_to_end(&mut rest).await.unwrap(), 0, "the tunnel is closed");
}
