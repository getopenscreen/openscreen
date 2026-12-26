//! Local-only authenticated app channel (`mcp-app.json` + Named Pipe on Windows / Unix
//! Domain Socket on macOS & Linux) allowing standalone `openscreen-mcp` / `openscreen-cli mcp`
//! stdio processes to forward JSON-RPC 2.0 requests directly into the running native GUI app.
//!
//! Mirrors `electron/mcp/app-channel.ts`:
//! - Discovery file `<configDir>/mcp-app.json` with `{ pid, endpoint, token, projectsDir? }`
//!   written atomically (`0600` on Unix) on startup and deleted on clean shutdown.
//! - Windows endpoint: `\\.\pipe\openscreen-mcp-<random_hex>` (overlapped Win32 named pipe,
//!   zero `windows` crate dependency).
//! - Unix endpoint: `<configDir>/mcp.sock` (falling back to `/tmp/openscreen-mcp-<uid>.sock`
//!   when the path exceeds 100 bytes), `chmod 0600`.
//! - Wire protocol: client sends `<token>\n` first line (3 s timeout, constant-time compare,
//!   silent disconnect on mismatch), followed by standard newline-delimited JSON-RPC 2.0
//!   requests/responses served directly by the running app's `McpServer` (`edits_enabled = true`).

use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use openscreen_mcp::http::constant_time_eq;
use openscreen_mcp::McpServer;

use crate::mcp_runtime::generate_secure_token;

const DISCOVERY_FILE: &str = "mcp-app.json";
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(3);
const CALL_TIMEOUT: Duration = Duration::from_secs(90);
const MAX_TOKEN_LINE_BYTES: usize = 256;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AppChannelDiscovery {
    pub pid: u32,
    pub endpoint: String,
    pub token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projects_dir: Option<String>,
}

pub fn discovery_file_path(config_dir: &Path) -> PathBuf {
    config_dir.join(DISCOVERY_FILE)
}

/// Check whether a process with `pid` is currently alive on this host.
pub fn is_process_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    platform::is_process_alive(pid)
}

/// Read `<config_dir>/mcp-app.json` and return it only if its PID is still alive.
pub fn read_discovery(config_dir: &Path) -> Option<AppChannelDiscovery> {
    let raw = fs::read_to_string(discovery_file_path(config_dir)).ok()?;
    let found: AppChannelDiscovery = serde_json::from_str(&raw).ok()?;
    if found.endpoint.trim().is_empty() || found.token.trim().is_empty() {
        return None;
    }
    if !is_process_alive(found.pid) {
        return None;
    }
    Some(found)
}

fn paths_match(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => false,
    }
}

fn write_discovery_atomic(path: &Path, discovery: &AppChannelDiscovery) -> Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)
        .with_context(|| format!("failed to create config dir {}", parent.display()))?;
    let payload = serde_json::to_vec(discovery)?;
    let tmp = parent.join(format!(
        ".{DISCOVERY_FILE}.tmp-{}-{}",
        std::process::id(),
        openscreen_core::store::next_unique_id("ac")
    ));

    let write_res = (|| -> Result<()> {
        let mut opts = fs::OpenOptions::new();
        opts.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts
            .open(&tmp)
            .with_context(|| format!("failed to create {}", tmp.display()))?;
        file.write_all(&payload)?;
        file.sync_all()?;
        drop(file);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
        }
        #[cfg(windows)]
        {
            // On Windows `fs::rename` does not overwrite an existing file reliably across all FS.
            let _ = fs::remove_file(path);
        }
        fs::rename(&tmp, path)
            .with_context(|| format!("failed to replace {}", path.display()))?;
        Ok(())
    })();

    if write_res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    write_res
}

fn read_token_line<R: Read>(reader: &mut R) -> io::Result<Option<String>> {
    let mut buf = Vec::with_capacity(64);
    let mut byte = [0u8; 1];
    loop {
        match reader.read(&mut byte) {
            Ok(0) => return Ok(None),
            Ok(_) => {
                if byte[0] == b'\n' {
                    if buf.last() == Some(&b'\r') {
                        buf.pop();
                    }
                    return Ok(Some(String::from_utf8_lossy(&buf).into_owned()));
                }
                buf.push(byte[0]);
                if buf.len() > MAX_TOKEN_LINE_BYTES {
                    return Ok(None);
                }
            }
            Err(err) => return Err(err),
        }
    }
}

fn serve_authenticated_stream(
    mut stream: platform::AppStream,
    expected_token: &str,
    server: &McpServer,
) {
    let _ = stream.set_read_timeout(Some(HANDSHAKE_TIMEOUT));
    let Ok(Some(presented)) = read_token_line(&mut stream) else {
        return;
    };
    if !constant_time_eq(presented.as_bytes(), expected_token.as_bytes()) {
        return;
    }
    let _ = stream.set_read_timeout(None);

    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if let Some(resp) = server.handle_json_str(trimmed) {
                    let inner = reader.get_mut();
                    if inner.write_all(resp.as_bytes()).is_err()
                        || inner.write_all(b"\n").is_err()
                        || inner.flush().is_err()
                    {
                        break;
                    }
                }
            }
        }
    }
}

/// Running app-side local MCP channel server (Named Pipe on Windows, Unix Socket on Unix).
pub struct AppChannelServer {
    endpoint: String,
    token: String,
    discovery_path: PathBuf,
    shutdown: Arc<AtomicBool>,
    signal: Arc<platform::ShutdownSignal>,
    thread: Option<JoinHandle<()>>,
    closed: bool,
}

impl AppChannelServer {
    /// Bind the local transport, write `<config_dir>/mcp-app.json`, and spawn the accept loop.
    pub fn start(
        config_dir: PathBuf,
        projects_dir: Option<PathBuf>,
        server: Arc<McpServer>,
    ) -> Result<Self> {
        fs::create_dir_all(&config_dir)
            .with_context(|| format!("failed to create {}", config_dir.display()))?;
        let token = generate_secure_token();
        let endpoint = platform::new_endpoint(&config_dir);
        let shutdown = Arc::new(AtomicBool::new(false));
        let signal = Arc::new(platform::ShutdownSignal::new()?);

        let listener = platform::AppListener::bind(&endpoint, Arc::clone(&signal))?;

        let discovery_path = discovery_file_path(&config_dir);
        let discovery = AppChannelDiscovery {
            pid: std::process::id(),
            endpoint: endpoint.clone(),
            token: token.clone(),
            projects_dir: projects_dir.map(|p| p.to_string_lossy().into_owned()),
        };
        if let Err(err) = write_discovery_atomic(&discovery_path, &discovery) {
            drop(listener);
            platform::cleanup_endpoint(&endpoint);
            return Err(err);
        }

        let thread_shutdown = Arc::clone(&shutdown);
        let thread_token = token.clone();
        let thread = std::thread::Builder::new()
            .name("openscreen-mcp-app-channel".to_owned())
            .spawn(move || {
                while !thread_shutdown.load(Ordering::Acquire) {
                    match listener.accept(&thread_shutdown) {
                        Ok(Some(stream)) => {
                            let tok = thread_token.clone();
                            let srv = Arc::clone(&server);
                            let _ = std::thread::Builder::new()
                                .name("openscreen-mcp-channel-conn".to_owned())
                                .spawn(move || serve_authenticated_stream(stream, &tok, &srv));
                        }
                        Ok(None) => break,
                        Err(err) => {
                            if !thread_shutdown.load(Ordering::Acquire) {
                                eprintln!("[app-channel] accept error: {err:#}");
                                std::thread::sleep(Duration::from_millis(50));
                            }
                        }
                    }
                }
            })
            .context("failed to spawn app-channel accept thread")?;

        Ok(Self {
            endpoint,
            token,
            discovery_path,
            shutdown,
            signal,
            thread: Some(thread),
            closed: false,
        })
    }

    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    pub fn discovery_path(&self) -> &Path {
        &self.discovery_path
    }

    /// Stop accepting new clients, wake idle readers, and remove `mcp-app.json` + socket file.
    pub fn close(&mut self) {
        if self.closed {
            return;
        }
        self.closed = true;
        self.shutdown.store(true, Ordering::Release);
        self.signal.trigger();

        // Remove mcp-app.json only if it still points to this instance.
        if let Ok(raw) = fs::read_to_string(&self.discovery_path) {
            if let Ok(found) = serde_json::from_str::<AppChannelDiscovery>(&raw) {
                if found.endpoint == self.endpoint && found.token == self.token {
                    let _ = fs::remove_file(&self.discovery_path);
                }
            } else {
                let _ = fs::remove_file(&self.discovery_path);
            }
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
        platform::cleanup_endpoint(&self.endpoint);
    }
}

impl Drop for AppChannelServer {
    fn drop(&mut self) {
        self.close();
    }
}

/// Client connected to a running OpenScreen app over the local app channel.
pub struct AppChannelClient {
    reader: BufReader<platform::AppStream>,
}

impl AppChannelClient {
    /// Discover `<config_dir>/mcp-app.json`, verify the PID is alive, connect, authenticate
    /// with `<token>\n`, and verify liveness with a `ping` request. Returns `None` if no live
    /// app is listening.
    pub fn connect_if_running(config_dir: &Path) -> Option<Self> {
        Self::connect_if_running_for_projects(config_dir, None)
    }

    /// Like [`connect_if_running`], but when `explicit_projects_dir` is `Some`, only connects
    /// if the running app serves the same projects directory (so isolated `--projects-dir`
    /// invocations never collide with a live desktop app).
    pub fn connect_if_running_for_projects(
        config_dir: &Path,
        explicit_projects_dir: Option<&Path>,
    ) -> Option<Self> {
        let discovery = read_discovery(config_dir)?;
        if let Some(requested_dir) = explicit_projects_dir {
            let app_dir = discovery.projects_dir.as_deref().map(Path::new)?;
            if !paths_match(requested_dir, app_dir) {
                return None;
            }
        }
        Self::connect_raw(&discovery.endpoint, &discovery.token).ok()
    }

    /// Connect directly to an endpoint and authenticate with `token`, verifying with `ping`.
    pub fn connect_raw(endpoint: &str, token: &str) -> Result<Self> {
        let mut stream = platform::connect_endpoint(endpoint, HANDSHAKE_TIMEOUT)?;
        stream.set_read_timeout(Some(HANDSHAKE_TIMEOUT))?;
        stream.set_write_timeout(Some(HANDSHAKE_TIMEOUT))?;
        stream.write_all(token.as_bytes())?;
        stream.write_all(b"\n")?;
        stream.flush()?;

        let mut client = Self {
            reader: BufReader::new(stream),
        };
        let ping_req = json!({
            "jsonrpc": "2.0",
            "id": "__openscreen_app_channel_ping",
            "method": "ping",
            "params": {}
        })
        .to_string();
        let resp = client
            .forward_json_line(&ping_req)?
            .context("app channel closed during authentication handshake")?;
        let parsed: Value =
            serde_json::from_str(&resp).context("invalid ping response from app channel")?;
        if parsed.get("error").is_some() {
            bail!("app channel handshake rejected: {resp}");
        }
        client.reader.get_mut().set_read_timeout(Some(CALL_TIMEOUT))?;
        client
            .reader
            .get_mut()
            .set_write_timeout(Some(HANDSHAKE_TIMEOUT))?;
        Ok(client)
    }

    /// Forward one raw JSON-RPC 2.0 line to the running app. Returns `Ok(None)` for JSON-RPC
    /// notifications (`id` omitted), or `Ok(Some(response_line))` for requests.
    pub fn forward_json_line(&mut self, raw_line: &str) -> Result<Option<String>> {
        let trimmed = raw_line.trim();
        let is_notification = serde_json::from_str::<Value>(trimmed)
            .ok()
            .is_some_and(|v| v.is_object() && v.get("id").is_none());

        {
            let writer = self.reader.get_mut();
            writer.write_all(trimmed.as_bytes())?;
            writer.write_all(b"\n")?;
            writer.flush()?;
        }

        if is_notification {
            return Ok(None);
        }

        let mut resp = String::new();
        let n = self.reader.read_line(&mut resp)?;
        if n == 0 {
            bail!("app channel closed while waiting for response");
        }
        Ok(Some(resp.trim_end_matches(['\r', '\n']).to_owned()))
    }
}

#[cfg(windows)]
mod platform {
    use std::ffi::c_void;
    use std::io::{self, Read, Write};
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use std::ptr;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use anyhow::{bail, Result};

    use crate::mcp_runtime::generate_secure_token;

    #[allow(clippy::upper_case_acronyms)]
    type HANDLE = *mut c_void;
    #[allow(clippy::upper_case_acronyms)]
    type BOOL = i32;
    #[allow(clippy::upper_case_acronyms)]
    type DWORD = u32;

    const INVALID_HANDLE_VALUE: HANDLE = (-1isize) as HANDLE;
    const PIPE_ACCESS_DUPLEX: DWORD = 0x0000_0003;
    const FILE_FLAG_OVERLAPPED: DWORD = 0x4000_0000;
    const FILE_FLAG_FIRST_PIPE_INSTANCE: DWORD = 0x0008_0000;
    const PIPE_TYPE_BYTE: DWORD = 0x0000_0000;
    const PIPE_READMODE_BYTE: DWORD = 0x0000_0000;
    const PIPE_WAIT: DWORD = 0x0000_0000;
    const PIPE_UNLIMITED_INSTANCES: DWORD = 255;
    const GENERIC_READ: DWORD = 0x8000_0000;
    const GENERIC_WRITE: DWORD = 0x4000_0000;
    const OPEN_EXISTING: DWORD = 3;
    const INFINITE: DWORD = 0xFFFF_FFFF;
    const WAIT_OBJECT_0: DWORD = 0;
    const ERROR_IO_PENDING: DWORD = 997;
    const ERROR_PIPE_CONNECTED: DWORD = 535;
    const ERROR_BROKEN_PIPE: DWORD = 109;
    const ERROR_NO_DATA: DWORD = 232;
    const ERROR_PIPE_BUSY: DWORD = 231;
    const ERROR_ACCESS_DENIED: DWORD = 5;
    const PROCESS_QUERY_LIMITED_INFORMATION: DWORD = 0x1000;
    const STILL_ACTIVE: DWORD = 259;

    #[repr(C)]
    #[allow(clippy::upper_case_acronyms)]
    struct OVERLAPPED {
        internal: usize,
        internal_high: usize,
        offset: DWORD,
        offset_high: DWORD,
        h_event: HANDLE,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateNamedPipeW(
            lp_name: *const u16,
            dw_open_mode: DWORD,
            dw_pipe_mode: DWORD,
            n_max_instances: DWORD,
            n_out_buffer_size: DWORD,
            n_in_buffer_size: DWORD,
            n_default_time_out: DWORD,
            lp_security_attributes: *mut c_void,
        ) -> HANDLE;
        fn ConnectNamedPipe(h_named_pipe: HANDLE, lp_overlapped: *mut OVERLAPPED) -> BOOL;
        fn DisconnectNamedPipe(h_named_pipe: HANDLE) -> BOOL;
        fn WaitNamedPipeW(lp_named_pipe_name: *const u16, n_time_out: DWORD) -> BOOL;
        fn CreateFileW(
            lp_file_name: *const u16,
            dw_desired_access: DWORD,
            dw_share_mode: DWORD,
            lp_security_attributes: *mut c_void,
            dw_creation_disposition: DWORD,
            dw_flags_and_attributes: DWORD,
            h_template_file: HANDLE,
        ) -> HANDLE;
        fn ReadFile(
            h_file: HANDLE,
            lp_buffer: *mut c_void,
            n_number_of_bytes_to_read: DWORD,
            lp_number_of_bytes_read: *mut DWORD,
            lp_overlapped: *mut OVERLAPPED,
        ) -> BOOL;
        fn WriteFile(
            h_file: HANDLE,
            lp_buffer: *const c_void,
            n_number_of_bytes_to_write: DWORD,
            lp_number_of_bytes_written: *mut DWORD,
            lp_overlapped: *mut OVERLAPPED,
        ) -> BOOL;
        fn FlushFileBuffers(h_file: HANDLE) -> BOOL;
        fn GetOverlappedResult(
            h_file: HANDLE,
            lp_overlapped: *mut OVERLAPPED,
            lp_number_of_bytes_transferred: *mut DWORD,
            b_wait: BOOL,
        ) -> BOOL;
        fn CancelIoEx(h_file: HANDLE, lp_overlapped: *mut OVERLAPPED) -> BOOL;
        fn CreateEventW(
            lp_event_attributes: *mut c_void,
            b_manual_reset: BOOL,
            b_initial_state: BOOL,
            lp_name: *const u16,
        ) -> HANDLE;
        fn SetEvent(h_event: HANDLE) -> BOOL;
        fn WaitForSingleObject(h_handle: HANDLE, dw_milliseconds: DWORD) -> DWORD;
        fn WaitForMultipleObjects(
            n_count: DWORD,
            lp_handles: *const HANDLE,
            b_wait_all: BOOL,
            dw_milliseconds: DWORD,
        ) -> DWORD;
        fn CloseHandle(h_object: HANDLE) -> BOOL;
        fn GetLastError() -> DWORD;
        fn OpenProcess(
            dw_desired_access: DWORD,
            b_inherit_handle: BOOL,
            dw_process_id: DWORD,
        ) -> HANDLE;
        fn GetExitCodeProcess(h_process: HANDLE, lp_exit_code: *mut DWORD) -> BOOL;
    }

    fn to_wide_null(s: &str) -> Vec<u16> {
        std::ffi::OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    pub fn is_process_alive(pid: u32) -> bool {
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if handle.is_null() {
            return unsafe { GetLastError() } == ERROR_ACCESS_DENIED;
        }
        let mut exit_code: DWORD = 0;
        let ok = unsafe { GetExitCodeProcess(handle, &mut exit_code) };
        unsafe {
            CloseHandle(handle);
        }
        ok != 0 && exit_code == STILL_ACTIVE
    }

    pub fn new_endpoint(_config_dir: &Path) -> String {
        format!(r"\\.\pipe\openscreen-mcp-{}", generate_secure_token())
    }

    pub fn cleanup_endpoint(_endpoint: &str) {}

    pub struct ShutdownSignal {
        event: HANDLE,
    }

    unsafe impl Send for ShutdownSignal {}
    unsafe impl Sync for ShutdownSignal {}

    impl ShutdownSignal {
        pub fn new() -> Result<Self> {
            let event = unsafe { CreateEventW(ptr::null_mut(), 1, 0, ptr::null()) };
            if event.is_null() {
                bail!("CreateEventW failed: {}", io::Error::last_os_error());
            }
            Ok(Self { event })
        }

        pub fn trigger(&self) {
            unsafe {
                let _ = SetEvent(self.event);
            }
        }
    }

    impl Drop for ShutdownSignal {
        fn drop(&mut self) {
            if !self.event.is_null() {
                unsafe {
                    let _ = CloseHandle(self.event);
                }
            }
        }
    }

    pub struct AppListener {
        wide_name: Vec<u16>,
        first_pipe: std::sync::Mutex<Option<HANDLE>>,
        signal: Arc<ShutdownSignal>,
    }

    unsafe impl Send for AppListener {}
    unsafe impl Sync for AppListener {}

    impl AppListener {
        fn create_pipe_instance(wide_name: &[u16], first: bool) -> Result<HANDLE> {
            let mut open_mode = PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED;
            if first {
                open_mode |= FILE_FLAG_FIRST_PIPE_INSTANCE;
            }
            let handle = unsafe {
                CreateNamedPipeW(
                    wide_name.as_ptr(),
                    open_mode,
                    PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                    PIPE_UNLIMITED_INSTANCES,
                    65536,
                    65536,
                    0,
                    ptr::null_mut(),
                )
            };
            if handle == INVALID_HANDLE_VALUE || handle.is_null() {
                bail!("CreateNamedPipeW failed: {}", io::Error::last_os_error());
            }
            Ok(handle)
        }

        pub fn bind(endpoint: &str, signal: Arc<ShutdownSignal>) -> Result<Self> {
            let wide_name = to_wide_null(endpoint);
            let first_handle = Self::create_pipe_instance(&wide_name, true)?;
            Ok(Self {
                wide_name,
                first_pipe: std::sync::Mutex::new(Some(first_handle)),
                signal,
            })
        }

        pub fn accept(&self, shutdown: &AtomicBool) -> Result<Option<AppStream>> {
            if shutdown.load(Ordering::Acquire) {
                return Ok(None);
            }
            let pipe = match self.first_pipe.lock().ok().and_then(|mut g| g.take()) {
                Some(h) => h,
                None => Self::create_pipe_instance(&self.wide_name, false)?,
            };

            let connect_event = unsafe { CreateEventW(ptr::null_mut(), 1, 0, ptr::null()) };
            if connect_event.is_null() {
                unsafe {
                    CloseHandle(pipe);
                }
                bail!("CreateEventW failed: {}", io::Error::last_os_error());
            }

            let mut ov = OVERLAPPED {
                internal: 0,
                internal_high: 0,
                offset: 0,
                offset_high: 0,
                h_event: connect_event,
            };
            let ok = unsafe { ConnectNamedPipe(pipe, &mut ov) };
            let connected = if ok != 0 {
                true
            } else {
                let err = unsafe { GetLastError() };
                if err == ERROR_PIPE_CONNECTED {
                    true
                } else if err == ERROR_IO_PENDING {
                    let handles = [connect_event, self.signal.event];
                    let waited =
                        unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, INFINITE) };
                    if waited == WAIT_OBJECT_0 {
                        let mut transferred: DWORD = 0;
                        let res = unsafe { GetOverlappedResult(pipe, &mut ov, &mut transferred, 1) };
                        res != 0
                    } else {
                        let mut transferred: DWORD = 0;
                        unsafe {
                            let _ = CancelIoEx(pipe, &mut ov);
                            let _ = GetOverlappedResult(pipe, &mut ov, &mut transferred, 1);
                        }
                        false
                    }
                } else {
                    unsafe {
                        CloseHandle(connect_event);
                        CloseHandle(pipe);
                    }
                    bail!("ConnectNamedPipe failed with Win32 error {err}");
                }
            };

            unsafe {
                CloseHandle(connect_event);
            }

            if !connected || shutdown.load(Ordering::Acquire) {
                unsafe {
                    CloseHandle(pipe);
                }
                return Ok(None);
            }

            Ok(Some(AppStream {
                handle: pipe,
                is_server: true,
                read_timeout: None,
                write_timeout: None,
                shutdown_signal: Some(Arc::clone(&self.signal)),
            }))
        }
    }

    impl Drop for AppListener {
        fn drop(&mut self) {
            if let Ok(mut guard) = self.first_pipe.lock() {
                if let Some(h) = guard.take() {
                    unsafe {
                        let _ = CloseHandle(h);
                    }
                }
            }
        }
    }

    pub fn connect_endpoint(endpoint: &str, timeout: Duration) -> Result<AppStream> {
        let wide_name = to_wide_null(endpoint);
        let deadline = Instant::now() + timeout;
        loop {
            let handle = unsafe {
                CreateFileW(
                    wide_name.as_ptr(),
                    GENERIC_READ | GENERIC_WRITE,
                    0,
                    ptr::null_mut(),
                    OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED,
                    ptr::null_mut(),
                )
            };
            if handle != INVALID_HANDLE_VALUE && !handle.is_null() {
                return Ok(AppStream {
                    handle,
                    is_server: false,
                    read_timeout: Some(timeout),
                    write_timeout: Some(timeout),
                    shutdown_signal: None,
                });
            }
            let err = unsafe { GetLastError() };
            if err == ERROR_PIPE_BUSY {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    bail!("timed out waiting for busy named pipe {endpoint}");
                }
                let wait_ms = remaining.as_millis().clamp(1, 500) as DWORD;
                let _ = unsafe { WaitNamedPipeW(wide_name.as_ptr(), wait_ms) };
                continue;
            }
            bail!(
                "failed to open named pipe {endpoint}: {}",
                io::Error::from_raw_os_error(err as i32)
            );
        }
    }

    pub struct AppStream {
        handle: HANDLE,
        is_server: bool,
        read_timeout: Option<Duration>,
        write_timeout: Option<Duration>,
        shutdown_signal: Option<Arc<ShutdownSignal>>,
    }

    unsafe impl Send for AppStream {}

    impl AppStream {
        pub fn set_read_timeout(&mut self, timeout: Option<Duration>) -> io::Result<()> {
            self.read_timeout = timeout;
            Ok(())
        }

        pub fn set_write_timeout(&mut self, timeout: Option<Duration>) -> io::Result<()> {
            self.write_timeout = timeout;
            Ok(())
        }

        fn wait_io(&self, io_event: HANDLE, timeout: Option<Duration>) -> Result<(), io::ErrorKind> {
            let wait_ms = timeout
                .map(|d| d.as_millis().min((INFINITE - 1) as u128) as DWORD)
                .unwrap_or(INFINITE);
            if let Some(sig) = self.shutdown_signal.as_ref() {
                let handles = [io_event, sig.event];
                let w = unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, wait_ms) };
                if w == WAIT_OBJECT_0 {
                    Ok(())
                } else if w == WAIT_OBJECT_0 + 1 {
                    Err(io::ErrorKind::BrokenPipe)
                } else {
                    Err(io::ErrorKind::TimedOut)
                }
            } else {
                let w = unsafe { WaitForSingleObject(io_event, wait_ms) };
                if w == WAIT_OBJECT_0 {
                    Ok(())
                } else {
                    Err(io::ErrorKind::TimedOut)
                }
            }
        }
    }

    impl Read for AppStream {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if buf.is_empty() {
                return Ok(0);
            }
            let ev = unsafe { CreateEventW(ptr::null_mut(), 1, 0, ptr::null()) };
            if ev.is_null() {
                return Err(io::Error::last_os_error());
            }
            let mut ov = OVERLAPPED {
                internal: 0,
                internal_high: 0,
                offset: 0,
                offset_high: 0,
                h_event: ev,
            };
            let mut transferred: DWORD = 0;
            let len = buf.len().min(DWORD::MAX as usize) as DWORD;
            let ok = unsafe {
                ReadFile(
                    self.handle,
                    buf.as_mut_ptr() as *mut c_void,
                    len,
                    &mut transferred,
                    &mut ov,
                )
            };
            let result = if ok != 0 {
                let got = unsafe { GetOverlappedResult(self.handle, &mut ov, &mut transferred, 1) };
                if got != 0 {
                    Ok(transferred as usize)
                } else {
                    let err = unsafe { GetLastError() };
                    if err == ERROR_BROKEN_PIPE || err == ERROR_NO_DATA {
                        Ok(0)
                    } else {
                        Err(io::Error::from_raw_os_error(err as i32))
                    }
                }
            } else {
                let err = unsafe { GetLastError() };
                if err == ERROR_BROKEN_PIPE || err == ERROR_NO_DATA {
                    Ok(0)
                } else if err == ERROR_IO_PENDING {
                    match self.wait_io(ev, self.read_timeout) {
                        Ok(()) => {
                            let got = unsafe {
                                GetOverlappedResult(self.handle, &mut ov, &mut transferred, 1)
                            };
                            if got != 0 {
                                Ok(transferred as usize)
                            } else {
                                let last = unsafe { GetLastError() };
                                if last == ERROR_BROKEN_PIPE || last == ERROR_NO_DATA {
                                    Ok(0)
                                } else {
                                    Err(io::Error::from_raw_os_error(last as i32))
                                }
                            }
                        }
                        Err(kind) => {
                            unsafe {
                                let _ = CancelIoEx(self.handle, &mut ov);
                                let _ = GetOverlappedResult(
                                    self.handle,
                                    &mut ov,
                                    &mut transferred,
                                    1,
                                );
                            }
                            if kind == io::ErrorKind::BrokenPipe {
                                Ok(0)
                            } else {
                                Err(io::Error::new(kind, "named pipe read timed out"))
                            }
                        }
                    }
                } else {
                    Err(io::Error::from_raw_os_error(err as i32))
                }
            };
            unsafe {
                CloseHandle(ev);
            }
            result
        }
    }

    impl Write for AppStream {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            if buf.is_empty() {
                return Ok(0);
            }
            let ev = unsafe { CreateEventW(ptr::null_mut(), 1, 0, ptr::null()) };
            if ev.is_null() {
                return Err(io::Error::last_os_error());
            }
            let mut ov = OVERLAPPED {
                internal: 0,
                internal_high: 0,
                offset: 0,
                offset_high: 0,
                h_event: ev,
            };
            let mut transferred: DWORD = 0;
            let len = buf.len().min(DWORD::MAX as usize) as DWORD;
            let ok = unsafe {
                WriteFile(
                    self.handle,
                    buf.as_ptr() as *const c_void,
                    len,
                    &mut transferred,
                    &mut ov,
                )
            };
            let result = if ok != 0 {
                let got = unsafe { GetOverlappedResult(self.handle, &mut ov, &mut transferred, 1) };
                if got != 0 {
                    Ok(transferred as usize)
                } else {
                    Err(io::Error::last_os_error())
                }
            } else {
                let err = unsafe { GetLastError() };
                if err == ERROR_IO_PENDING {
                    match self.wait_io(ev, self.write_timeout) {
                        Ok(()) => {
                            let got = unsafe {
                                GetOverlappedResult(self.handle, &mut ov, &mut transferred, 1)
                            };
                            if got != 0 {
                                Ok(transferred as usize)
                            } else {
                                Err(io::Error::last_os_error())
                            }
                        }
                        Err(kind) => {
                            unsafe {
                                let _ = CancelIoEx(self.handle, &mut ov);
                                let _ = GetOverlappedResult(
                                    self.handle,
                                    &mut ov,
                                    &mut transferred,
                                    1,
                                );
                            }
                            Err(io::Error::new(kind, "named pipe write timed out"))
                        }
                    }
                } else {
                    Err(io::Error::from_raw_os_error(err as i32))
                }
            };
            unsafe {
                CloseHandle(ev);
            }
            result
        }

        fn flush(&mut self) -> io::Result<()> {
            let _ = unsafe { FlushFileBuffers(self.handle) };
            Ok(())
        }
    }

    impl Drop for AppStream {
        fn drop(&mut self) {
            if !self.handle.is_null() && self.handle != INVALID_HANDLE_VALUE {
                unsafe {
                    if self.is_server {
                        let _ = DisconnectNamedPipe(self.handle);
                    }
                    let _ = CloseHandle(self.handle);
                }
            }
        }
    }
}

#[cfg(unix)]
mod platform {
    use std::fs;
    use std::io::{self, Read, Write};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    use anyhow::{Context, Result};

    extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
        fn geteuid() -> u32;
    }

    pub fn is_process_alive(pid: u32) -> bool {
        let Ok(pid_i32) = i32::try_from(pid) else {
            return false;
        };
        let rc = unsafe { kill(pid_i32, 0) };
        if rc == 0 {
            return true;
        }
        // EPERM == 1 on both Linux and macOS: process exists under another user.
        io::Error::last_os_error().raw_os_error() == Some(1)
    }

    pub fn new_endpoint(config_dir: &Path) -> String {
        let primary = config_dir.join("mcp.sock");
        if primary.as_os_str().as_bytes().len() <= 100 {
            primary.to_string_lossy().into_owned()
        } else {
            let uid = unsafe { geteuid() };
            let suffix = openscreen_core::store::next_unique_id("s");
            PathBuf::from(format!("/tmp/openscreen-mcp-{uid}-{suffix}.sock"))
                .to_string_lossy()
                .into_owned()
        }
    }

    pub fn cleanup_endpoint(endpoint: &str) {
        let _ = fs::remove_file(endpoint);
    }

    pub struct ShutdownSignal;

    impl ShutdownSignal {
        pub fn new() -> Result<Self> {
            Ok(Self)
        }
        pub fn trigger(&self) {}
    }

    pub struct AppListener {
        listener: UnixListener,
    }

    impl AppListener {
        pub fn bind(endpoint: &str, _signal: Arc<ShutdownSignal>) -> Result<Self> {
            let _ = fs::remove_file(endpoint);
            let listener = UnixListener::bind(endpoint)
                .with_context(|| format!("failed to bind Unix socket {endpoint}"))?;
            let _ = fs::set_permissions(endpoint, fs::Permissions::from_mode(0o600));
            listener.set_nonblocking(true)?;
            Ok(Self { listener })
        }

        pub fn accept(&self, shutdown: &AtomicBool) -> Result<Option<AppStream>> {
            while !shutdown.load(Ordering::Acquire) {
                match self.listener.accept() {
                    Ok((stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        return Ok(Some(AppStream(stream)));
                    }
                    Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(15));
                    }
                    Err(err) => return Err(err.into()),
                }
            }
            Ok(None)
        }
    }

    pub fn connect_endpoint(endpoint: &str, timeout: Duration) -> Result<AppStream> {
        let stream = UnixStream::connect(endpoint)
            .with_context(|| format!("failed to connect to Unix socket {endpoint}"))?;
        let _ = stream.set_read_timeout(Some(timeout));
        let _ = stream.set_write_timeout(Some(timeout));
        Ok(AppStream(stream))
    }

    pub struct AppStream(UnixStream);

    impl AppStream {
        pub fn set_read_timeout(&mut self, timeout: Option<Duration>) -> io::Result<()> {
            self.0.set_read_timeout(timeout)
        }

        pub fn set_write_timeout(&mut self, timeout: Option<Duration>) -> io::Result<()> {
            self.0.set_write_timeout(timeout)
        }
    }

    impl Read for AppStream {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.0.read(buf)
        }
    }

    impl Write for AppStream {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.write(buf)
        }

        fn flush(&mut self) -> io::Result<()> {
            self.0.flush()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    use openscreen_core::document::{create_empty_document, AxcutClip, AxcutDocument, RegionOrigin};
    use openscreen_core::store::{next_unique_id, ProjectStore};
    use openscreen_mcp::{LiveApplyResult, LiveEditorHost, LiveEditorSnapshot};

    struct TestLiveEditor {
        doc: Mutex<(AxcutDocument, u64)>,
    }

    impl LiveEditorHost for TestLiveEditor {
        fn snapshot(&self) -> Option<LiveEditorSnapshot> {
            let g = self.doc.lock().unwrap();
            Some(LiveEditorSnapshot {
                project_id: g.0.project.id.clone(),
                revision: g.1,
                document: g.0.clone(),
            })
        }

        fn apply(
            &self,
            expected_revision: u64,
            next_doc: AxcutDocument,
            _summary: &str,
        ) -> LiveApplyResult {
            let mut g = self.doc.lock().unwrap();
            if g.1 != expected_revision {
                return LiveApplyResult::StaleRevision {
                    current_revision: g.1,
                };
            }
            g.0 = next_doc;
            g.1 += 1;
            LiveApplyResult::Applied { new_revision: g.1 }
        }
    }

    #[test]
    fn app_channel_end_to_end_auth_forwarding_live_edit_and_cleanup() {
        let dir = std::env::temp_dir().join(format!("os_app_chan_{}", next_unique_id("t")));
        let projects_dir = dir.join("projects");
        fs::create_dir_all(&projects_dir).unwrap();

        let mut doc = create_empty_document("proj_live_chan", "Live Channel Demo", "2026-12-26T00:00:00Z");
        doc.timeline.clips.push(AxcutClip {
            id: "c1".into(),
            asset_id: "a1".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(10.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 10.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::System,
            reason: "Main".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });

        let live_host = Arc::new(TestLiveEditor {
            doc: Mutex::new((doc, 1)),
        });
        let mut srv = McpServer::new(ProjectStore::new(&projects_dir), true);
        srv.ctx.live_editor = Some(Arc::clone(&live_host) as Arc<dyn LiveEditorHost>);

        let mut channel =
            AppChannelServer::start(dir.clone(), Some(projects_dir.clone()), Arc::new(srv))
                .expect("AppChannelServer must start");
        assert!(channel.discovery_path().is_file());

        // 1. Wrong token is rejected cleanly.
        assert!(
            AppChannelClient::connect_raw(channel.endpoint(), "wrong-token-value").is_err(),
            "wrong token must be rejected"
        );

        // 2. Valid discovery client connects and forwards initialize, tools/list, and live addZoom omitting projectId.
        let mut client = AppChannelClient::connect_if_running(&dir)
            .expect("AppChannelClient must connect to running server");

        let init_raw = client
            .forward_json_line(
                &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} })
                    .to_string(),
            )
            .unwrap()
            .unwrap();
        let init_val: Value = serde_json::from_str(&init_raw).unwrap();
        assert_eq!(init_val["result"]["serverInfo"]["name"], "openscreen-mcp");

        // Notification returns None cleanly without blocking.
        let notif = client
            .forward_json_line(
                &json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }).to_string(),
            )
            .unwrap();
        assert!(notif.is_none());

        let list_raw = client
            .forward_json_line(
                &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} })
                    .to_string(),
            )
            .unwrap()
            .unwrap();
        let list_val: Value = serde_json::from_str(&list_raw).unwrap();
        assert!(list_val["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["name"] == "addZoom"));

        // Live addZoom OMITTING projectId mutates the in-memory live editor directly!
        let zoom_raw = client
            .forward_json_line(
                &json!({
                    "jsonrpc": "2.0",
                    "id": 3,
                    "method": "tools/call",
                    "params": {
                        "name": "addZoom",
                        "arguments": { "startMs": 1000, "endMs": 3000, "depth": 3 }
                    }
                })
                .to_string(),
            )
            .unwrap()
            .unwrap();
        let zoom_val: Value = serde_json::from_str(&zoom_raw).unwrap();
        assert_eq!(zoom_val["result"]["isError"], false, "got {zoom_raw}");
        {
            let g = live_host.doc.lock().unwrap();
            assert_eq!(g.0.zoom_ranges.len(), 1);
            assert_eq!(g.1, 2);
        }

        // Different explicit projects_dir does NOT hijack the running app.
        let other_dir = dir.join("other_projects");
        fs::create_dir_all(&other_dir).unwrap();
        assert!(
            AppChannelClient::connect_if_running_for_projects(&dir, Some(&other_dir)).is_none()
        );
        // Matching explicit projects_dir DOES connect.
        assert!(
            AppChannelClient::connect_if_running_for_projects(&dir, Some(&projects_dir)).is_some()
        );

        drop(client);
        channel.close();
        assert!(!channel.discovery_path().exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn dead_pid_in_discovery_returns_none_for_disk_fallback() {
        let dir = std::env::temp_dir().join(format!("os_app_chan_dead_{}", next_unique_id("t")));
        fs::create_dir_all(&dir).unwrap();
        let stale = AppChannelDiscovery {
            pid: 999_999_991,
            endpoint: platform::new_endpoint(&dir),
            token: "deadtoken".into(),
            projects_dir: None,
        };
        write_discovery_atomic(&discovery_file_path(&dir), &stale).unwrap();
        assert!(read_discovery(&dir).is_none());
        assert!(AppChannelClient::connect_if_running(&dir).is_none());
        let _ = fs::remove_dir_all(&dir);
    }
}
