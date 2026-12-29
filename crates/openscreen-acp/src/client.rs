//! Stdio ACP child process lifecycle, cross-platform process-tree termination,
//! streaming JSON-RPC 2.0 I/O, cancellation, interactive permission responses,
//! and secret redaction.

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};

use crate::harnesses::{
    compose_prompt_text, join_search_paths, AcpLaunchSpec, HarnessId, ProjectContextSummary,
};
use crate::protocol::{
    classify_agent_error, parse_incoming_message, parse_initialize_result,
    parse_permission_request, parse_session_new_result, parse_session_update, AcpErrorKind,
    AcpEvent, AuthMethodInfo, CancelSessionParams, IncomingMessage, InitializeParams,
    InitializeResult, JsonRpcError, JsonRpcId, JsonRpcNotification, JsonRpcRequest,
    JsonRpcResponse, LoadSessionParams, McpServerSpec, NewSessionParams, PermissionOption,
    PermissionResponse, PromptContentBlock, PromptParams, SetSessionModeParams,
    SetSessionModelParams,
};

const DEFAULT_RPC_TIMEOUT: Duration = Duration::from_secs(30);
const GRACEFUL_SHUTDOWN_WAIT: Duration = Duration::from_millis(250);
const MAX_STDERR_TAIL_LINES: usize = 64;
const MAX_STDERR_LINE_BYTES: usize = 1024;

// ---------------------------------------------------------------------------
// Cross-platform Win32 Job Object guard
// ---------------------------------------------------------------------------

#[cfg(windows)]
mod win_job {
    use std::ffi::c_void;
    use std::os::windows::io::AsRawHandle;
    use std::process::Child;

    type Handle = *mut c_void;

    const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS: u32 = 9;
    const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x0000_2000;

    #[repr(C)]
    #[derive(Default)]
    struct JobObjectBasicLimitInformation {
        per_process_user_time_limit: i64,
        per_job_user_time_limit: i64,
        limit_flags: u32,
        minimum_working_set_size: usize,
        maximum_working_set_size: usize,
        active_process_limit: u32,
        affinity: usize,
        priority_class: u32,
        scheduling_class: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct IoCounters {
        read_operation_count: u64,
        write_operation_count: u64,
        other_operation_count: u64,
        read_transfer_count: u64,
        write_transfer_count: u64,
        other_transfer_count: u64,
    }

    #[repr(C)]
    #[derive(Default)]
    pub(super) struct JobObjectExtendedLimitInformation {
        basic_limit_information: JobObjectBasicLimitInformation,
        io_info: IoCounters,
        process_memory_limit: usize,
        job_memory_limit: usize,
        peak_process_memory_used: usize,
        peak_job_memory_used: usize,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateJobObjectW(lp_job_attributes: *mut c_void, lp_name: *const u16) -> Handle;
        fn SetInformationJobObject(
            h_job: Handle,
            job_object_information_class: u32,
            lp_job_object_information: *const c_void,
            cb_job_object_information_length: u32,
        ) -> i32;
        fn AssignProcessToJobObject(h_job: Handle, h_process: Handle) -> i32;
        fn TerminateJobObject(h_job: Handle, u_exit_code: u32) -> i32;
        fn CloseHandle(h_object: Handle) -> i32;
    }

    /// Win32 Job Object configured with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`
    /// so the child process and every grandchild exit when the guard drops.
    pub(super) struct WinJobGuard {
        handle: Handle,
    }

    // SAFETY: Win32 kernel HANDLEs are process-wide and safe to send across threads.
    unsafe impl Send for WinJobGuard {}

    impl WinJobGuard {
        pub(super) fn attach(child: &Child) -> Option<Self> {
            // SAFETY: Standard Win32 Job Object lifecycle with valid pointers and struct size.
            unsafe {
                let job = CreateJobObjectW(std::ptr::null_mut(), std::ptr::null());
                if job.is_null() {
                    return None;
                }
                let mut info = JobObjectExtendedLimitInformation::default();
                info.basic_limit_information.limit_flags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                let ok = SetInformationJobObject(
                    job,
                    JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS,
                    (&info as *const JobObjectExtendedLimitInformation).cast::<c_void>(),
                    std::mem::size_of::<JobObjectExtendedLimitInformation>() as u32,
                );
                if ok == 0 {
                    let _ = CloseHandle(job);
                    return None;
                }
                let proc_handle = child.as_raw_handle();
                if AssignProcessToJobObject(job, proc_handle) == 0 {
                    let _ = CloseHandle(job);
                    return None;
                }
                Some(Self { handle: job })
            }
        }

        pub(super) fn terminate(&self) {
            if !self.handle.is_null() {
                // SAFETY: `self.handle` is a valid Job Object handle owned by `self`.
                unsafe {
                    let _ = TerminateJobObject(self.handle, 1);
                }
            }
        }
    }

    impl Drop for WinJobGuard {
        fn drop(&mut self) {
            if !self.handle.is_null() {
                // SAFETY: Closing our owned Win32 Job Object handle once on Drop.
                unsafe {
                    let _ = CloseHandle(self.handle);
                }
                self.handle = std::ptr::null_mut();
            }
        }
    }
}

#[cfg(unix)]
mod unix_proc {
    extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }

    const SIGTERM: i32 = 15;
    const SIGKILL: i32 = 9;

    pub(super) fn terminate_process_group(pgid: u32, force: bool) {
        if let Ok(signed) = i32::try_from(pgid) {
            if signed > 0 {
                let sig = if force { SIGKILL } else { SIGTERM };
                // SAFETY: Standard POSIX `kill(-pgid, sig)` targeting the child's own process group.
                unsafe {
                    let _ = kill(-signed, sig);
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Secret redaction helpers
// ---------------------------------------------------------------------------

fn redact_secrets(input: &str, secrets: &[String]) -> String {
    if secrets.is_empty() || input.is_empty() {
        return input.to_string();
    }
    let mut ordered: Vec<&str> = secrets
        .iter()
        .map(String::as_str)
        .filter(|s| s.len() >= 4)
        .collect();
    // Replace longer secrets first (e.g. "Bearer <tok>" before "<tok>").
    ordered.sort_by_key(|s| std::cmp::Reverse(s.len()));

    let mut out = input.to_string();
    for secret in ordered {
        if out.contains(secret) {
            out = out.replace(secret, "[REDACTED]");
        }
    }
    out
}

fn redact_event(ev: AcpEvent, secrets: &[String]) -> AcpEvent {
    if secrets.is_empty() {
        return ev;
    }
    match ev {
        AcpEvent::TextDelta { text } => AcpEvent::TextDelta {
            text: redact_secrets(&text, secrets),
        },
        AcpEvent::ThoughtDelta { text } => AcpEvent::ThoughtDelta {
            text: redact_secrets(&text, secrets),
        },
        AcpEvent::ToolCallStart {
            id,
            name,
            title,
            scope,
            args_summary,
        } => AcpEvent::ToolCallStart {
            id,
            name,
            title: redact_secrets(&title, secrets),
            scope,
            args_summary: args_summary.map(|s| redact_secrets(&s, secrets)),
        },
        AcpEvent::ToolCallUpdate {
            id,
            status,
            result_summary,
            is_error,
        } => AcpEvent::ToolCallUpdate {
            id,
            status,
            result_summary: result_summary.map(|s| redact_secrets(&s, secrets)),
            is_error,
        },
        AcpEvent::PermissionRequest {
            request_id,
            tool_name,
            title,
            description,
            scope,
            options,
        } => AcpEvent::PermissionRequest {
            request_id,
            tool_name,
            title: redact_secrets(&title, secrets),
            description: description.map(|s| redact_secrets(&s, secrets)),
            scope,
            options,
        },
        AcpEvent::AuthRequired {
            harness_id,
            message,
            login_command,
            auth_methods,
            suggest_fal_fallback,
        } => AcpEvent::AuthRequired {
            harness_id,
            message: redact_secrets(&message, secrets),
            login_command,
            auth_methods,
            suggest_fal_fallback,
        },
        AcpEvent::Error {
            code,
            message,
            remediation,
            suggest_fal_fallback,
        } => AcpEvent::Error {
            code,
            message: redact_secrets(&message, secrets),
            remediation: remediation.map(|s| redact_secrets(&s, secrets)),
            suggest_fal_fallback,
        },
        other => other,
    }
}

// ---------------------------------------------------------------------------
// Internal client state
// ---------------------------------------------------------------------------

enum PendingRequest {
    Sync(mpsc::Sender<std::result::Result<Value, JsonRpcError>>),
    Prompt,
}

struct PendingPermission {
    rpc_id: JsonRpcId,
    session_id: Option<String>,
    options: Vec<PermissionOption>,
}

#[derive(Default)]
struct PermissionState {
    pending: HashMap<String, PendingPermission>,
    /// Sessions whose turn was cancelled, until their next prompt: a permission
    /// request the agent sent before it read the cancel can still arrive.
    cancelled_sessions: HashSet<String>,
}

struct ProcessState {
    child: Child,
    #[cfg(windows)]
    win_job: Option<win_job::WinJobGuard>,
}

struct ClientInner {
    harness_id: HarnessId,
    stdin: Mutex<Option<ChildStdin>>,
    next_id: AtomicI64,
    pending_requests: Mutex<HashMap<String, PendingRequest>>,
    permissions: Mutex<PermissionState>,
    stderr_tail: Mutex<VecDeque<String>>,
    secrets: Mutex<Vec<String>>,
    init_state: Mutex<Option<InitializeResult>>,
    sessions_with_system_prompt: Mutex<HashSet<String>>,
    first_turn_injected: Mutex<HashSet<String>>,
    event_tx: mpsc::Sender<AcpEvent>,
    shutdown_flag: AtomicBool,
}

impl ClientInner {
    fn register_secrets(&self, new_secrets: Vec<String>) {
        if new_secrets.is_empty() {
            return;
        }
        if let Ok(mut guard) = self.secrets.lock() {
            for s in new_secrets {
                if s.len() >= 4 && !guard.contains(&s) {
                    guard.push(s);
                }
            }
        }
    }

    fn secrets_snapshot(&self) -> Vec<String> {
        self.secrets.lock().map(|g| g.clone()).unwrap_or_default()
    }

    fn redact(&self, text: &str) -> String {
        let snapshot = self.secrets_snapshot();
        redact_secrets(text, &snapshot)
    }

    fn emit_event(&self, ev: AcpEvent) {
        let snapshot = self.secrets_snapshot();
        let safe_ev = redact_event(ev, &snapshot);
        let _ = self.event_tx.send(safe_ev);
    }

    fn push_stderr_line(&self, raw_line: &str) {
        let truncated = if raw_line.len() > MAX_STDERR_LINE_BYTES {
            let mut end = MAX_STDERR_LINE_BYTES;
            while end > 0 && !raw_line.is_char_boundary(end) {
                end -= 1;
            }
            &raw_line[..end]
        } else {
            raw_line
        };
        let safe = self.redact(truncated.trim_end_matches(['\r', '\n']));
        if safe.is_empty() {
            return;
        }
        if let Ok(mut tail) = self.stderr_tail.lock() {
            if tail.len() >= MAX_STDERR_TAIL_LINES {
                tail.pop_front();
            }
            tail.push_back(safe);
        }
    }

    fn stderr_snapshot(&self) -> Vec<String> {
        self.stderr_tail
            .lock()
            .map(|g| g.iter().cloned().collect())
            .unwrap_or_default()
    }

    fn auth_methods_snapshot(&self) -> Vec<AuthMethodInfo> {
        self.init_state
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|i| i.auth_methods.clone()))
            .unwrap_or_default()
    }

    fn write_json_line<T: serde::Serialize>(&self, payload: &T) -> Result<()> {
        let line = serde_json::to_string(payload)?;
        let mut guard = self
            .stdin
            .lock()
            .map_err(|_| anyhow!("ACP stdin mutex poisoned"))?;
        let stdin = guard
            .as_mut()
            .ok_or_else(|| anyhow!("ACP agent stdin is already closed"))?;
        stdin
            .write_all(line.as_bytes())
            .context("failed to write JSON-RPC frame to ACP stdin")?;
        stdin
            .write_all(b"\n")
            .context("failed to write newline to ACP stdin")?;
        stdin.flush().context("failed to flush ACP stdin")?;
        Ok(())
    }

    fn reply_permission(&self, rpc_id: JsonRpcId, outcome: Value) -> Result<()> {
        self.write_json_line(&JsonRpcResponse::ok(rpc_id, json!({ "outcome": outcome })))
    }

    fn send_rpc_sync(
        &self,
        method: &str,
        params: Option<Value>,
        timeout: Duration,
    ) -> Result<std::result::Result<Value, JsonRpcError>> {
        let id = JsonRpcId::Number(self.next_id.fetch_add(1, Ordering::Relaxed));
        let key = id.map_key();
        let (tx, rx) = mpsc::channel();

        {
            let mut map = self
                .pending_requests
                .lock()
                .map_err(|_| anyhow!("ACP pending_requests mutex poisoned"))?;
            map.insert(key.clone(), PendingRequest::Sync(tx));
        }

        let req = JsonRpcRequest::new(id, method, params);
        if let Err(err) = self.write_json_line(&req) {
            if let Ok(mut map) = self.pending_requests.lock() {
                map.remove(&key);
            }
            return Err(err);
        }

        match rx.recv_timeout(timeout) {
            Ok(resp) => Ok(resp),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if let Ok(mut map) = self.pending_requests.lock() {
                    map.remove(&key);
                }
                let msg = format!("ACP `{method}` timed out after {}s", timeout.as_secs());
                self.emit_event(AcpEvent::Error {
                    code: AcpErrorKind::Timeout,
                    message: msg.clone(),
                    remediation: None,
                    suggest_fal_fallback: false,
                });
                bail!(msg)
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                let tail = self.stderr_snapshot();
                let detail = if tail.is_empty() {
                    format!("ACP agent exited before responding to `{method}`")
                } else {
                    format!(
                        "ACP agent exited before responding to `{method}` (stderr: {})",
                        tail.join(" | ")
                    )
                };
                bail!(detail)
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Public ACP Client Handle
// ---------------------------------------------------------------------------

/// Handle to a running ACP stdio agent process.
///
/// Dropping this handle automatically shuts down the child process and its
/// entire process tree (Win32 Job Object / Unix process group) and joins
/// reader threads cleanly.
pub struct AcpClientHandle {
    child_pid: u32,
    inner: Arc<ClientInner>,
    process: Mutex<Option<ProcessState>>,
    stdout_thread: Mutex<Option<JoinHandle<()>>>,
    stderr_thread: Mutex<Option<JoinHandle<()>>>,
}

impl AcpClientHandle {
    /// Spawn the ACP agent process configured by `launch_spec` and start the
    /// background stdout/stderr reader threads.
    pub fn start(launch_spec: AcpLaunchSpec, event_tx: mpsc::Sender<AcpEvent>) -> Result<Self> {
        let mut cmd = Command::new(&launch_spec.command);
        cmd.args(&launch_spec.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        if let Some(cwd) = &launch_spec.cwd {
            cmd.current_dir(cwd);
        }

        if let Some(joined_path) = join_search_paths(&launch_spec.search_paths) {
            cmd.env("PATH", joined_path);
        }

        for (k, v) in &launch_spec.launch_env.env_vars {
            cmd.env(k, v);
        }
        for (k, secret) in launch_spec.launch_env.secrets_iter() {
            cmd.env(k, secret.expose());
        }

        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }

        let mut child = cmd.spawn().map_err(|err| {
            let msg = format!(
                "failed to spawn ACP agent `{}`: {err}",
                launch_spec.command.display()
            );
            let _ = event_tx.send(AcpEvent::Error {
                code: AcpErrorKind::ProcessSpawnFailed,
                message: msg.clone(),
                remediation: None,
                suggest_fal_fallback: true,
            });
            anyhow!(msg)
        })?;

        let child_pid = child.id();

        #[cfg(windows)]
        let win_job = win_job::WinJobGuard::attach(&child);

        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| anyhow!("failed to open ACP child stdin"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| anyhow!("failed to open ACP child stdout"))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| anyhow!("failed to open ACP child stderr"))?;

        let initial_secrets = launch_spec.launch_env.secret_values();
        let inner = Arc::new(ClientInner {
            harness_id: launch_spec.harness_id,
            stdin: Mutex::new(Some(stdin)),
            next_id: AtomicI64::new(1),
            pending_requests: Mutex::new(HashMap::new()),
            permissions: Mutex::new(PermissionState::default()),
            stderr_tail: Mutex::new(VecDeque::with_capacity(MAX_STDERR_TAIL_LINES)),
            secrets: Mutex::new(initial_secrets),
            init_state: Mutex::new(None),
            sessions_with_system_prompt: Mutex::new(HashSet::new()),
            first_turn_injected: Mutex::new(HashSet::new()),
            event_tx,
            shutdown_flag: AtomicBool::new(false),
        });

        let stderr_inner = Arc::clone(&inner);
        let stderr_thread = thread::Builder::new()
            .name("openscreen-acp-stderr".to_string())
            .spawn(move || {
                let mut reader = BufReader::new(stderr);
                let mut line = String::new();
                loop {
                    line.clear();
                    match reader.read_line(&mut line) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => stderr_inner.push_stderr_line(&line),
                    }
                }
            })
            .context("failed to spawn ACP stderr reader thread")?;

        let stdout_inner = Arc::clone(&inner);
        let stdout_thread = thread::Builder::new()
            .name("openscreen-acp-stdout".to_string())
            .spawn(move || run_stdout_loop(stdout_inner, stdout))
            .context("failed to spawn ACP stdout reader thread")?;

        Ok(Self {
            child_pid,
            inner,
            process: Mutex::new(Some(ProcessState {
                child,
                #[cfg(windows)]
                win_job,
            })),
            stdout_thread: Mutex::new(Some(stdout_thread)),
            stderr_thread: Mutex::new(Some(stderr_thread)),
        })
    }

    /// OS process ID of the spawned ACP agent process.
    pub fn child_pid(&self) -> u32 {
        self.child_pid
    }

    /// Bounded, secret-redacted diagnostic tail captured from the agent's stderr.
    pub fn stderr_tail(&self) -> Vec<String> {
        self.inner.stderr_snapshot()
    }

    /// Cached [`InitializeResult`] once [`Self::initialize`] has succeeded.
    pub fn initialize_result(&self) -> Option<InitializeResult> {
        self.inner.init_state.lock().ok().and_then(|g| g.clone())
    }

    /// Perform the ACP `initialize` handshake with default timeout.
    pub fn initialize(&self) -> Result<InitializeResult> {
        self.initialize_with_timeout(DEFAULT_RPC_TIMEOUT)
    }

    /// Perform the ACP `initialize` handshake with an explicit timeout.
    pub fn initialize_with_timeout(&self, timeout: Duration) -> Result<InitializeResult> {
        let params = InitializeParams::openscreen(env!("CARGO_PKG_VERSION"));
        let raw_params = serde_json::to_value(params)?;
        match self
            .inner
            .send_rpc_sync("initialize", Some(raw_params), timeout)?
        {
            Ok(val) => {
                let parsed = parse_initialize_result(&val);
                if let Ok(mut guard) = self.inner.init_state.lock() {
                    *guard = Some(parsed.clone());
                }
                self.inner.emit_event(AcpEvent::Initialized {
                    agent_name: parsed.agent_name.clone(),
                    agent_version: parsed.agent_version.clone(),
                    supports_system_prompt: parsed.supports_system_prompt,
                    supports_load_session: parsed.supports_load_session,
                    models: parsed.models.clone(),
                    modes: parsed.modes.clone(),
                    auth_methods: parsed.auth_methods.clone(),
                });
                Ok(parsed)
            }
            Err(rpc_err) => {
                let safe_msg = self.inner.redact(&rpc_err.message);
                let ev = classify_agent_error(
                    Some(self.inner.harness_id),
                    Some(rpc_err.code),
                    &safe_msg,
                    rpc_err.data.as_ref(),
                    &[],
                );
                self.inner.emit_event(ev);
                bail!("ACP `initialize` failed ({}): {}", rpc_err.code, safe_msg)
            }
        }
    }

    /// Open a new ACP session attached to OpenScreen's Live MCP server(s).
    ///
    /// Only passes `systemPrompt` on the wire when the agent advertised
    /// `supportsSystemPrompt: true` during `initialize`.
    pub fn new_session(
        &self,
        cwd: impl AsRef<Path>,
        mcp_servers: Vec<McpServerSpec>,
        system_prompt: Option<String>,
    ) -> Result<String> {
        for spec in &mcp_servers {
            self.inner.register_secrets(spec.secret_values());
        }

        let supports_sp = self
            .initialize_result()
            .is_some_and(|i| i.supports_system_prompt);
        let wire_system_prompt = if supports_sp { system_prompt } else { None };
        let sent_system_prompt = wire_system_prompt.is_some();

        let params = NewSessionParams {
            cwd: cwd.as_ref().to_string_lossy().to_string(),
            mcp_servers,
            system_prompt: wire_system_prompt,
        };
        let raw_params = serde_json::to_value(params)?;

        match self
            .inner
            .send_rpc_sync("session/new", Some(raw_params), DEFAULT_RPC_TIMEOUT)?
        {
            Ok(val) => {
                let parsed = parse_session_new_result(&val)?;
                if sent_system_prompt {
                    if let Ok(mut guard) = self.inner.sessions_with_system_prompt.lock() {
                        guard.insert(parsed.session_id.clone());
                    }
                }
                // Merge any models/modes discovered on `session/new` into cached init_state.
                if (!parsed.models.is_empty() || !parsed.modes.is_empty())
                    && self.inner.init_state.lock().is_ok()
                {
                    if let Ok(mut guard) = self.inner.init_state.lock() {
                        if let Some(init) = guard.as_mut() {
                            if init.models.is_empty() && !parsed.models.is_empty() {
                                init.models = parsed.models.clone();
                            }
                            if init.modes.is_empty() && !parsed.modes.is_empty() {
                                init.modes = parsed.modes.clone();
                            }
                        }
                    }
                }
                self.inner.emit_event(AcpEvent::SessionReady {
                    session_id: parsed.session_id.clone(),
                    resumed: false,
                });
                Ok(parsed.session_id)
            }
            Err(rpc_err) => {
                let safe_msg = self.inner.redact(&rpc_err.message);
                let auth_methods = self.inner.auth_methods_snapshot();
                let ev = classify_agent_error(
                    Some(self.inner.harness_id),
                    Some(rpc_err.code),
                    &safe_msg,
                    rpc_err.data.as_ref(),
                    &auth_methods,
                );
                self.inner.emit_event(ev);
                bail!("ACP `session/new` failed ({}): {}", rpc_err.code, safe_msg)
            }
        }
    }

    /// Attempt to resume an existing ACP session when the agent supports `session/load`.
    /// Returns `Ok(false)` cleanly if unsupported or if the session cannot be resumed.
    pub fn load_session(
        &self,
        session_id: &str,
        cwd: impl AsRef<Path>,
        mcp_servers: Vec<McpServerSpec>,
    ) -> Result<bool> {
        let supports_load = self
            .initialize_result()
            .is_some_and(|i| i.supports_load_session);
        if !supports_load {
            return Ok(false);
        }

        for spec in &mcp_servers {
            self.inner.register_secrets(spec.secret_values());
        }

        let params = LoadSessionParams {
            session_id: session_id.to_string(),
            cwd: cwd.as_ref().to_string_lossy().to_string(),
            mcp_servers,
        };
        let raw_params = serde_json::to_value(params)?;
        match self
            .inner
            .send_rpc_sync("session/load", Some(raw_params), DEFAULT_RPC_TIMEOUT)?
        {
            Ok(_) => {
                self.inner.emit_event(AcpEvent::SessionReady {
                    session_id: session_id.to_string(),
                    resumed: true,
                });
                Ok(true)
            }
            Err(rpc_err) => {
                // Method not found / session not found -> fall back gracefully to `new_session`.
                if rpc_err.code == -32601 || rpc_err.code == -32002 {
                    return Ok(false);
                }
                let safe_msg = self.inner.redact(&rpc_err.message);
                let auth_methods = self.inner.auth_methods_snapshot();
                let ev = classify_agent_error(
                    Some(self.inner.harness_id),
                    Some(rpc_err.code),
                    &safe_msg,
                    rpc_err.data.as_ref(),
                    &auth_methods,
                );
                if matches!(ev, AcpEvent::AuthRequired { .. }) {
                    self.inner.emit_event(ev);
                    bail!("ACP `session/load` auth failed: {safe_msg}");
                }
                Ok(false)
            }
        }
    }

    /// Switch the active model for a session (`session/set_model`).
    pub fn set_model(&self, session_id: &str, model_id: &str) -> Result<()> {
        let params = SetSessionModelParams {
            session_id: session_id.to_string(),
            model_id: model_id.to_string(),
        };
        match self.inner.send_rpc_sync(
            "session/set_model",
            Some(serde_json::to_value(params)?),
            DEFAULT_RPC_TIMEOUT,
        )? {
            Ok(_) => Ok(()),
            Err(err) => bail!(
                "ACP `session/set_model` failed: {}",
                self.inner.redact(&err.message)
            ),
        }
    }

    /// Switch the active mode for a session (`session/set_mode`).
    pub fn set_mode(&self, session_id: &str, mode_id: &str) -> Result<()> {
        let params = SetSessionModeParams {
            session_id: session_id.to_string(),
            mode_id: mode_id.to_string(),
        };
        match self.inner.send_rpc_sync(
            "session/set_mode",
            Some(serde_json::to_value(params)?),
            DEFAULT_RPC_TIMEOUT,
        )? {
            Ok(_) => Ok(()),
            Err(err) => bail!(
                "ACP `session/set_mode` failed: {}",
                self.inner.redact(&err.message)
            ),
        }
    }

    /// Send a user prompt turn non-blockingly.
    ///
    /// Streamed updates (`ThoughtDelta`, `TextDelta`, `ToolCallStart`,
    /// `ToolCallUpdate`, `PlanUpdate`, `PermissionRequest`) and turn completion
    /// (`TurnComplete` / `AuthRequired` / `Error`) are delivered onto `event_tx`
    /// in strict FIFO order while [`Self::cancel`] and [`Self::respond_permission`]
    /// remain immediately callable.
    pub fn send_prompt(
        &self,
        session_id: &str,
        text: &str,
        first_turn_context: Option<&ProjectContextSummary>,
    ) -> Result<()> {
        self.send_prompt_with_options(session_id, text, first_turn_context, None, None)
    }

    /// Send a user prompt turn with optional per-turn `model_id` / `mode_id`.
    pub fn send_prompt_with_options(
        &self,
        session_id: &str,
        text: &str,
        first_turn_context: Option<&ProjectContextSummary>,
        model_id: Option<String>,
        mode_id: Option<String>,
    ) -> Result<()> {
        let is_first_turn = self
            .inner
            .first_turn_injected
            .lock()
            .map(|mut set| set.insert(session_id.to_string()))
            .unwrap_or(false);

        let supports_sp = self
            .initialize_result()
            .is_some_and(|i| i.supports_system_prompt);
        let session_had_sp = self
            .inner
            .sessions_with_system_prompt
            .lock()
            .map(|set| set.contains(session_id))
            .unwrap_or(false);

        let should_inject = is_first_turn
            && first_turn_context.is_some_and(|ctx| {
                !supports_sp || !session_had_sp || ctx.always_inject_first_turn_header
            });
        let final_text = compose_prompt_text(text, first_turn_context, should_inject);

        if let Ok(mut permissions) = self.inner.permissions.lock() {
            permissions.cancelled_sessions.remove(session_id);
        }

        let id = JsonRpcId::Number(self.inner.next_id.fetch_add(1, Ordering::Relaxed));
        let key = id.map_key();
        {
            let mut map = self
                .inner
                .pending_requests
                .lock()
                .map_err(|_| anyhow!("ACP pending_requests mutex poisoned"))?;
            map.insert(key.clone(), PendingRequest::Prompt);
        }

        let params = PromptParams {
            session_id: session_id.to_string(),
            prompt: vec![PromptContentBlock::Text { text: final_text }],
            model_id,
            mode_id,
        };
        let req = JsonRpcRequest::new(id, "session/prompt", Some(serde_json::to_value(params)?));
        if let Err(err) = self.inner.write_json_line(&req) {
            if let Ok(mut map) = self.inner.pending_requests.lock() {
                map.remove(&key);
            }
            return Err(err);
        }
        Ok(())
    }

    /// Immediately send an ACP `session/cancel` notification for an active turn.
    ///
    /// ACP requires the client to answer every permission request still pending on
    /// that turn with `cancelled`: the agent may be waiting for one to end the turn.
    pub fn cancel(&self, session_id: &str) -> Result<()> {
        let notif = JsonRpcNotification::new(
            "session/cancel",
            Some(serde_json::to_value(CancelSessionParams {
                session_id: session_id.to_string(),
            })?),
        );
        let (inserted_cancel, cancelled_keys): (bool, std::collections::HashSet<String>) = {
            let mut permissions = self
                .inner
                .permissions
                .lock()
                .map_err(|_| anyhow!("ACP permissions mutex poisoned"))?;
            let inserted = permissions
                .cancelled_sessions
                .insert(session_id.to_string());
            let keys = permissions
                .pending
                .iter()
                .filter(|(_, p)| p.session_id.as_deref().is_none_or(|s| s == session_id))
                .map(|(k, _)| k.clone())
                .collect();
            (inserted, keys)
        };
        if let Err(err) = self.inner.write_json_line(&notif) {
            if inserted_cancel {
                if let Ok(mut permissions) = self.inner.permissions.lock() {
                    permissions.cancelled_sessions.remove(session_id);
                }
            }
            return Err(err);
        }

        let mut unanswered = Vec::new();
        if !cancelled_keys.is_empty() {
            let mut permissions = self
                .inner
                .permissions
                .lock()
                .map_err(|_| anyhow!("ACP permissions mutex poisoned"))?;
            for key in cancelled_keys {
                if let Some(p) = permissions.pending.remove(&key) {
                    unanswered.push(p.rpc_id);
                }
            }
        }
        for rpc_id in unanswered {
            self.inner
                .reply_permission(rpc_id, json!({ "outcome": "cancelled" }))?;
        }
        Ok(())
    }

    /// Reply to a pending agent `session/request_permission` request.
    pub fn respond_permission(
        &self,
        request_id: &str,
        option_id: Option<&str>,
        allow: bool,
    ) -> Result<()> {
        let pending = {
            let mut permissions = self
                .inner
                .permissions
                .lock()
                .map_err(|_| anyhow!("ACP permissions mutex poisoned"))?;
            permissions
                .pending
                .remove(request_id)
                .ok_or_else(|| anyhow!("no pending permission request `{request_id}`"))?
        };

        let outcome = if let Some(explicit_opt) = option_id {
            json!({
                "outcome": "selected",
                "optionId": explicit_opt,
            })
        } else if allow {
            let chosen = pending
                .options
                .iter()
                .find(|o| o.kind.is_allow())
                .or_else(|| pending.options.first())
                .map(|o| o.option_id.as_str())
                .unwrap_or("allow_once");
            json!({
                "outcome": "selected",
                "optionId": chosen,
            })
        } else if let Some(reject_opt) = pending.options.iter().find(|o| o.kind.is_reject()) {
            json!({
                "outcome": "selected",
                "optionId": reject_opt.option_id,
            })
        } else {
            json!({
                "outcome": "cancelled",
            })
        };

        self.inner.reply_permission(pending.rpc_id, outcome)
    }

    /// Convenience wrapper accepting a [`PermissionResponse`] struct directly.
    pub fn respond_permission_struct(&self, response: &PermissionResponse) -> Result<()> {
        self.respond_permission(
            &response.request_id,
            response.option_id.as_deref(),
            response.allow,
        )
    }

    /// Gracefully close stdin, wait briefly, forcefully terminate the entire
    /// process tree if still alive, and join background I/O threads cleanly.
    /// Idempotent and automatically invoked on [`Drop`].
    pub fn shutdown(&self) {
        self.inner.shutdown_flag.store(true, Ordering::Release);

        // 1. Close child stdin to signal cooperative EOF.
        if let Ok(mut guard) = self.inner.stdin.lock() {
            let _ = guard.take();
        }

        // 2. Wait briefly for cooperative exit, then kill the entire process tree.
        if let Ok(mut proc_guard) = self.process.lock() {
            if let Some(mut state) = proc_guard.take() {
                let deadline = Instant::now() + GRACEFUL_SHUTDOWN_WAIT;
                let mut exited = false;
                while Instant::now() < deadline {
                    match state.child.try_wait() {
                        Ok(Some(_)) => {
                            exited = true;
                            break;
                        }
                        Ok(None) => thread::sleep(Duration::from_millis(10)),
                        Err(_) => break,
                    }
                }

                if !exited {
                    #[cfg(windows)]
                    {
                        if let Some(job) = state.win_job.as_ref() {
                            job.terminate();
                        } else {
                            // Fallback tree kill when Job Object attachment wasn't available.
                            use std::os::windows::process::CommandExt;
                            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                            let _ = Command::new("taskkill")
                                .args(["/PID", &self.child_pid.to_string(), "/T", "/F"])
                                .creation_flags(CREATE_NO_WINDOW)
                                .stdin(Stdio::null())
                                .stdout(Stdio::null())
                                .stderr(Stdio::null())
                                .status();
                        }
                        let _ = state.child.kill();
                        let _ = state.child.wait();
                    }

                    #[cfg(unix)]
                    {
                        unix_proc::terminate_process_group(self.child_pid, false);
                        let term_deadline = Instant::now() + Duration::from_millis(100);
                        let mut terminated = false;
                        while Instant::now() < term_deadline {
                            match state.child.try_wait() {
                                Ok(Some(_)) => {
                                    terminated = true;
                                    break;
                                }
                                Ok(None) => thread::sleep(Duration::from_millis(10)),
                                Err(_) => break,
                            }
                        }
                        if !terminated {
                            unix_proc::terminate_process_group(self.child_pid, true);
                            let _ = state.child.kill();
                            let _ = state.child.wait();
                        }
                    }

                    #[cfg(not(any(windows, unix)))]
                    {
                        let _ = state.child.kill();
                        let _ = state.child.wait();
                    }
                }
            }
        }

        // 3. Join background reader threads cleanly.
        if let Ok(mut guard) = self.stdout_thread.lock() {
            if let Some(handle) = guard.take() {
                let _ = handle.join();
            }
        }
        if let Ok(mut guard) = self.stderr_thread.lock() {
            if let Some(handle) = guard.take() {
                let _ = handle.join();
            }
        }
    }
}

impl Drop for AcpClientHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

// ---------------------------------------------------------------------------
// Stdout reader thread
// ---------------------------------------------------------------------------

fn run_stdout_loop(inner: Arc<ClientInner>, stdout: std::process::ChildStdout) {
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();

    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                match parse_incoming_message(trimmed) {
                    Ok(IncomingMessage::Response(resp)) => handle_response(&inner, resp),
                    Ok(IncomingMessage::Notification(notif)) => handle_notification(&inner, notif),
                    Ok(IncomingMessage::Request(req)) => handle_agent_request(&inner, req),
                    Err(_) => {
                        // Tolerate non-JSON startup banners from CLI wrappers without crashing.
                        inner.push_stderr_line(&format!("[stdout-noise] {trimmed}"));
                    }
                }
            }
            Err(_) => break,
        }
    }

    // Wake up any waiters still waiting on responses when the agent exits.
    let mut had_inflight_prompt = false;
    if let Ok(mut map) = inner.pending_requests.lock() {
        let drained: Vec<PendingRequest> = map.drain().map(|(_, v)| v).collect();
        for pending in drained {
            match pending {
                PendingRequest::Sync(tx) => {
                    let _ = tx.send(Err(JsonRpcError {
                        code: -32099,
                        message: "ACP agent process exited unexpectedly".to_string(),
                        data: None,
                    }));
                }
                PendingRequest::Prompt => {
                    had_inflight_prompt = true;
                }
            }
        }
    }

    if !inner.shutdown_flag.load(Ordering::Acquire) {
        let tail = inner.stderr_snapshot();
        let message = if tail.is_empty() {
            if had_inflight_prompt {
                "ACP agent exited before completing the turn".to_string()
            } else {
                "ACP agent process exited unexpectedly".to_string()
            }
        } else {
            format!("ACP agent exited: {}", tail.join(" | "))
        };
        inner.emit_event(AcpEvent::Error {
            code: AcpErrorKind::ProcessExited,
            message,
            remediation: None,
            suggest_fal_fallback: false,
        });
    }
}

fn handle_response(inner: &ClientInner, resp: JsonRpcResponse) {
    let key = resp.id.map_key();
    let pending = inner
        .pending_requests
        .lock()
        .ok()
        .and_then(|mut map| map.remove(&key));

    let Some(pending) = pending else {
        return;
    };

    match pending {
        PendingRequest::Sync(tx) => {
            if let Some(err) = resp.error {
                let _ = tx.send(Err(err));
            } else {
                let _ = tx.send(Ok(resp.result.unwrap_or(Value::Null)));
            }
        }
        PendingRequest::Prompt => {
            if let Some(err) = resp.error {
                let safe_msg = inner.redact(&err.message);
                if err.code == -32800
                    || safe_msg.to_ascii_lowercase().contains("cancelled")
                    || safe_msg.to_ascii_lowercase().contains("canceled")
                {
                    inner.emit_event(AcpEvent::TurnComplete {
                        stop_reason: "cancelled".to_string(),
                    });
                } else {
                    let auth_methods = inner.auth_methods_snapshot();
                    let ev = classify_agent_error(
                        Some(inner.harness_id),
                        Some(err.code),
                        &safe_msg,
                        err.data.as_ref(),
                        &auth_methods,
                    );
                    inner.emit_event(ev);
                }
            } else {
                let result = resp.result.unwrap_or(Value::Null);
                let stop_reason = result
                    .get("stopReason")
                    .or_else(|| result.get("stop_reason"))
                    .and_then(Value::as_str)
                    .unwrap_or("end_turn")
                    .to_string();
                inner.emit_event(AcpEvent::TurnComplete { stop_reason });
            }
        }
    }
}

fn handle_notification(inner: &ClientInner, notif: JsonRpcNotification) {
    if notif.method == "session/update" || notif.method == "session/updates" {
        if let Some(params) = notif.params {
            if let Some(ev) = parse_session_update(&params) {
                inner.emit_event(ev);
            }
        }
    }
}

fn handle_agent_request(inner: &ClientInner, req: JsonRpcRequest) {
    if req.method == "session/request_permission" {
        let params = req.params.unwrap_or(Value::Null);
        let (event, options) = parse_permission_request(&req.id, &params);
        let request_id = req.id.to_string();
        let session_id = params
            .get("sessionId")
            .and_then(Value::as_str)
            .map(str::to_string);
        if let Ok(mut permissions) = inner.permissions.lock() {
            if session_id
                .as_ref()
                .is_some_and(|s| permissions.cancelled_sessions.contains(s))
            {
                drop(permissions);
                let _ = inner.reply_permission(req.id, json!({ "outcome": "cancelled" }));
                return;
            }
            permissions.pending.insert(
                request_id,
                PendingPermission {
                    rpc_id: req.id,
                    session_id,
                    options,
                },
            );
        }
        inner.emit_event(event);
        return;
    }

    // Explicitly reject disabled client capabilities (`fs/*`, `terminal/*`, etc.)
    // immediately so the agent never stalls waiting for a reply.
    let err_resp = JsonRpcResponse::err(
        req.id,
        -32601,
        format!(
            "client capability `{}` is disabled by OpenScreen (use OpenScreen MCP tools instead)",
            req.method
        ),
    );
    let _ = inner.write_json_line(&err_resp);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_redactor_masks_longest_first() {
        let secrets = vec![
            "tok_secret_123".to_string(),
            "Bearer tok_secret_123".to_string(),
            "fal_key_abc987".to_string(),
        ];
        let raw = "Header Authorization: Bearer tok_secret_123 failed with FAL_KEY=fal_key_abc987";
        let safe = redact_secrets(raw, &secrets);
        assert!(!safe.contains("tok_secret_123"));
        assert!(!safe.contains("fal_key_abc987"));
        assert!(safe.contains("[REDACTED]"));
    }

    #[cfg(all(windows, target_pointer_width = "64"))]
    #[test]
    fn win32_job_object_struct_matches_sdk_64bit_layout() {
        assert_eq!(
            std::mem::size_of::<win_job::JobObjectExtendedLimitInformation>(),
            144
        );
    }
}
