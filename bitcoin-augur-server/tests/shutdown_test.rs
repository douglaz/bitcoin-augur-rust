//! The server program must stop when it is told to, whatever it is waiting for.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use tempfile::TempDir;

/// Kills the server when a test fails.
struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
    }
}

#[test]
fn sigterm_stops_the_server() -> anyhow::Result<()> {
    stops_while_the_node_and_a_client_are_silent("TERM")
}

#[test]
fn sigint_stops_the_server() -> anyhow::Result<()> {
    stops_while_the_node_and_a_client_are_silent("INT")
}

fn stops_while_the_node_and_a_client_are_silent(signal: &str) -> anyhow::Result<()> {
    let node = TcpListener::bind("127.0.0.1:0")?;
    let port = TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
    let data = TempDir::new()?;
    let child = Command::new(env!("CARGO_BIN_EXE_bitcoin-augur-server"))
        .current_dir(data.path())
        .env("HOME", data.path())
        .env("AUGUR_BITCOIN_RPC_USERNAME", "u")
        .env(
            "AUGUR_BITCOIN_RPC_URL",
            format!("http://{}", node.local_addr()?),
        )
        .args(["--host", "127.0.0.1", "--port", &port.to_string()])
        .stderr(Stdio::null())
        .spawn()?;
    let mut server = Server(child);

    // The node takes the call and never answers it.
    let (mut call, _) = node.accept()?;
    assert!(call.read(&mut [0; 100])? > 0);
    // This client never finishes its request.
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut client = loop {
        match TcpStream::connect(("127.0.0.1", port)) {
            Ok(client) => break client,
            Err(e) if Instant::now() > deadline => return Err(e.into()),
            Err(_) => std::thread::sleep(Duration::from_millis(20)),
        }
    };
    client.write_all(b"GET /health HTTP/1.1\r\n")?;

    let id = server.0.id().to_string();
    assert!(Command::new("kill")
        .args(["-s", signal, &id])
        .status()?
        .success());
    let start = Instant::now();
    let status = loop {
        if let Some(status) = server.0.try_wait()? {
            break status;
        }
        assert!(start.elapsed() < Duration::from_secs(10), "still running");
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(status.code(), Some(0), "{signal}");
    Ok(())
}
