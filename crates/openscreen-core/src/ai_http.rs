//! Native HTTPS/TLS streaming SSE transport for `openscreen-core::ai` (zero Node/LangChain).
//!
//! - On Windows (`#[cfg(windows)]`), streams TLS HTTPS responses directly through Win32 `winhttp.dll`.
//! - On Unix (`#[cfg(not(windows))]`), streams TLS HTTPS via system `curl --no-buffer`.
//! - Plain `http://127.0.0.1` / `http://localhost` streams directly over `std::net::TcpStream`
//!   for local inference gateways and deterministic integration tests.

use std::fmt;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use serde_json::Value;

use crate::ai::{
    get_provider_definition, parse_sse_turn, AgentTransport, ModelTurnOutput, SseParser,
    SseStreamEvent, TokenUsage, WireProtocol,
};
use crate::secrets::SecretString;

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

#[derive(Clone)]
pub struct HttpsTransportConfig {
    pub provider_id: String,
    pub protocol: WireProtocol,
    pub endpoint_url: String,
    pub api_key: SecretString,
    pub timeout: Duration,
}

impl fmt::Debug for HttpsTransportConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpsTransportConfig")
            .field("provider_id", &self.provider_id)
            .field("protocol", &self.protocol)
            .field("endpoint_url", &self.endpoint_url)
            .field("api_key", &self.api_key)
            .field("timeout", &self.timeout)
            .finish()
    }
}

impl HttpsTransportConfig {
    /// Resolve the wire endpoint & headers from a registered provider ID (`openai`, `anthropic`,
    /// `google`, `minimax`, `openrouter`, `mistral`, `openai-compatible`, `fal`).
    pub fn for_provider(
        provider_id: &str,
        api_key: SecretString,
        base_url_override: Option<&str>,
    ) -> Result<Self> {
        let def = get_provider_definition(provider_id)
            .ok_or_else(|| anyhow::anyhow!("unknown LLM provider `{provider_id}`"))?;
        let base = base_url_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or(def.base_url)
            .ok_or_else(|| anyhow::anyhow!("provider `{}` requires an explicit baseUrl", def.id))?;
        let base_trimmed = base.trim_end_matches('/');
        let endpoint_url = match def.wire_protocol {
            WireProtocol::Anthropic => {
                if base_trimmed.ends_with("/v1/messages") {
                    base_trimmed.to_string()
                } else if base_trimmed.ends_with("/v1") {
                    format!("{base_trimmed}/messages")
                } else {
                    format!("{base_trimmed}/v1/messages")
                }
            }
            WireProtocol::OpenAi => {
                if base_trimmed.ends_with("/chat/completions") {
                    base_trimmed.to_string()
                } else {
                    format!("{base_trimmed}/chat/completions")
                }
            }
        };

        Ok(Self {
            provider_id: def.id.to_string(),
            protocol: def.wire_protocol,
            endpoint_url,
            api_key,
            timeout: Duration::from_secs(120),
        })
    }
}

pub type TextDeltaCallback = Box<dyn FnMut(&str) + Send>;

/// Real streaming HTTPS/HTTP LLM transport invoking [`AgentTransport`].
pub struct HttpsSseTransport {
    pub config: HttpsTransportConfig,
    pub on_text_delta: Option<TextDeltaCallback>,
}

impl HttpsSseTransport {
    pub fn new(config: HttpsTransportConfig) -> Self {
        Self {
            config,
            on_text_delta: None,
        }
    }

    pub fn with_delta_callback(
        mut self,
        cb: impl FnMut(&str) + Send + 'static,
    ) -> Self {
        self.on_text_delta = Some(Box::new(cb));
        self
    }

    fn build_headers(&self) -> Vec<(String, String)> {
        let mut headers = vec![
            ("Content-Type".to_string(), "application/json".to_string()),
            ("Accept".to_string(), "text/event-stream".to_string()),
        ];
        if !self.config.api_key.is_empty() {
            match self.config.protocol {
                WireProtocol::Anthropic => {
                    headers.push(("x-api-key".to_string(), self.config.api_key.expose().to_string()));
                    headers.push(("anthropic-version".to_string(), "2023-06-01".to_string()));
                }
                WireProtocol::OpenAi => {
                    let auth_value = if self.config.provider_id == "fal"
                        || self.config.endpoint_url.contains("fal.run")
                    {
                        format!("Key {}", self.config.api_key.expose())
                    } else {
                        format!("Bearer {}", self.config.api_key.expose())
                    };
                    headers.push(("Authorization".to_string(), auth_value));
                }
            }
        }
        headers
    }

    fn stream_plain_http(&mut self, url: &ParsedHttpUrl, body_json: &str) -> Result<ModelTurnOutput> {
        let addr = format!("{}:{}", url.host, url.port);
        let mut stream = TcpStream::connect(&addr)
            .with_context(|| format!("failed to connect to {addr}"))?;
        stream.set_read_timeout(Some(self.config.timeout))?;
        stream.set_write_timeout(Some(self.config.timeout))?;

        let mut req = format!(
            "POST {} HTTP/1.1\r\nHost: {}\r\nContent-Length: {}\r\nConnection: close\r\n",
            url.path,
            addr,
            body_json.len()
        );
        for (k, v) in self.build_headers() {
            req.push_str(&format!("{k}: {v}\r\n"));
        }
        req.push_str("\r\n");
        req.push_str(body_json);
        stream.write_all(req.as_bytes())?;
        stream.flush()?;

        let mut raw = Vec::new();
        stream.read_to_end(&mut raw)?;
        let resp_text = String::from_utf8_lossy(&raw);
        let Some((head, body)) = resp_text.split_once("\r\n\r\n") else {
            bail!("malformed HTTP response from {addr}");
        };
        let status_code: u16 = head
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        if !(200..300).contains(&status_code) {
            bail!("LLM endpoint HTTP {status_code}: {}", body.chars().take(400).collect::<String>());
        }

        let turn = parse_sse_turn(self.config.protocol, body)?;
        if let Some(cb) = self.on_text_delta.as_mut() {
            if !turn.text.is_empty() {
                cb(&turn.text);
            }
        }
        Ok(turn)
    }

    #[cfg(windows)]
    fn stream_https_native(&mut self, url: &ParsedHttpUrl, body_json: &str) -> Result<ModelTurnOutput> {
        winhttp_post_sse(
            url,
            &self.build_headers(),
            body_json.as_bytes(),
            self.config.protocol,
            self.config.timeout,
            self.on_text_delta.as_mut().map(|b| &mut **b as &mut dyn FnMut(&str)),
        )
    }

    #[cfg(not(windows))]
    fn stream_https_native(&mut self, _url: &ParsedHttpUrl, body_json: &str) -> Result<ModelTurnOutput> {
        use std::process::{Command, Stdio};
        let mut cmd = Command::new("curl");
        cmd.args(["--no-buffer", "-sS", "--fail-with-body", "-X", "POST", &self.config.endpoint_url]);
        for (k, v) in self.build_headers() {
            cmd.args(["-H", &format!("{k}: {v}")]);
        }
        cmd.args(["--data-binary", "@-"]);
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());

        let mut child = cmd.spawn().context("failed to spawn curl for HTTPS SSE")?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(body_json.as_bytes())?;
        }
        let mut sse_out = String::new();
        let mut parser = SseParser::new(self.config.protocol);
        let mut text = String::new();
        let mut tool_calls = Vec::new();
        let mut usage: Option<TokenUsage> = None;

        if let Some(mut stdout) = child.stdout.take() {
            let mut buf = [0u8; 4096];
            loop {
                let n = stdout.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                let chunk = String::from_utf8_lossy(&buf[..n]);
                sse_out.push_str(&chunk);
                for ev in parser.feed(&chunk)? {
                    match ev {
                        SseStreamEvent::TextDelta(t) => {
                            if let Some(cb) = self.on_text_delta.as_deref_mut() {
                                cb(&t);
                            }
                            text.push_str(&t);
                        }
                        SseStreamEvent::ToolCallReady(tc) => tool_calls.push(tc),
                        SseStreamEvent::Usage(u) => usage = Some(u),
                        SseStreamEvent::Done => {}
                    }
                }
            }
        }
        for ev in parser.finish()? {
            match ev {
                SseStreamEvent::TextDelta(t) => text.push_str(&t),
                SseStreamEvent::ToolCallReady(tc) => tool_calls.push(tc),
                SseStreamEvent::Usage(u) => usage = Some(u),
                SseStreamEvent::Done => {}
            }
        }
        let status = child.wait()?;
        if !status.success() {
            let mut detail = sse_out;
            if let Some(mut stderr) = child.stderr.take() {
                let _ = stderr.read_to_string(&mut detail);
            }
            bail!("LLM endpoint: {}", detail.chars().take(400).collect::<String>());
        }
        Ok(ModelTurnOutput {
            text,
            tool_calls,
            usage,
            raw_sse: Some(sse_out),
        })
    }
}

impl AgentTransport for HttpsSseTransport {
    fn complete_turn(&mut self, wire_request_body: &Value) -> Result<ModelTurnOutput> {
        let url = parse_http_url(&self.config.endpoint_url)?;
        let body_json = serde_json::to_string(wire_request_body)?;
        if url.tls {
            self.stream_https_native(&url, &body_json)
        } else {
            self.stream_plain_http(&url, &body_json)
        }
    }
}

#[cfg(windows)]
fn winhttp_post_sse(
    url: &ParsedHttpUrl,
    headers: &[(String, String)],
    body: &[u8],
    protocol: WireProtocol,
    timeout: Duration,
    mut on_delta: Option<&mut dyn FnMut(&str)>,
) -> Result<ModelTurnOutput> {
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
    let ms = timeout.as_millis().min(i32::MAX as u16 as u128) as i32;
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
    let flags = if url.tls { WINHTTP_FLAG_SECURE } else { 0 };
    let req = HandleGuard(unsafe {
        WinHttpOpenRequest(
            conn.0,
            verb_w.as_ptr(),
            path_w.as_ptr(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            flags,
        )
    });
    if req.0.is_null() {
        bail!("WinHttpOpenRequest failed: {}", std::io::Error::last_os_error());
    }

    let mut hdr_block = String::new();
    for (k, v) in headers {
        hdr_block.push_str(&format!("{k}: {v}\r\n"));
    }
    let hdr_w = to_wide(&hdr_block);
    unsafe {
        if WinHttpAddRequestHeaders(req.0, hdr_w.as_ptr(), u32::MAX, WINHTTP_ADDREQ_FLAG_ADD) == 0 {
            bail!("WinHttpAddRequestHeaders failed: {}", std::io::Error::last_os_error());
        }
        if WinHttpSendRequest(
            req.0,
            ptr::null(),
            0,
            body.as_ptr().cast(),
            body.len() as u32,
            body.len() as u32,
            0,
        ) == 0
        {
            bail!("WinHttpSendRequest failed: {}", std::io::Error::last_os_error());
        }
        if WinHttpReceiveResponse(req.0, ptr::null_mut()) == 0 {
            bail!("WinHttpReceiveResponse failed: {}", std::io::Error::last_os_error());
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

    let mut parser = SseParser::new(protocol);
    let mut raw_sse = String::new();
    let mut text = String::new();
    let mut tool_calls = Vec::new();
    let mut usage: Option<TokenUsage> = None;
    let mut buf = [0u8; 4096];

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
            bail!("WinHttpReadData failed: {}", std::io::Error::last_os_error());
        }
        if bytes_read == 0 {
            break;
        }
        let chunk = String::from_utf8_lossy(&buf[..bytes_read as usize]);
        raw_sse.push_str(&chunk);
        if (200..300).contains(&status_code) {
            for ev in parser.feed(&chunk)? {
                match ev {
                    SseStreamEvent::TextDelta(t) => {
                        if let Some(cb) = on_delta.as_deref_mut() {
                            cb(&t);
                        }
                        text.push_str(&t);
                    }
                    SseStreamEvent::ToolCallReady(tc) => tool_calls.push(tc),
                    SseStreamEvent::Usage(u) => usage = Some(u),
                    SseStreamEvent::Done => {}
                }
            }
        }
    }

    if !(200..300).contains(&status_code) {
        bail!(
            "HTTPS LLM endpoint HTTP {status_code}: {}",
            raw_sse.chars().take(400).collect::<String>()
        );
    }
    for ev in parser.finish()? {
        match ev {
            SseStreamEvent::TextDelta(t) => {
                if let Some(cb) = on_delta.as_deref_mut() {
                    cb(&t);
                }
                text.push_str(&t);
            }
            SseStreamEvent::ToolCallReady(tc) => tool_calls.push(tc),
            SseStreamEvent::Usage(u) => usage = Some(u),
            SseStreamEvent::Done => {}
        }
    }

    Ok(ModelTurnOutput {
        text,
        tool_calls,
        usage,
        raw_sse: Some(raw_sse),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::{run_agent_loop, AgentLoopConfig};
    use crate::document::{create_empty_document, AssetKind, AxcutAsset, AxcutClip, RegionOrigin};
    use std::io::BufRead;
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    #[test]
    fn url_parsing_provider_endpoints_and_redacted_debug() {
        let u1 = parse_http_url("https://api.openai.com/v1/chat/completions").unwrap();
        assert!(u1.tls);
        assert_eq!(u1.host, "api.openai.com");
        assert_eq!(u1.port, 443);
        assert_eq!(u1.path, "/v1/chat/completions");

        let cfg = HttpsTransportConfig::for_provider(
            "minimax",
            SecretString::new("sk-minimax-secret-999"),
            None,
        )
        .unwrap();
        assert_eq!(cfg.protocol, WireProtocol::Anthropic);
        assert_eq!(cfg.endpoint_url, "https://api.minimax.io/anthropic/v1/messages");
        assert!(!format!("{cfg:?}").contains("sk-minimax-secret-999"));
    }

    #[test]
    fn fal_provider_resolves_openrouter_endpoint_and_uses_key_auth_header() {
        use crate::ai::{normalize_provider_id, PROVIDER_DEFINITIONS};

        // All 8 existing BYOK LLM providers remain intact alongside `fal`
        for existing in [
            "anthropic",
            "openai",
            "google",
            "mistral",
            "openrouter",
            "minimax",
            "minimax-token-plan",
            "openai-compatible",
        ] {
            assert!(
                PROVIDER_DEFINITIONS.iter().any(|p| p.id == existing),
                "existing provider `{existing}` must remain intact"
            );
        }
        assert_eq!(normalize_provider_id("fal.ai"), Some("fal"));
        assert_eq!(normalize_provider_id("fal-ai"), Some("fal"));

        let fal_def = get_provider_definition("fal").expect("fal provider definition");
        assert_eq!(fal_def.label, "fal.ai (All-in-One)");
        assert_eq!(fal_def.default_model, "google/gemini-4-hydrogen");
        assert!(fal_def.supports_reasoning_effort);
        assert_eq!(fal_def.env_keys, &["FAL_KEY", "FAL_API_KEY"]);

        let cfg = HttpsTransportConfig::for_provider(
            "fal",
            SecretString::new("fal-secret-xyz-123"),
            None,
        )
        .unwrap();
        assert_eq!(cfg.protocol, WireProtocol::OpenAi);
        assert_eq!(
            cfg.endpoint_url,
            "https://fal.run/openrouter/router/openai/v1/chat/completions"
        );
        assert!(!format!("{cfg:?}").contains("fal-secret-xyz-123"));

        let transport = HttpsSseTransport::new(cfg);
        let headers = transport.build_headers();
        assert!(headers.iter().any(|(k, v)| {
            k == "Authorization" && v == "Key fal-secret-xyz-123"
        }));

        // Other OpenAI-compatible providers keep standard `Bearer` auth
        let oa_cfg = HttpsTransportConfig::for_provider(
            "openai",
            SecretString::new("sk-openai-secret"),
            None,
        )
        .unwrap();
        let oa_headers = HttpsSseTransport::new(oa_cfg).build_headers();
        assert!(oa_headers.iter().any(|(k, v)| {
            k == "Authorization" && v == "Bearer sk-openai-secret"
        }));
    }

    #[test]
    fn real_loopback_http_sse_runs_full_agent_loop() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        let handle = std::thread::spawn(move || {
            for turn in 0..2 {
                let (mut sock, _) = listener.accept().unwrap();
                let mut reader = std::io::BufReader::new(sock.try_clone().unwrap());
                let mut content_length = 0usize;
                let mut auth_seen = false;
                loop {
                    let mut line = String::new();
                    let n = reader.read_line(&mut line).unwrap();
                    if n == 0 || line == "\r\n" || line == "\n" {
                        break;
                    }
                    if let Some((k, v)) = line.split_once(':') {
                        if k.trim().eq_ignore_ascii_case("content-length") {
                            content_length = v.trim().parse().unwrap_or(0);
                        } else if k.trim().eq_ignore_ascii_case("authorization")
                            && v.trim() == "Bearer sk-loopback-test"
                        {
                            auth_seen = true;
                        }
                    }
                }
                let mut body = vec![0u8; content_length];
                reader.read_exact(&mut body).unwrap();
                assert!(auth_seen);

                let sse = if turn == 0 {
                    "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_doc\",\"function\":{\"name\":\"getCurrentDocument\",\"arguments\":\"{}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\ndata: [DONE]\n\n"
                } else {
                    "data: {\"choices\":[{\"delta\":{\"content\":\"Project HTTP Demo is 10.0s.\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n"
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\n\r\n{}",
                    sse.len(),
                    sse
                );
                sock.write_all(resp.as_bytes()).unwrap();
            }
        });

        let mut doc = create_empty_document("http_p", "HTTP Demo", "2026-01-01T00:00:00Z");
        doc.assets.push(AxcutAsset {
            id: "a1".into(),
            kind: AssetKind::Video,
            label: "Screen".into(),
            original_path: "screen.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(10.0),
            size_bytes: None,
            video: None,
            audio: None,
            transcription_failure: None,
            camera_track: None,
        });
        doc.timeline.clips.push(AxcutClip {
            id: "clip_1".into(),
            asset_id: "a1".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(10.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 10.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::System,
            reason: "primary".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });

        let streamed = Arc::new(Mutex::new(String::new()));
        let streamed_clone = Arc::clone(&streamed);
        let cfg = HttpsTransportConfig::for_provider(
            "openai",
            SecretString::new("sk-loopback-test"),
            Some(&format!("http://127.0.0.1:{port}")),
        )
        .unwrap();
        let mut transport = HttpsSseTransport::new(cfg).with_delta_callback(move |d| {
            streamed_clone.lock().unwrap().push_str(d);
        });

        let res = run_agent_loop(
            &doc,
            &[],
            "Describe the project.",
            &AgentLoopConfig::default(),
            &mut transport,
        )
        .unwrap();

        assert_eq!(res.turns, 2);
        assert_eq!(res.wire_calls.len(), 1);
        assert_eq!(res.wire_calls[0].name, "getCurrentDocument");
        assert!(res.answer.contains("10.0s"));
        assert_eq!(streamed.lock().unwrap().as_str(), res.answer);
        handle.join().unwrap();
    }
}
