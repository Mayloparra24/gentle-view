//! A minimal MCP client for the tests: it starts `gentle-view mcp` and speaks
//! newline-delimited JSON-RPC 2.0 over its standard input and output, which is
//! how an MCP client talks to a stdio server.
//!
//! Every exchange has a deadline, so a server that stops answering fails the
//! test instead of hanging the suite, and the server is killed when the client
//! is dropped.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use assert_cmd::cargo::CommandCargoExt;
use serde_json::{Value, json};

/// Deadline for one exchange with the server.
pub const TIMEOUT: Duration = Duration::from_secs(60);

/// Protocol version the tests negotiate with the server.
pub const PROTOCOL_VERSION: &str = "2025-06-18";

/// Counter that keeps the scratch file names of parallel tests apart.
static SCRATCH: AtomicU32 = AtomicU32::new(0);

/// A running `gentle-view mcp`, past its `initialize` handshake.
pub struct McpClient {
    child: Child,
    stdin: ChildStdin,
    answers: Receiver<String>,
    stderr_file: PathBuf,
    next_id: u64,
}

impl McpClient {
    /// Start the server and complete the MCP handshake.
    pub fn start() -> Self {
        let stderr_file = std::env::temp_dir().join(format!(
            "gentle-view-mcp-stderr-{}-{}.log",
            std::process::id(),
            SCRATCH.fetch_add(1, Ordering::Relaxed)
        ));
        let mut child = Command::cargo_bin("gentle-view")
            .expect("binary is built")
            .arg("mcp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(fs::File::create(&stderr_file).expect("scratch file for stderr"))
            .spawn()
            .expect("failed to run gentle-view mcp");
        let stdin = child.stdin.take().expect("piped stdin");
        let stdout = child.stdout.take().expect("piped stdout");
        let (sender, answers) = mpsc::channel();
        // Reading happens on its own thread, so a missing answer shows up as a
        // deadline instead of a test that never returns.
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                match line {
                    Ok(line) => {
                        if sender.send(line).is_err() {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
        });

        let mut client = Self {
            child,
            stdin,
            answers,
            stderr_file,
            next_id: 1,
        };
        let initialized = client.request(
            "initialize",
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {},
                "clientInfo": {
                    "name": "gentle-view tests",
                    "version": env!("CARGO_PKG_VERSION"),
                },
            }),
        );
        assert!(
            initialized.get("error").is_none(),
            "initialize must succeed, but the server answered:\n{initialized}\nstderr:\n{}",
            client.stderr()
        );
        let result = &initialized["result"];
        assert!(
            result["serverInfo"]["name"].is_string(),
            "initialize must report the server name, got:\n{initialized}"
        );
        assert!(
            result["capabilities"]["tools"].is_object(),
            "the server must advertise the tools capability, got:\n{initialized}"
        );
        client.notify("notifications/initialized", json!({}));
        client
    }

    /// Send one request and return the whole response, whatever it holds.
    pub fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send(json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        }));
        loop {
            let message = self.read();
            if message["id"] == json!(id) {
                return message;
            }
            // Anything else is a notification; the next read takes the answer.
        }
    }

    /// Send one notification, which has no answer.
    pub fn notify(&mut self, method: &str, params: Value) {
        self.send(json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    /// One successful answer, failing the test on a protocol error.
    pub fn result(&mut self, method: &str, params: Value) -> Value {
        let response = self.request(method, params);
        assert!(
            response.get("error").is_none(),
            "{method} must succeed, but the server answered:\n{response}"
        );
        response["result"].clone()
    }

    /// Call one tool and return its `CallToolResult`.
    pub fn call_tool(&mut self, name: &str, arguments: Value) -> Value {
        self.result("tools/call", json!({"name": name, "arguments": arguments}))
    }

    fn send(&mut self, message: Value) {
        let mut line = serde_json::to_string(&message).expect("a message is JSON");
        line.push('\n');
        if let Err(error) = self
            .stdin
            .write_all(line.as_bytes())
            .and_then(|()| self.stdin.flush())
        {
            panic!(
                "cannot send {} to the server: {error}\nstderr:\n{}",
                message["method"],
                self.stderr()
            );
        }
    }

    fn read(&mut self) -> Value {
        let answer = self.answers.recv_timeout(TIMEOUT);
        let line = match answer {
            Ok(line) => line,
            Err(RecvTimeoutError::Timeout) => panic!(
                "the server sent no answer within {TIMEOUT:?}\nstderr:\n{}",
                self.stderr()
            ),
            Err(RecvTimeoutError::Disconnected) => {
                let status = self.child.wait();
                panic!(
                    "the server closed its output: {status:?}\nstderr:\n{}",
                    self.stderr()
                )
            }
        };
        let message: Value = serde_json::from_str(&line).unwrap_or_else(|error| {
            panic!("stdout must carry only protocol messages, but it printed:\n{line}\n({error})")
        });
        assert_eq!(
            message["jsonrpc"], "2.0",
            "every message on stdout must be JSON-RPC 2.0, got:\n{message}"
        );
        message
    }

    /// What the server wrote to stderr, which is where its logs belong.
    pub fn stderr(&self) -> String {
        fs::read_to_string(&self.stderr_file).unwrap_or_default()
    }
}

impl Drop for McpClient {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_file(&self.stderr_file);
    }
}
