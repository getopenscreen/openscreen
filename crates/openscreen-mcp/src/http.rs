//! Pure-Rust local-only HTTP/1.1 transport for `openscreen-mcp`.
//!
//! Security invariants matching `electron/mcp/openscreen-mcp-server.ts`:
//! - Binds strictly to `127.0.0.1`
//! - Validates `Host` (`127.0.0.1:<port>` or `localhost:<port>`) against DNS rebinding
//! - Validates `Origin` (absent or matching localhost origin)
//! - Constant-time `Authorization: Bearer <token>` check

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use serde_json::json;

use crate::McpServer;

pub fn is_allowed_host(host: Option<&str>, port: u16) -> bool {
    matches!(
        host,
        Some(h) if h.eq_ignore_ascii_case(&format!("127.0.0.1:{port}"))
            || h.eq_ignore_ascii_case(&format!("localhost:{port}"))
    )
}

pub fn is_allowed_origin(origin: Option<&str>, port: u16) -> bool {
    match origin {
        None => true,
        Some(o) => {
            o.eq_ignore_ascii_case(&format!("http://127.0.0.1:{port}"))
                || o.eq_ignore_ascii_case(&format!("http://localhost:{port}"))
        }
    }
}

pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub fn has_valid_bearer(authorization: Option<&str>, expected_token: &str) -> bool {
    let Some(auth) = authorization else {
        return false;
    };
    let Some(presented) = auth.strip_prefix("Bearer ").map(str::trim) else {
        return false;
    };
    !expected_token.is_empty() && constant_time_eq(presented.as_bytes(), expected_token.as_bytes())
}

pub struct McpHttpServer {
    listener: TcpListener,
    addr: SocketAddr,
    token: String,
    server: Arc<McpServer>,
    shutdown: Arc<AtomicBool>,
}

impl McpHttpServer {
    pub fn bind(port: u16, token: impl Into<String>, server: Arc<McpServer>) -> Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", port))
            .with_context(|| format!("failed to bind MCP HTTP server on 127.0.0.1:{port}"))?;
        let addr = listener.local_addr()?;
        Ok(Self {
            listener,
            addr,
            token: token.into(),
            server,
            shutdown: Arc::new(AtomicBool::new(false)),
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    pub fn shutdown_handle(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.shutdown)
    }

    /// Serve HTTP requests synchronously until [`shutdown_handle`] flips to `true`.
    pub fn run(&self) -> Result<()> {
        self.listener.set_nonblocking(true)?;
        while !self.shutdown.load(Ordering::Relaxed) {
            match self.listener.accept() {
                Ok((stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    let _ = self.handle_connection(stream);
                }
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(15));
                }
                Err(err) => return Err(err.into()),
            }
        }
        Ok(())
    }

    /// Handle exactly one incoming TCP connection (helpful for deterministic unit tests).
    pub fn accept_one(&self) -> Result<()> {
        self.listener.set_nonblocking(false)?;
        let (stream, _) = self.listener.accept()?;
        self.handle_connection(stream)
    }

    fn handle_connection(&self, mut stream: TcpStream) -> Result<()> {
        stream.set_read_timeout(Some(Duration::from_secs(10)))?;
        let mut reader = BufReader::new(stream.try_clone()?);

        let mut request_line = String::new();
        if reader.read_line(&mut request_line)? == 0 {
            return Ok(());
        }
        let mut parts = request_line.split_whitespace();
        let method = parts.next().unwrap_or("");
        let _path = parts.next().unwrap_or("/");

        let mut host: Option<String> = None;
        let mut origin: Option<String> = None;
        let mut auth: Option<String> = None;
        let mut content_length: usize = 0;

        loop {
            let mut line = String::new();
            let n = reader.read_line(&mut line)?;
            if n == 0 || line == "\r\n" || line == "\n" {
                break;
            }
            if let Some((k, v)) = line.split_once(':') {
                let k_trim = k.trim();
                let v_trim = v.trim();
                if k_trim.eq_ignore_ascii_case("host") {
                    host = Some(v_trim.to_string());
                } else if k_trim.eq_ignore_ascii_case("origin") {
                    origin = Some(v_trim.to_string());
                } else if k_trim.eq_ignore_ascii_case("authorization") {
                    auth = Some(v_trim.to_string());
                } else if k_trim.eq_ignore_ascii_case("content-length") {
                    content_length = v_trim.parse().unwrap_or(0);
                }
            }
        }

        let port = self.port();
        if !is_allowed_host(host.as_deref(), port) {
            return write_json_response(
                &mut stream,
                403,
                "Forbidden",
                &json!({ "jsonrpc": "2.0", "error": { "code": -32000, "message": "Forbidden Host header" }, "id": null })
                    .to_string(),
            );
        }
        if !is_allowed_origin(origin.as_deref(), port) {
            return write_json_response(
                &mut stream,
                403,
                "Forbidden",
                &json!({ "jsonrpc": "2.0", "error": { "code": -32000, "message": "Forbidden Origin header" }, "id": null })
                    .to_string(),
            );
        }
        if !has_valid_bearer(auth.as_deref(), &self.token) {
            return write_json_response(
                &mut stream,
                401,
                "Unauthorized",
                &json!({ "jsonrpc": "2.0", "error": { "code": -32000, "message": "Invalid or missing bearer token" }, "id": null })
                    .to_string(),
            );
        }
        if !method.eq_ignore_ascii_case("POST") {
            return write_json_response(
                &mut stream,
                405,
                "Method Not Allowed",
                &json!({ "jsonrpc": "2.0", "error": { "code": -32000, "message": "Use POST for JSON-RPC requests" }, "id": null })
                    .to_string(),
            );
        }

        let mut body_bytes = vec![0u8; content_length.min(16 * 1024 * 1024)];
        reader.read_exact(&mut body_bytes)?;
        let body_str = String::from_utf8_lossy(&body_bytes);

        match self.server.handle_json_str(&body_str) {
            Some(resp_json) => write_json_response(&mut stream, 200, "OK", &resp_json),
            None => write_empty_response(&mut stream, 202, "Accepted"),
        }
    }
}

fn write_json_response(stream: &mut TcpStream, code: u16, reason: &str, body: &str) -> Result<()> {
    let header = format!(
        "HTTP/1.1 {code} {reason}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(header.as_bytes())?;
    stream.write_all(body.as_bytes())?;
    stream.flush()?;
    Ok(())
}

fn write_empty_response(stream: &mut TcpStream, code: u16, reason: &str) -> Result<()> {
    let header = format!(
        "HTTP/1.1 {code} {reason}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(header.as_bytes())?;
    stream.flush()?;
    Ok(())
}
