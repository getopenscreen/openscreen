//! Minimal native one-shot HTTP/HTTPS JSON POST transport (zero SSE streaming,
//! zero multi-provider agent loop, zero external TLS crate).
//!
//! Used by `openscreen-app` for URL parsing and one-shot `fal.ai` subtitle translation:
//! - Windows (`#[cfg(windows)]`): TLS HTTPS via Win32 `winhttp.dll`.
//! - Unix (`#[cfg(not(windows))]`): TLS HTTPS via system `curl`.
//! - Plain `http://127.0.0.1` / `http://localhost`: direct `std::net::TcpStream` for local tests.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use anyhow::{bail, Context, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedHttpUrl {
    pub tls: bool,
    pub host: String,
    pub port: u16,
    pub path: String,
}

pub fn parse_http_url(raw: &str) -> Result<ParsedHttpUrl> {
    let trimmed = raw.trim();
    let (tls, rest) = if let Some(r) = trimmed.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = trimmed.strip_prefix("http://") {
        (false, r)
    } else {
        bail!("unsupported URL scheme (expected http:// or https://): `{trimmed}`");
    };

    let (authority, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    if authority.is_empty() {
        bail!("missing host in URL `{trimmed}`");
    }

    let (host, port) = if let Some((h, p)) = authority.rsplit_once(':') {
        if let Ok(port_num) = p.parse::<u16>() {
            (h.to_string(), port_num)
        } else {
            (authority.to_string(), if tls { 443 } else { 80 })
        }
    } else {
        (authority.to_string(), if tls { 443 } else { 80 })
    };

    Ok(ParsedHttpUrl {
        tls,
        host,
        port,
        path: if path.is_empty() {
            "/".to_string()
        } else {
            path.to_string()
        },
    })
}

/// Perform a single one-shot HTTP or HTTPS JSON `POST` request and return `(status_code, body_bytes)`.
pub fn post_json(
    url_str: &str,
    headers: &[(&str, &str)],
    body: &[u8],
    timeout: Duration,
) -> Result<(u16, Vec<u8>)> {
    let url = parse_http_url(url_str)?;
    if !url.tls {
        return post_plain_http(&url, headers, body, timeout);
    }
    post_https_native(&url, url_str, headers, body, timeout)
}

fn post_plain_http(
    url: &ParsedHttpUrl,
    headers: &[(&str, &str)],
    body: &[u8],
    timeout: Duration,
) -> Result<(u16, Vec<u8>)> {
    let addr = format!("{}:{}", url.host, url.port);
    let mut stream =
        TcpStream::connect(&addr).with_context(|| format!("failed to connect to {addr}"))?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;

    let mut req = format!(
        "POST {} HTTP/1.1\r\nHost: {}\r\nContent-Length: {}\r\nConnection: close\r\n",
        url.path,
        addr,
        body.len()
    );
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes())?;
    if !body.is_empty() {
        stream.write_all(body)?;
    }
    stream.flush()?;

    let mut raw = Vec::new();
    stream.read_to_end(&mut raw)?;
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| anyhow::anyhow!("malformed HTTP response from {addr}"))?;
    let head = String::from_utf8_lossy(&raw[..split]);
    let status: u16 = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    Ok((status, raw[split + 4..].to_vec()))
}

#[cfg(windows)]
fn post_https_native(
    url: &ParsedHttpUrl,
    _url_str: &str,
    headers: &[(&str, &str)],
    body: &[u8],
    timeout: Duration,
) -> Result<(u16, Vec<u8>)> {
    use std::ffi::c_void;
    use std::ptr;

    type HInternet = *mut c_void;
    const WINHTTP_ACCESS_TYPE_DEFAULT_PROXY: u32 = 0;
    const WINHTTP_FLAG_SECURE: u32 = 0x0080_0000;
    const WINHTTP_ADDREQ_FLAG_ADD: u32 = 0x2000_0000;
    const WINHTTP_QUERY_STATUS_CODE: u32 = 19;
    const WINHTTP_QUERY_FLAG_NUMBER: u32 = 0x2000_0000;

    #[link(name = "winhttp")]
    extern "system" {
        fn WinHttpOpen(
            psz_agent_w: *const u16,
            dw_access_type: u32,
            psz_proxy_w: *const u16,
            psz_proxy_bypass_w: *const u16,
            dw_flags: u32,
        ) -> HInternet;
        fn WinHttpSetTimeouts(
            h_internet: HInternet,
            n_resolve_timeout: i32,
            n_connect_timeout: i32,
            n_send_timeout: i32,
            n_receive_timeout: i32,
        ) -> i32;
        fn WinHttpConnect(
            h_session: HInternet,
            pswz_server_name: *const u16,
            n_server_port: u16,
            dw_reserved: u32,
        ) -> HInternet;
        fn WinHttpOpenRequest(
            h_connect: HInternet,
            pwsz_verb: *const u16,
            pwsz_object_name: *const u16,
            pwsz_version: *const u16,
            pwsz_referrer: *const u16,
            ppwsz_accept_types: *const *const u16,
            dw_flags: u32,
        ) -> HInternet;
        fn WinHttpAddRequestHeaders(
            h_request: HInternet,
            lpsz_headers: *const u16,
            dw_headers_length: u32,
            dw_modifiers: u32,
        ) -> i32;
        fn WinHttpSendRequest(
            h_request: HInternet,
            lpsz_headers: *const u16,
            dw_headers_length: u32,
            lp_optional: *const c_void,
            dw_optional_length: u32,
            dw_total_length: u32,
            dw_context: usize,
        ) -> i32;
        fn WinHttpReceiveResponse(h_request: HInternet, lp_reserved: *mut c_void) -> i32;
        fn WinHttpQueryHeaders(
            h_request: HInternet,
            dw_info_level: u32,
            pwsz_name: *const u16,
            lp_buffer: *mut c_void,
            lpdw_buffer_length: *mut u32,
            lpdw_index: *mut u32,
        ) -> i32;
        fn WinHttpReadData(
            h_request: HInternet,
            lp_buffer: *mut c_void,
            dw_number_of_bytes_to_read: u32,
            lpdw_number_of_bytes_read: *mut u32,
        ) -> i32;
        fn WinHttpCloseHandle(h_internet: HInternet) -> i32;
    }

    struct HandleGuard(HInternet);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    WinHttpCloseHandle(self.0);
                }
            }
        }
    }

    let to_wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() };
    let ua = to_wide("OpenScreen-Native/0.3");
    let session = HandleGuard(unsafe {
        WinHttpOpen(
            ua.as_ptr(),
            WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
            ptr::null(),
            ptr::null(),
            0,
        )
    });
    if session.0.is_null() {
        bail!("WinHttpOpen failed: {}", std::io::Error::last_os_error());
    }
    let ms = timeout.as_millis().min(180_000) as i32;
    unsafe {
        WinHttpSetTimeouts(session.0, ms, ms, ms, ms);
    }

    let host_w = to_wide(&url.host);
    let conn = HandleGuard(unsafe { WinHttpConnect(session.0, host_w.as_ptr(), url.port, 0) });
    if conn.0.is_null() {
        bail!("WinHttpConnect failed: {}", std::io::Error::last_os_error());
    }

    let verb_w = to_wide("POST");
    let path_w = to_wide(&url.path);
    let req = HandleGuard(unsafe {
        WinHttpOpenRequest(
            conn.0,
            verb_w.as_ptr(),
            path_w.as_ptr(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            WINHTTP_FLAG_SECURE,
        )
    });
    if req.0.is_null() {
        bail!(
            "WinHttpOpenRequest failed: {}",
            std::io::Error::last_os_error()
        );
    }

    if !headers.is_empty() {
        let mut hdr_block = String::new();
        for (k, v) in headers {
            hdr_block.push_str(&format!("{k}: {v}\r\n"));
        }
        let hdr_w = to_wide(&hdr_block);
        unsafe {
            if WinHttpAddRequestHeaders(req.0, hdr_w.as_ptr(), u32::MAX, WINHTTP_ADDREQ_FLAG_ADD)
                == 0
            {
                bail!(
                    "WinHttpAddRequestHeaders failed: {}",
                    std::io::Error::last_os_error()
                );
            }
        }
    }

    unsafe {
        let opt_ptr = if body.is_empty() {
            ptr::null()
        } else {
            body.as_ptr().cast()
        };
        if WinHttpSendRequest(
            req.0,
            ptr::null(),
            0,
            opt_ptr,
            body.len() as u32,
            body.len() as u32,
            0,
        ) == 0
        {
            bail!(
                "WinHttpSendRequest failed: {}",
                std::io::Error::last_os_error()
            );
        }
        if WinHttpReceiveResponse(req.0, ptr::null_mut()) == 0 {
            bail!(
                "WinHttpReceiveResponse failed: {}",
                std::io::Error::last_os_error()
            );
        }
    }

    let mut status_code: u32 = 0;
    let mut status_len: u32 = std::mem::size_of::<u32>() as u32;
    unsafe {
        WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            ptr::null(),
            (&mut status_code as *mut u32).cast(),
            &mut status_len,
            ptr::null_mut(),
        );
    }

    let mut out = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        let mut bytes_read: u32 = 0;
        let ok = unsafe {
            WinHttpReadData(
                req.0,
                buf.as_mut_ptr().cast(),
                buf.len() as u32,
                &mut bytes_read,
            )
        };
        if ok == 0 {
            bail!(
                "WinHttpReadData failed: {}",
                std::io::Error::last_os_error()
            );
        }
        if bytes_read == 0 {
            break;
        }
        out.extend_from_slice(&buf[..bytes_read as usize]);
    }

    Ok((status_code as u16, out))
}

#[cfg(not(windows))]
fn post_https_native(
    _url: &ParsedHttpUrl,
    url_str: &str,
    headers: &[(&str, &str)],
    body: &[u8],
    timeout: Duration,
) -> Result<(u16, Vec<u8>)> {
    use std::process::{Command, Stdio};

    let secs = timeout.as_secs().max(1).to_string();
    let mut cmd = Command::new("curl");
    cmd.args([
        "-sS",
        "-X",
        "POST",
        "--max-time",
        &secs,
        "-w",
        "\n%{http_code}",
        url_str,
    ]);
    for (k, v) in headers {
        cmd.args(["-H", &format!("{k}: {v}")]);
    }
    cmd.args(["--data-binary", "@-"]);
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn().context("failed to spawn curl for HTTPS POST")?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(body)?;
    }
    let output = child.wait_with_output()?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!("HTTPS POST failed: {}", stderr.trim());
    }

    let raw = output.stdout;
    let split = raw
        .iter()
        .rposition(|&b| b == b'\n')
        .ok_or_else(|| anyhow::anyhow!("curl response missing status trailer"))?;
    let status_str = String::from_utf8_lossy(&raw[split + 1..]);
    let status: u16 = status_str
        .trim()
        .parse()
        .with_context(|| format!("invalid HTTP status `{}`", status_str.trim()))?;
    Ok((status, raw[..split].to_vec()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::BufRead;
    use std::net::{Shutdown, TcpListener};

    #[test]
    fn url_parsing_handles_https_http_ports_and_rejects_invalid_schemes() {
        let u1 = parse_http_url("https://fal.run/openrouter/router/openai/v1/chat/completions")
            .unwrap();
        assert!(u1.tls);
        assert_eq!(u1.host, "fal.run");
        assert_eq!(u1.port, 443);
        assert_eq!(u1.path, "/openrouter/router/openai/v1/chat/completions");

        let u2 = parse_http_url("http://127.0.0.1:8080/v1/chat/completions").unwrap();
        assert!(!u2.tls);
        assert_eq!(u2.host, "127.0.0.1");
        assert_eq!(u2.port, 8080);
        assert_eq!(u2.path, "/v1/chat/completions");

        assert!(parse_http_url("ftp://example.com").is_err());
        assert!(parse_http_url("https://").is_err());
    }

    #[test]
    fn post_json_sends_headers_and_body_over_loopback_http() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        let server = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let mut reader = std::io::BufReader::new(sock.try_clone().unwrap());
            let mut content_length = 0usize;
            let mut auth = String::new();
            loop {
                let mut line = String::new();
                let n = reader.read_line(&mut line).unwrap();
                if n == 0 || line == "\r\n" || line == "\n" {
                    break;
                }
                if let Some((k, v)) = line.split_once(':') {
                    if k.trim().eq_ignore_ascii_case("content-length") {
                        content_length = v.trim().parse().unwrap_or(0);
                    } else if k.trim().eq_ignore_ascii_case("authorization") {
                        auth = v.trim().to_string();
                    }
                }
            }
            let mut body = vec![0u8; content_length];
            reader.read_exact(&mut body).unwrap();
            assert_eq!(auth, "Key fal-unit-test-key");
            assert_eq!(String::from_utf8_lossy(&body), r#"{"hello":"world"}"#);

            let resp_body = r#"{"ok":true}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                resp_body.len(),
                resp_body
            );
            sock.write_all(resp.as_bytes()).unwrap();
            sock.flush().unwrap();
            let _ = sock.shutdown(Shutdown::Write);
        });

        let (status, resp_bytes) = post_json(
            &format!("http://127.0.0.1:{port}/chat/completions"),
            &[
                ("Authorization", "Key fal-unit-test-key"),
                ("Content-Type", "application/json"),
            ],
            br#"{"hello":"world"}"#,
            Duration::from_secs(5),
        )
        .unwrap();
        assert_eq!(status, 200);
        assert_eq!(String::from_utf8_lossy(&resp_bytes), r#"{"ok":true}"#);
        server.join().unwrap();
    }
}
