//! In-process loopback HTTP/JSON-RPC controller wrapping `openscreen-mcp`.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use openscreen_core::secrets::{
    McpSettings, SecretStore, SecretString, DEFAULT_MCP_PORT, MCP_TOKEN_FILE,
};
use openscreen_core::store::ProjectStore;
use openscreen_mcp::http::McpHttpServer;
use openscreen_mcp::McpServer;

const VAULT_MCP_TOKEN_ACCOUNT: &str = "openscreen.mcp.token";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpRuntimeStatus {
    pub running: bool,
    pub enabled: bool,
    pub allow_edits: bool,
    pub port: u16,
    pub url: String,
    pub token: String,
    pub error: Option<String>,
}

impl Default for McpRuntimeStatus {
    fn default() -> Self {
        Self {
            running: false,
            enabled: false,
            allow_edits: false,
            port: DEFAULT_MCP_PORT,
            url: format!("http://127.0.0.1:{DEFAULT_MCP_PORT}/mcp"),
            token: String::new(),
            error: None,
        }
    }
}

pub fn claude_code_command(url: &str, token: &str) -> String {
    format!(
        "claude mcp add --transport http openscreen {url} --header \"Authorization: Bearer {token}\""
    )
}

pub fn codex_command(url: &str) -> String {
    format!("codex mcp add openscreen --url {url} --bearer-token-env-var OPENSCREEN_MCP_TOKEN")
}

pub fn generate_secure_token() -> String {
    let mut bytes = [0u8; 24];
    fill_entropy(&mut bytes);
    let mut out = String::with_capacity(48);
    for b in bytes {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

fn fill_entropy(buf: &mut [u8]) {
    #[cfg(windows)]
    {
        #[link(name = "bcrypt")]
        extern "system" {
            fn BCryptGenRandom(
                h_algorithm: *mut std::ffi::c_void,
                pb_buffer: *mut u8,
                cb_buffer: u32,
                dw_flags: u32,
            ) -> i32;
        }
        const BCRYPT_USE_SYSTEM_PREFERRED_RNG: u32 = 0x0000_0002;
        let status = unsafe {
            BCryptGenRandom(
                std::ptr::null_mut(),
                buf.as_mut_ptr(),
                buf.len() as u32,
                BCRYPT_USE_SYSTEM_PREFERRED_RNG,
            )
        };
        if status == 0 {
            return;
        }
    }
    #[cfg(unix)]
    {
        use std::io::Read;
        if let Ok(mut f) = fs::File::open("/dev/urandom") {
            if f.read_exact(buf).is_ok() {
                return;
            }
        }
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0) as u64;
    let pid = std::process::id() as u64;
    let mut state = nanos ^ pid.rotate_left(17) ^ 0x9E37_79B9_7F4A_7C15;
    for b in buf.iter_mut() {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        *b = (state & 0xff) as u8;
    }
}

pub fn load_or_create_mcp_token(vault: &dyn SecretStore, config_dir: &Path) -> String {
    if let Ok(Some(sec)) = vault.get_secret(VAULT_MCP_TOKEN_ACCOUNT) {
        let s = sec.expose().trim().to_owned();
        if !s.is_empty() {
            return s;
        }
    }
    let token_path = config_dir.join(MCP_TOKEN_FILE);
    if let Ok(raw) = fs::read_to_string(&token_path) {
        let s = raw.trim().to_owned();
        if !s.is_empty() {
            if let Err(err) =
                vault.set_secret(VAULT_MCP_TOKEN_ACCOUNT, &SecretString::new(s.clone()))
            {
                eprintln!("[mcp_runtime] vault set_secret failed: {err:#}");
            }
            return s;
        }
    }
    let fresh = generate_secure_token();
    store_mcp_token(vault, config_dir, &fresh);
    fresh
}

pub fn regenerate_mcp_token(vault: &dyn SecretStore, config_dir: &Path) -> String {
    let fresh = generate_secure_token();
    store_mcp_token(vault, config_dir, &fresh);
    fresh
}

fn store_mcp_token(vault: &dyn SecretStore, config_dir: &Path, token: &str) {
    if let Err(err) = vault.set_secret(
        VAULT_MCP_TOKEN_ACCOUNT,
        &SecretString::new(token.to_owned()),
    ) {
        eprintln!("[mcp_runtime] vault set_secret failed: {err:#}");
    }
    if let Err(err) = fs::create_dir_all(config_dir) {
        eprintln!("[mcp_runtime] create config dir failed: {err}");
    } else if let Err(err) = fs::write(config_dir.join(MCP_TOKEN_FILE), token.as_bytes()) {
        eprintln!("[mcp_runtime] write mcp token file failed: {err}");
    }
}

pub struct McpRuntimeController {
    projects_dir: PathBuf,
    shutdown: Option<Arc<AtomicBool>>,
    thread: Option<JoinHandle<()>>,
    status: McpRuntimeStatus,
}

impl McpRuntimeController {
    pub fn new(projects_dir: PathBuf) -> Self {
        Self {
            projects_dir,
            shutdown: None,
            thread: None,
            status: McpRuntimeStatus::default(),
        }
    }

    pub fn set_projects_dir(&mut self, projects_dir: PathBuf) {
        self.projects_dir = projects_dir;
    }

    pub fn status(&self) -> &McpRuntimeStatus {
        &self.status
    }

    pub fn stop(&mut self) {
        if let Some(flag) = self.shutdown.take() {
            flag.store(true, Ordering::Relaxed);
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
        self.status.running = false;
    }

    pub fn apply_settings(&mut self, settings: &McpSettings, token: &str) -> McpRuntimeStatus {
        self.stop();
        let active_token = if token.trim().is_empty() {
            generate_secure_token()
        } else {
            token.trim().to_owned()
        };
        let requested_port = if settings.port == 0 {
            0
        } else {
            settings.port.max(1024)
        };
        self.status.enabled = settings.enabled;
        self.status.allow_edits = settings.allow_edits;
        self.status.port = requested_port;
        self.status.url = format!("http://127.0.0.1:{requested_port}/mcp");
        self.status.token = active_token.clone();
        self.status.error = None;

        if !settings.enabled {
            return self.status.clone();
        }

        let store = ProjectStore::new(&self.projects_dir);
        let server = Arc::new(McpServer::new(store, settings.allow_edits));
        match McpHttpServer::bind(requested_port, active_token, server) {
            Ok(http) => {
                let bound_port = http.port();
                let flag = http.shutdown_handle();
                self.status.port = bound_port;
                self.status.url = format!("http://127.0.0.1:{bound_port}/mcp");
                self.status.running = true;
                self.status.error = None;
                self.shutdown = Some(flag);
                match std::thread::Builder::new()
                    .name("openscreen-mcp-http".to_owned())
                    .spawn(move || {
                        if let Err(err) = http.run() {
                            eprintln!("[mcp-runtime] HTTP loop stopped: {err:#}");
                        }
                    }) {
                    Ok(h) => {
                        self.thread = Some(h);
                    }
                    Err(err) => {
                        self.status.running = false;
                        self.status.error = Some(format!("Failed to spawn MCP thread: {err}"));
                    }
                }
            }
            Err(err) => {
                self.status.running = false;
                self.status.error = Some(format!("{err}"));
            }
        }
        self.status.clone()
    }
}

impl Drop for McpRuntimeController {
    fn drop(&mut self) {
        self.stop();
    }
}

pub fn mask_token(token: &str) -> &'static str {
    if token.is_empty() {
        "Not generated"
    } else {
        "••••••••"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openscreen_core::secrets::InMemorySecretStore;
    use openscreen_core::store::next_unique_id;
    use std::io::{Read, Write};
    use std::net::TcpStream;

    #[test]
    fn mcp_runtime_binds_serves_bearer_protected_jsonrpc_and_stops() {
        let dir = std::env::temp_dir().join(format!("os_mcp_rt_{}", next_unique_id("t")));
        fs::create_dir_all(&dir).unwrap();
        let vault = InMemorySecretStore::new();
        let token = load_or_create_mcp_token(&vault, &dir);
        assert_eq!(token.len(), 48);

        let mut ctrl = McpRuntimeController::new(dir.join("projects"));
        let status = ctrl.apply_settings(
            &McpSettings {
                enabled: true,
                port: 0,
                allow_edits: true,
            },
            &token,
        );
        assert!(status.running, "MCP server must run: {:?}", status.error);
        assert_ne!(status.port, 0);

        // Unauthorized call -> 401
        let body = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#;
        let mut s1 = TcpStream::connect(("127.0.0.1", status.port)).unwrap();
        let req1 = format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Length: {}\r\n\r\n{}",
            status.port,
            body.len(),
            body
        );
        s1.write_all(req1.as_bytes()).unwrap();
        let mut resp1 = String::new();
        let _ = s1.read_to_string(&mut resp1);
        assert!(resp1.contains("401 Unauthorized"), "got {resp1}");

        // Authorized call -> 200 OK with protocolVersion
        let mut s2 = TcpStream::connect(("127.0.0.1", status.port)).unwrap();
        let req2 = format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nContent-Length: {}\r\n\r\n{}",
            status.port,
            token,
            body.len(),
            body
        );
        s2.write_all(req2.as_bytes()).unwrap();
        let mut resp2 = String::new();
        let _ = s2.read_to_string(&mut resp2);
        assert!(resp2.contains("200 OK"), "got {resp2}");
        assert!(resp2.contains("openscreen-mcp"), "got {resp2}");

        ctrl.stop();
        assert!(!ctrl.status().running);
        let _ = fs::remove_dir_all(&dir);
    }
}
