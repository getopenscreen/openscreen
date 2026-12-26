//! Clean `fal.ai` key lookup and one-shot subtitle/caption translation client for Linux.
//!
//! Chat editing runs exclusively through external ACP agents via `openscreen_app::acp_runtime`.
//! This module intentionally contains ZERO custom LLM agent loops or SSE chat loops.

use std::collections::BTreeMap;

use anyhow::Result;
use openscreen_app::settings_store::resolve_tts_api_key;
use openscreen_app::transcript_ops::{
    translate_segments_via_fal, translate_segments_via_fal_with_base_url,
    DEFAULT_FAL_TRANSLATE_MODEL,
};
use openscreen_core::secrets::{SecretStore, SecretString};

/// Resolve the configured `fal.ai` API key from environment (`FAL_KEY` / `FAL_API_KEY`)
/// or the Linux Secret Service vault (`openscreen.llm.fal` / legacy `openscreen.tts.fal`).
pub fn resolve_fal_api_key(vault: &dyn SecretStore) -> Option<SecretString> {
    resolve_tts_api_key(vault, "fal")
        .ok()
        .and_then(|(secret, _)| secret)
        .filter(|s| !s.is_empty())
}

/// Return `true` when a non-empty `fal.ai` API key is available in vault or environment.
pub fn has_fal_api_key(vault: &dyn SecretStore) -> bool {
    resolve_fal_api_key(vault).is_some()
}

/// One-shot subtitle translation routed through `openscreen_app::transcript_ops::translate_segments_via_fal`
/// using the `fal.ai` key stored in the vault.
pub fn translate_captions_via_fal(
    vault: &dyn SecretStore,
    model: Option<&str>,
    target_lang_label: &str,
    segments: &[(String, String)],
) -> Result<BTreeMap<String, String>> {
    let key = resolve_fal_api_key(vault).ok_or_else(|| {
        anyhow::anyhow!(
            "Missing fal.ai API key for subtitle translation. Save your fal.ai key in AI Settings -> Voice & Lip-Sync."
        )
    })?;
    translate_segments_via_fal(key, model, target_lang_label, segments)
}

/// Same as [`translate_captions_via_fal`] with an explicit base URL (for loopback tests).
pub fn translate_captions_via_fal_with_base_url(
    base_url: &str,
    vault: &dyn SecretStore,
    model: Option<&str>,
    target_lang_label: &str,
    segments: &[(String, String)],
) -> Result<BTreeMap<String, String>> {
    let key = resolve_fal_api_key(vault).ok_or_else(|| {
        anyhow::anyhow!(
            "Missing fal.ai API key for subtitle translation. Save your fal.ai key in AI Settings -> Voice & Lip-Sync."
        )
    })?;
    translate_segments_via_fal_with_base_url(base_url, key, model, target_lang_label, segments)
}

/// Default `fal.ai` OpenRouter model used for caption translation.
pub fn default_fal_translate_model() -> &'static str {
    DEFAULT_FAL_TRANSLATE_MODEL
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{Shutdown, TcpListener};

    use openscreen_app::settings_store::tts_secret_account;
    use openscreen_core::secrets::InMemorySecretStore;

    #[test]
    fn fal_caption_translation_uses_vault_key_and_rejects_missing_key() {
        let vault = InMemorySecretStore::new();
        let segs = vec![("s1".to_string(), "Hello world".to_string())];

        if std::env::var("FAL_KEY").is_err() && std::env::var("FAL_API_KEY").is_err() {
            assert!(!has_fal_api_key(&vault));
            let err = translate_captions_via_fal(&vault, None, "French (fr)", &segs).unwrap_err();
            assert!(err.to_string().contains("fal.ai"));
        }

        vault
            .set_secret(
                &tts_secret_account("fal"),
                &SecretString::new("fal-test-key-linux-123"),
            )
            .unwrap();
        assert!(has_fal_api_key(&vault));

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
            let body_str = String::from_utf8_lossy(&body);
            assert!(headers.contains("Authorization: Key "));
            assert!(!body_str.contains("\"tools\""));

            let json_body = serde_json::json!({
                "choices": [{
                    "message": {
                        "content": "{\"s1\":\"Bonjour le monde\"}"
                    }
                }]
            })
            .to_string();
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                json_body.len(),
                json_body
            );
            sock.write_all(resp.as_bytes()).unwrap();
            sock.flush().unwrap();
            let _ = sock.shutdown(Shutdown::Write);
        });

        let base = format!("http://127.0.0.1:{port}");
        let translated = translate_captions_via_fal_with_base_url(
            &base,
            &vault,
            Some(default_fal_translate_model()),
            "French (fr)",
            &segs,
        )
        .unwrap();
        assert_eq!(translated.get("s1").map(String::as_str), Some("Bonjour le monde"));
        server.join().unwrap();
    }
}
