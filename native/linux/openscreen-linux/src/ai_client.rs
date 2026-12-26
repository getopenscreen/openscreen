//! Real `HttpsSseTransport` wiring for `ChatStripPanelWidget` using
//! `openscreen_core::ai_http` and `LinuxSecretServiceStore`.

use std::path::Path;

use anyhow::Result;
use openscreen_app::agent_host::{run_mcp_chat_turn, DEFAULT_CHAT_MAX_TURNS};
use openscreen_core::ai::{
    get_provider_definition, AgentLoopConfig, AgentRunResult, ChatMessage,
};
use openscreen_core::ai_http::{HttpsSseTransport, HttpsTransportConfig, TextDeltaCallback};
use openscreen_core::document::AxcutDocument;
use openscreen_core::secrets::{
    resolve_provider_api_key, CredentialSource, SecretStore, SecretString,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedProviderAuth {
    pub provider_id: String,
    pub model: String,
    pub base_url: Option<String>,
    pub api_key: Option<SecretString>,
    pub source: CredentialSource,
}

pub fn resolve_provider_auth(
    vault: &dyn SecretStore,
    provider_id: &str,
    model_override: Option<&str>,
    base_url_override: Option<&str>,
) -> Result<ResolvedProviderAuth> {
    let def = get_provider_definition(provider_id)
        .ok_or_else(|| anyhow::anyhow!("unsupported provider `{provider_id}`"))?;
    let (api_key, source) = resolve_provider_api_key(vault, def.id, def.env_keys)?;
    let model = model_override
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .unwrap_or(def.default_model)
        .to_string();
    if model.is_empty() {
        anyhow::bail!("No model chosen for `{}`. Open AI settings to pick one.", def.id);
    }
    let base_url = base_url_override
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .map(ToOwned::to_owned);
    Ok(ResolvedProviderAuth {
        provider_id: def.id.to_string(),
        model,
        base_url,
        api_key,
        source,
    })
}

/// Execute one agent turn against a real `HttpsSseTransport` endpoint (HTTPS via curl on Linux
/// or plain HTTP loopback `http://127.0.0.1:<port>` for local gateways and integration tests)
/// backed by the SSOT `openscreen-mcp` tool host.
pub fn run_live_https_agent_turn(
    config_dir: &Path,
    doc: &AxcutDocument,
    history: &[ChatMessage],
    user_prompt: &str,
    auth: &ResolvedProviderAuth,
    allow_agent_edits: bool,
    on_delta: Option<TextDeltaCallback>,
) -> Result<AgentRunResult> {
    let key = auth.api_key.clone().unwrap_or_default();
    if key.is_empty() && auth.base_url.is_none() {
        anyhow::bail!(
            "No API key configured for `{}`. Open AI Preferences to save a key in Secret Service.",
            auth.provider_id
        );
    }
    let cfg = HttpsTransportConfig::for_provider(&auth.provider_id, key, auth.base_url.as_deref())?;
    let mut transport = HttpsSseTransport::new(cfg);
    if let Some(cb) = on_delta {
        transport.on_text_delta = Some(cb);
    }
    let loop_cfg = AgentLoopConfig {
        provider_id: auth.provider_id.clone(),
        model: auth.model.clone(),
        allow_agent_edits,
        reasoning_effort: None,
        max_turns: DEFAULT_CHAT_MAX_TURNS,
    };
    run_mcp_chat_turn(config_dir, doc, history, user_prompt, &loop_cfg, &mut transport)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{Shutdown, TcpListener};

    use openscreen_core::document::create_empty_document;
    use openscreen_core::secrets::{llm_secret_account, InMemorySecretStore};

    #[test]
    fn https_sse_transport_executes_loopback_sse_with_vault_secret() {
        let vault = InMemorySecretStore::new();
        vault
            .set_secret(
                &llm_secret_account("openai"),
                &SecretString::new("sk-loopback-test"),
            )
            .unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(sock.try_clone().unwrap());
            let mut headers = String::new();
            let mut content_length = 0usize;
            loop {
                let mut line = String::new();
                let n = reader.read_line(&mut line).unwrap();
                if n == 0 || line == "\r\n" || line == "\n" {
                    break;
                }
                if let Some((k, v)) = line.split_once(':') {
                    if k.trim().eq_ignore_ascii_case("content-length") {
                        content_length = v.trim().parse().unwrap_or(0);
                    }
                }
                headers.push_str(&line);
            }
            let mut body = vec![0u8; content_length];
            reader.read_exact(&mut body).unwrap();
            assert!(headers.contains("Authorization: Bearer sk-loopback-test"));
            let sse_body = concat!(
                "data: {\"choices\":[{\"delta\":{\"content\":\"Applied \"}}]}\n\n",
                "data: {\"choices\":[{\"delta\":{\"content\":\"cut.\"}}]}\n\n",
                "data: [DONE]\n\n"
            );
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                sse_body.len(),
                sse_body
            );
            sock.write_all(resp.as_bytes()).unwrap();
            sock.flush().unwrap();
            let _ = sock.shutdown(Shutdown::Write);
        });

        let base = format!("http://127.0.0.1:{port}");
        let auth = resolve_provider_auth(&vault, "openai", Some("gpt-4o"), Some(&base)).unwrap();
        assert_eq!(auth.source, CredentialSource::Vault);

        let doc = create_empty_document("ai_http", "AI HTTP", "2026-01-01T00:00:00Z");
        let tmp = std::env::temp_dir().join("openscreen_linux_ai_client_test");
        let res = run_live_https_agent_turn(&tmp, &doc, &[], "Summarize", &auth, true, None).unwrap();
        assert_eq!(res.answer, "Applied cut.");
        assert_eq!(res.final_history.len(), 2);
        server.join().unwrap();
    }
}
