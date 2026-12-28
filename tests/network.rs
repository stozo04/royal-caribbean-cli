//! Only loopback sockets. The test proxy never forwards a request.
use rcgen::{BasicConstraints, CertificateParams, IsCa, Issuer, KeyPair};
use rustls::{ServerConfig, ServerConnection, StreamOwned, pki_types::PrivatePkcs8KeyDer};
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::Path,
    process::{Command, Output, Stdio},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};
use tempfile::tempdir;

fn cli(root: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_royal-caribbean-cli"));
    for key in [
        "HTTPS_PROXY",
        "https_proxy",
        "ALL_PROXY",
        "all_proxy",
        "NO_PROXY",
        "no_proxy",
        "HTTP_PROXY",
        "http_proxy",
        "SSL_CERT_FILE",
        "SSL_CERT_DIR",
        "ROYAL_CARIBBEAN_SAILING_ID",
    ] {
        cmd.env_remove(key);
    }
    cmd.current_dir(root)
        .env("HOME", root)
        .env("XDG_DATA_HOME", root)
        .env("LOCALAPPDATA", root)
        .env("ROYAL_CARIBBEAN_REQUIRE_PROXY", "1")
        .arg("--json");
    cmd
}

fn result(out: Output, status: i32) -> Value {
    for stream in [&out.stdout, &out.stderr] {
        let text = String::from_utf8_lossy(stream);
        for secret in ["canary", "127.0.0.1", "creds.example", "PRIVATE KEY"] {
            assert!(!text.contains(secret), "unredacted diagnostic");
        }
    }
    assert_eq!(out.status.code(), Some(status), "{out:?}");
    if status == 0 {
        assert!(out.stderr.is_empty());
        serde_json::from_slice(&out.stdout).unwrap()
    } else {
        assert!(out.stdout.is_empty());
        serde_json::from_slice::<Value>(&out.stderr).unwrap()["error"].clone()
    }
}

#[test]
fn offline_doctor_describes_route_without_using_it_or_exposing_secrets() {
    let temp = tempdir().unwrap();
    let mut cmd = cli(temp.path());
    cmd.env("HTTPS_PROXY", "http://127.0.0.1:1")
        .env("ALL_PROXY", "socks5://wrong.invalid")
        .env("NO_PROXY", "localhost, .internal")
        .env("ROYAL_CARIBBEAN_SAILING_ID", "canary")
        .arg("doctor");
    let info = result(cmd.output().unwrap(), 0);
    assert_eq!(info["mcp"], "not_checked");
    assert_eq!(info["network"]["proxy_variable"], "HTTPS_PROXY");
    assert_eq!(info["network"]["proxy"], "http_connect");
    assert_eq!(info["network"]["tls_verification"], true);
    cmd.env("HTTPS_PROXY", "https://user:canary@creds.example:443");
    let info = result(cmd.output().unwrap(), 0);
    assert_eq!(info["network"]["proxy"], "https_connect");
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 0);
}

#[test]
fn missing_invalid_and_conflicting_routes_cannot_fall_back() {
    let temp = tempdir().unwrap();
    let mut cmd = cli(temp.path());
    cmd.arg("doctor");
    for (key, value, kind) in [
        ("HTTP_PROXY", "http://127.0.0.1:1", "proxy_required"),
        ("https_proxy", "socks5://creds.example", "proxy_config"),
        (
            "HTTPS_PROXY",
            "http://user:canary@creds.example:80",
            "proxy_config",
        ),
        ("HTTPS_PROXY", "not a url canary", "proxy_config"),
    ] {
        cmd.env(key, value);
        assert_eq!(result(cmd.output().unwrap(), 78)["kind"], kind);
    }
    cmd.env("HTTPS_PROXY", "http://127.0.0.1:1")
        .env("no_proxy", "api.cruisemeter.com");
    assert_eq!(result(cmd.output().unwrap(), 78)["kind"], "proxy_conflict");
    let plan = result(cmd.args(["--online", "--dry-run"]).output().unwrap(), 0);
    assert_eq!(plan["requests"][0]["initialize"], true);
    assert_eq!(plan["requests"][0]["tools"], json!([]));
    assert_eq!(plan["would_save_baseline"], false);
}

#[test]
fn explicit_ca_errors_stop_before_network_or_state() {
    let temp = tempdir().unwrap();
    let mut cmd = cli(temp.path());
    let path = temp.path().join("canary.pem");
    cmd.args(["check", "--sailing", "42"])
        .env("all_proxy", "http://127.0.0.1:1")
        .env("SSL_CERT_FILE", &path);
    assert_eq!(result(cmd.output().unwrap(), 78)["kind"], "ca_config");
    fs::write(&path, "no certificates").unwrap();
    assert_eq!(result(cmd.output().unwrap(), 78)["kind"], "ca_config");
    fs::write(
        &path,
        "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n",
    )
    .unwrap();
    assert_eq!(result(cmd.output().unwrap(), 78)["kind"], "ca_config");
    cmd.env("SSL_CERT_FILE", "canary.pem");
    assert_eq!(result(cmd.output().unwrap(), 78)["kind"], "ca_config");
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 1);
}

#[test]
fn a_valid_directory_does_not_hide_an_empty_ca_file() {
    let temp = tempdir().unwrap();
    let path = temp.path().join("canary.pem");
    let directory = temp.path().join("anchors");
    fs::create_dir(&directory).unwrap();
    let (_, pem) = local_tls("local.invalid");
    fs::write(directory.join("ca.pem"), &pem).unwrap();
    fs::write(&path, "empty").unwrap();
    let mut cmd = cli(temp.path());
    cmd.arg("doctor")
        .env("HTTPS_PROXY", "http://127.0.0.1:1")
        .env("SSL_CERT_FILE", &path)
        .env("SSL_CERT_DIR", &directory);
    assert_eq!(result(cmd.output().unwrap(), 78)["kind"], "ca_config");
    fs::write(&path, pem).unwrap();
    assert_eq!(
        result(cmd.output().unwrap(), 0)["network"]["trust_store"],
        "SSL_CERT_FILE+SSL_CERT_DIR"
    );
}

fn via_proxy(cmd: Command, handle: impl FnOnce(TcpStream)) -> Output {
    loopback(cmd, "http://", |socket| {
        let headers = request_headers(&mut BufReader::new(&socket));
        assert!(headers.starts_with("CONNECT api.cruisemeter.com:443 HTTP/1.1\r\n"));
        assert!(!headers.contains("/mcp"));
        handle(socket);
    })
}

fn loopback(mut cmd: Command, prefix: &str, handle: impl FnOnce(TcpStream)) -> Output {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let mut child = cmd
        .env(
            "HTTPS_PROXY",
            format!("{prefix}{}", listener.local_addr().unwrap()),
        )
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let start = Instant::now();
    let socket = loop {
        match listener.accept() {
            Ok((socket, _)) => break socket,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if child.try_wait().unwrap().is_some() {
                    panic!("no CONNECT: {:?}", child.wait_with_output().unwrap());
                }
                if start.elapsed() > Duration::from_secs(8) {
                    let _ = child.kill();
                    let _ = child.wait();
                    panic!("timed out waiting for local proxy");
                }
                thread::sleep(Duration::from_millis(10));
            }
            Err(e) => panic!("{e}"),
        }
    };
    socket.set_nonblocking(false).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    socket
        .set_write_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    handle(socket);
    let out = child.wait_with_output().unwrap();
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    out
}

fn request_headers(reader: &mut impl BufRead) -> String {
    let mut headers = String::new();
    while !headers.ends_with("\r\n\r\n") {
        assert!(headers.len() < 8192);
        assert_ne!(reader.read_line(&mut headers).unwrap(), 0);
    }
    headers
}

#[test]
fn connect_denial_is_terminal_and_does_not_create_a_baseline() {
    for code in [403, 407] {
        let temp = tempdir().unwrap();
        let mut cmd = cli(temp.path());
        cmd.args(["check", "--sailing", "42"]);
        let out = via_proxy(cmd, |mut socket| {
            write!(
                socket,
                "HTTP/1.1 {code} canary\r\nContent-Length: 0\r\n\r\n"
            )
            .unwrap();
        });
        let err = result(out, 2);
        assert_eq!(err["kind"], "proxy_connect");
        assert_eq!(err["http_status"], code);
        assert_eq!(err["stage"], "initialize");
        assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 0);
    }
}

// Ephemeral test trust anchor. It never leaves the child process's tempdir.
fn local_tls(host: &str) -> (Arc<ServerConfig>, String) {
    let mut root = CertificateParams::default();
    root.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let root_key = KeyPair::generate().unwrap();
    let pem = root.self_signed(&root_key).unwrap().pem();
    let leaf_key = KeyPair::generate().unwrap();
    let leaf = CertificateParams::new(vec![host.into()])
        .unwrap()
        .signed_by(&leaf_key, &Issuer::new(root, root_key))
        .unwrap();
    let key = PrivatePkcs8KeyDer::from(leaf_key.serialize_der());
    let config = ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(vec![leaf.der().clone()], key.into())
    .unwrap();
    (Arc::new(config), pem)
}

fn tunnel(
    mut socket: TcpStream,
    server: Arc<ServerConfig>,
) -> StreamOwned<ServerConnection, TcpStream> {
    socket
        .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
        .unwrap();
    StreamOwned::new(ServerConnection::new(server).unwrap(), socket)
}

fn request(reader: &mut impl BufRead) -> Value {
    let headers = request_headers(reader).to_ascii_lowercase();
    assert!(headers.starts_with("post /mcp http/1.1\r\n"));
    assert!(headers.contains("accept: application/json, text/event-stream"));
    assert!(!headers.contains("authorization:"));
    let size: usize = headers
        .lines()
        .find_map(|s| s.strip_prefix("content-length: "))
        .unwrap()
        .parse()
        .unwrap();
    assert!(size <= 4096);
    let mut data = vec![0; size];
    reader.read_exact(&mut data).unwrap();
    serde_json::from_slice(&data).unwrap()
}

#[test]
fn proxy_then_verified_tls_then_http_denial_is_distinct() {
    let temp = tempdir().unwrap();
    let (server, pem) = local_tls("api.cruisemeter.com");
    let ca = temp.path().join("canary.crt");
    fs::write(&ca, pem).unwrap();
    let mut cmd = cli(temp.path());
    cmd.args(["check", "--sailing", "42"])
        .env("SSL_CERT_FILE", ca);
    let out = via_proxy(cmd, |socket| {
        let mut stream = BufReader::new(tunnel(socket, server));
        assert_eq!(request(&mut stream)["method"], "initialize");
        stream
            .get_mut()
            .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 6\r\n\r\ncanary")
            .unwrap();
        stream.get_mut().flush().unwrap();
    });
    let err = result(out, 2);
    assert_eq!(err["kind"], "access_denied");
    assert_eq!(err["http_status"], 403);
    assert_eq!(err["stage"], "initialize");
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 1);
}

#[test]
fn online_doctor_proves_handshake_without_reading_a_sailing() {
    let temp = tempdir().unwrap();
    let (server, pem) = local_tls("api.cruisemeter.com");
    fs::write(temp.path().join("canary.pem"), pem).unwrap();
    let mut cmd = cli(temp.path());
    cmd.args(["doctor", "--online"])
        .env("SSL_CERT_DIR", temp.path())
        .env("ROYAL_CARIBBEAN_SAILING_ID", "canary");
    let out = via_proxy(cmd, |socket| {
        let mut stream = BufReader::new(tunnel(socket, server));
        let init = request(&mut stream);
        assert_eq!(init["method"], "initialize");
        assert!(init["params"].get("sailing_id").is_none());
        let response = json!({"jsonrpc":"2.0","id":init["id"],
            "result":{"protocolVersion":init["params"]["protocolVersion"],"capabilities":{"tools":{}}}}).to_string();
        write!(stream.get_mut(), "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{response}", response.len()).unwrap();
        stream.get_mut().flush().unwrap();
        assert_eq!(request(&mut stream)["method"], "notifications/initialized");
        stream
            .get_mut()
            .write_all(b"HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\n\r\n")
            .unwrap();
        stream.get_mut().flush().unwrap();
    });
    let report = result(out, 0);
    assert_eq!(report["mcp"], "initialized");
    assert_eq!(report["network"]["trust_store"], "SSL_CERT_DIR");
    assert!(!report.to_string().contains("sailing_id"));
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 1);
}

#[test]
fn untrusted_issuer_and_incorrect_dns_name_are_rejected() {
    for (host, trust_root) in [("api.cruisemeter.com", false), ("wrong.invalid", true)] {
        let temp = tempdir().unwrap();
        let (server, pem) = local_tls(host);
        let mut cmd = cli(temp.path());
        cmd.args(["doctor", "--online"]);
        if trust_root {
            let path = temp.path().join("canary.crt");
            fs::write(&path, pem).unwrap();
            cmd.env("SSL_CERT_FILE", path);
        }
        let out = via_proxy(cmd, |socket| {
            let mut stream = tunnel(socket, server);
            let mut byte = [0u8];
            assert!(!matches!(stream.read(&mut byte), Ok(1)));
        });
        let err = result(out, 2);
        assert_eq!(err["kind"], "tls", "{err}");
        assert_eq!(err["stage"], "initialize");
    }
}

#[test]
fn https_proxy_must_pass_tls_before_connect_and_proxy_auth() {
    for name in ["127.0.0.1", "wrong.invalid"] {
        let temp = tempdir().unwrap();
        let (server, pem) = local_tls(name);
        let path = temp.path().join("canary.pem");
        fs::write(&path, pem).unwrap();
        let mut cmd = cli(temp.path());
        cmd.args(["doctor", "--online"]).env("SSL_CERT_FILE", path);
        let out = loopback(cmd, "https://user:canary@", |socket| {
            let mut stream = BufReader::new(StreamOwned::new(
                ServerConnection::new(server).unwrap(),
                socket,
            ));
            if name == "wrong.invalid" {
                assert!(!matches!(stream.read(&mut [0u8]), Ok(1)));
                return;
            }
            let headers = request_headers(&mut stream);
            assert!(headers.starts_with("CONNECT api.cruisemeter.com:443 HTTP/1.1\r\n"));
            assert!(headers.contains("Proxy-Authorization: Basic "));
            stream
                .get_mut()
                .write_all(
                    b"HTTP/1.1 407 Proxy Authentication Required\r\nContent-Length: 0\r\n\r\n",
                )
                .unwrap();
            stream.get_mut().flush().unwrap();
        });
        let err = result(out, 2);
        if name == "wrong.invalid" {
            assert_eq!(err["kind"], "tls");
        } else {
            assert_eq!(err["kind"], "proxy_connect");
            assert_eq!(err["http_status"], 407);
        }
    }
}
