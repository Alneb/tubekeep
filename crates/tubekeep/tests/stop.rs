//! The real binary stops on SIGTERM while a page holds its live-events stream open. Before the fix, axum's
//! graceful shutdown waited for that stream forever, and every `systemctl restart` ended in podman's SIGKILL.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[cfg(unix)]
#[test]
fn sigterm_stops_the_server_with_a_live_page_open() {
    let lib = tempfile::tempdir().expect("library");
    let port = TcpListener::bind("127.0.0.1:0").expect("free port").local_addr().expect("addr").port();
    let mut server = Command::new(env!("CARGO_BIN_EXE_tubekeep"))
        .args(["--library", &lib.path().display().to_string(), "serve", "--listen", &format!("127.0.0.1:{port}")])
        .args(["--auth", "proxy", "--dev-user", "alex"])
        .env_remove("TUBEKEEP_STATE")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn");
    let started = Instant::now();
    let mut page = loop {
        match TcpStream::connect(("127.0.0.1", port)) {
            Ok(s) => break s,
            Err(_) if started.elapsed() < Duration::from_secs(20) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => {
                let _ = server.kill();
                panic!("the server did not listen: {e}");
            }
        }
    };
    page.write_all(b"GET /api/v1/events HTTP/1.1\r\nHost: x\r\nAccept: text/event-stream\r\n\r\n").expect("request");
    page.set_read_timeout(Some(Duration::from_secs(5))).expect("timeout");
    let mut first = [0u8; 256];
    let n = page.read(&mut first).expect("the stream answers");
    assert!(String::from_utf8_lossy(&first[..n]).contains("text/event-stream"), "not a live-events stream");

    let sent = Instant::now();
    assert!(Command::new("kill").args(["-TERM", &server.id().to_string()]).status().expect("kill").success());
    while server.try_wait().expect("wait").is_none() {
        if sent.elapsed() > Duration::from_secs(5) {
            let _ = server.kill();
            panic!("still running 5 s after SIGTERM with a page open (podman would SIGKILL it)");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    drop(page);
}
