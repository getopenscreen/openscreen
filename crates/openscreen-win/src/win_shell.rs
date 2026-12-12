//! Full Win32 application shell (`#[cfg(windows)]`):
//! - Editor window (`WS_OVERLAPPEDWINDOW`) with `DirectComposition` zero-copy presenter,
//!   real `WM_GETOBJECT` UI Automation (`uia.rs`), and `WM_IME_*` composition
//! - Click-through HUD (`WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW`)
//!   with `SetWindowDisplayAffinity` (`WDA_EXCLUDEFROMCAPTURE` / `OPENSCREEN_DISABLE_CONTENT_PROTECTION=1`)
//!   and cursor poll lifting `WS_EX_TRANSPARENT` when hovering interactive controls
//! - System Tray (`Shell_NotifyIconW`) & Global Hotkey (`Ctrl+Shift+O` via `RegisterHotKey`)

use std::ffi::c_void;
use std::sync::{Arc, Mutex};

use anyhow::Result;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::Ime::{
    ImmGetCompositionStringW, ImmGetContext, ImmReleaseContext, GCS_COMPSTR, GCS_CURSORPOS,
    GCS_RESULTSTR,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, RegisterHotKey, UnregisterHotKey, MOD_CONTROL, MOD_SHIFT, VK_CONTROL, VK_SHIFT,
};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetCursorPos, GetWindowLongPtrW,
    GetWindowLongW, LoadIconW, PeekMessageW, PostQuitMessage, RegisterClassExW,
    SetForegroundWindow, SetWindowDisplayAffinity, SetWindowLongPtrW, SetWindowLongW, ShowWindow,
    TranslateMessage, CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA, GWL_EXSTYLE, IDI_APPLICATION, MSG,
    PM_REMOVE, SW_HIDE, SW_SHOW, WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WM_APP, WM_CHAR, WM_DESTROY,
    WM_GETOBJECT, WM_HOTKEY, WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION, WM_IME_STARTCOMPOSITION,
    WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_PAINT, WM_QUIT, WM_RBUTTONUP, WNDCLASSEXW,
    WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_OVERLAPPEDWINDOW,
    WS_POPUP,
};

use openscreen_core::ai::get_provider_definition;
use openscreen_core::ai_http::{HttpsSseTransport, HttpsTransportConfig};
use openscreen_core::secrets::resolve_provider_api_key;

use crate::audio_wasapi::SharedAudioMixerState;
use crate::theme::{ThemeMode, SUPPORTED_LOCALES};
use crate::uia::handle_wm_getobject;
use crate::ui_model::{
    compute_editor_layout, hit_test_editor_ui, EditorPilotState, HudPilotState, UiControlHit,
};
use crate::vault::open_native_vault;
use crate::win_gpu::{DirectCompositionPresenter, ZeroCopyGpuPipeline};

const HOTKEY_TOGGLE_ID: i32 = 1;
const WM_TRAY_ICON: u32 = WM_APP + 101;
const TRAY_UID: u32 = 1;

pub fn apply_hud_content_protection(hwnd: HWND, protect: bool) -> Result<()> {
    let disabled_by_env = std::env::var("OPENSCREEN_DISABLE_CONTENT_PROTECTION")
        .is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
    let flag = if protect && !disabled_by_env {
        WDA_EXCLUDEFROMCAPTURE
    } else {
        WDA_NONE
    };
    unsafe { SetWindowDisplayAffinity(hwnd, flag) }?;
    Ok(())
}

/// Dynamically flip `WS_EX_TRANSPARENT` so empty HUD space clicks through while interactive
/// buttons accept OS cursor hits.
pub fn set_hud_click_through(hwnd: HWND, click_through: bool) {
    let style = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) };
    let next = if click_through {
        style | (WS_EX_TRANSPARENT.0 as i32)
    } else {
        style & !(WS_EX_TRANSPARENT.0 as i32)
    };
    if next != style {
        unsafe {
            SetWindowLongW(hwnd, GWL_EXSTYLE, next);
        }
    }
}

fn register_tray_icon(hwnd: HWND, tooltip: &str) {
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_UID,
        uFlags: NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: WM_TRAY_ICON,
        ..Default::default()
    };
    let wide: Vec<u16> = tooltip.encode_utf16().take(127).collect();
    nid.szTip[..wide.len()].copy_from_slice(&wide);
    unsafe {
        let _ = Shell_NotifyIconW(NIM_ADD, &nid);
    }
}

fn remove_tray_icon(hwnd: HWND) {
    let nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_UID,
        ..Default::default()
    };
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

struct EditorWindowCtx {
    state: EditorPilotState,
    hud: HudPilotState,
    hud_hwnd: HWND,
    audio: Arc<Mutex<SharedAudioMixerState>>,
    gpu: ZeroCopyGpuPipeline,
    presenter: DirectCompositionPresenter,
}

pub struct Win32PilotSession {
    pub editor_hwnd: HWND,
    pub hud_hwnd: HWND,
    ctx: Box<EditorWindowCtx>,
}

impl Win32PilotSession {
    pub fn create(
        state: EditorPilotState,
        audio: Arc<Mutex<SharedAudioMixerState>>,
        width: u32,
        height: u32,
        start_hud_only: bool,
    ) -> Result<Self> {
        let hinstance = unsafe { GetModuleHandleW(None)? };
        let editor_cls = w!("OpenScreenNativeEditorPilot");
        let hud_cls = w!("OpenScreenNativeHudPilot");
        let default_icon = unsafe { LoadIconW(None, IDI_APPLICATION).unwrap_or_default() };

        unsafe {
            let wc_ed = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(editor_wnd_proc),
                hInstance: hinstance.into(),
                hIcon: default_icon,
                lpszClassName: editor_cls,
                ..Default::default()
            };
            RegisterClassExW(&wc_ed);

            let wc_hud = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(hud_wnd_proc),
                hInstance: hinstance.into(),
                lpszClassName: hud_cls,
                ..Default::default()
            };
            RegisterClassExW(&wc_hud);
        }

        let editor_hwnd = unsafe {
            CreateWindowExW(
                Default::default(),
                editor_cls,
                w!("OpenScreen Native (DirectComposition)"),
                WS_OVERLAPPEDWINDOW,
                80,
                60,
                width as i32,
                height as i32,
                None,
                None,
                hinstance,
                None,
            )?
        };

        let hud = HudPilotState::bottom_centered(width as f32, height as f32, true);
        let hud_hwnd = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                hud_cls,
                w!("OpenScreen HUD"),
                WS_POPUP,
                hud.bounds.x as i32,
                hud.bounds.y as i32,
                hud.bounds.width as i32,
                hud.bounds.height as i32,
                None,
                None,
                hinstance,
                None,
            )?
        };
        let _ = apply_hud_content_protection(hud_hwnd, hud.content_protection_enabled);

        let gpu = ZeroCopyGpuPipeline::new()?;
        let presenter = gpu.attach_hwnd(editor_hwnd, width, height)?;
        let ctx = Box::new(EditorWindowCtx {
            state,
            hud,
            hud_hwnd,
            audio,
            gpu,
            presenter,
        });

        unsafe {
            SetWindowLongPtrW(
                editor_hwnd,
                GWLP_USERDATA,
                (&*ctx as *const EditorWindowCtx) as isize,
            );
            // Ctrl+Shift+O global hotkey matching AGENTS.md
            let _ = RegisterHotKey(editor_hwnd, HOTKEY_TOGGLE_ID, MOD_CONTROL | MOD_SHIFT, 0x4F);
            register_tray_icon(editor_hwnd, "OpenScreen Native");
            if start_hud_only {
                let _ = ShowWindow(hud_hwnd, SW_SHOW);
            } else {
                let _ = ShowWindow(editor_hwnd, SW_SHOW);
            }
        }

        Ok(Self {
            editor_hwnd,
            hud_hwnd,
            ctx,
        })
    }

    pub fn pump_once(&mut self) -> Result<bool> {
        let mut msg = MSG::default();
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    return Ok(false);
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        // Poll OS cursor for click-through HUD lift & sync playback clock from audio state.
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt) }.is_ok() {
            let interactive = self.ctx.hud.hit_test_interactive(pt.x as f32, pt.y as f32);
            set_hud_click_through(self.hud_hwnd, !interactive);
        }
        if let Ok(guard) = self.ctx.audio.lock() {
            self.ctx.state.timeline_sec = guard.clock.timeline_sec;
            self.ctx.state.playing = guard.clock.playing;
        }

        let _ = self
            .ctx
            .gpu
            .render_to_presenter(&self.ctx.presenter, &self.ctx.state)?;
        Ok(true)
    }

    pub fn run_event_loop(&mut self) -> Result<()> {
        while self.pump_once()? {
            std::thread::sleep(std::time::Duration::from_millis(16));
        }
        Ok(())
    }
}

impl Drop for Win32PilotSession {
    fn drop(&mut self) {
        unsafe {
            let _ = UnregisterHotKey(self.editor_hwnd, HOTKEY_TOGGLE_ID);
            remove_tray_icon(self.editor_hwnd);
        }
    }
}

unsafe extern "system" fn editor_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut EditorWindowCtx;

    if !ptr.is_null() {
        let ctx = unsafe { &mut *ptr };
        match msg {
            WM_GETOBJECT => {
                if let Some(res) = handle_wm_getobject(hwnd, wparam, lparam, &ctx.state.doc.project.title) {
                    return res;
                }
            }
            WM_HOTKEY if wparam.0 as i32 == HOTKEY_TOGGLE_ID => {
                unsafe {
                    let _ = ShowWindow(hwnd, SW_SHOW);
                    let _ = SetForegroundWindow(hwnd);
                }
                return LRESULT(0);
            }
            WM_TRAY_ICON => {
                let ev = (lparam.0 & 0xffff) as u32;
                if ev == WM_LBUTTONDOWN || ev == WM_LBUTTONDBLCLK {
                    unsafe {
                        let _ = ShowWindow(hwnd, SW_SHOW);
                        let _ = SetForegroundWindow(hwnd);
                    }
                } else if ev == WM_RBUTTONUP {
                    let _ = unsafe { ShowWindow(ctx.hud_hwnd, SW_HIDE) };
                }
                return LRESULT(0);
            }
            WM_IME_STARTCOMPOSITION => {
                ctx.state.ime.start_composition();
                return LRESULT(0);
            }
            WM_IME_COMPOSITION => {
                let himc = unsafe { ImmGetContext(hwnd) };
                if !himc.0.is_null() {
                    let flags = lparam.0 as u32;
                    if (flags & GCS_COMPSTR.0) != 0 {
                        let comp = read_imm_wide_string(himc, GCS_COMPSTR.0);
                        let cursor =
                            unsafe { ImmGetCompositionStringW(himc, GCS_CURSORPOS, None, 0) }
                                .max(0) as usize;
                        ctx.state.ime.update_composition(&comp, cursor);
                    }
                    if (flags & GCS_RESULTSTR.0) != 0 {
                        let committed = read_imm_wide_string(himc, GCS_RESULTSTR.0);
                        ctx.state.ime.commit_result(&committed);
                    }
                    unsafe {
                        let _ = ImmReleaseContext(hwnd, himc);
                    }
                }
                return LRESULT(0);
            }
            WM_IME_ENDCOMPOSITION => {
                ctx.state.ime.end_composition();
                return LRESULT(0);
            }
            WM_CHAR => {
                if let Some(ch) = char::from_u32(wparam.0 as u32) {
                    ctx.state.ime.push_char(ch);
                }
                return LRESULT(0);
            }
            WM_KEYDOWN => {
                let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
                let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
                if ctrl && wparam.0 == 0x5A /* 'Z' */ {
                    if shift {
                        let _ = ctx.state.redo();
                    } else {
                        let _ = ctx.state.undo();
                    }
                    return LRESULT(0);
                } else if ctrl && wparam.0 == 0x59 /* 'Y' */ {
                    let _ = ctx.state.redo();
                    return LRESULT(0);
                }
            }
            WM_LBUTTONDOWN => {
                let x = (lparam.0 & 0xffff) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xffff) as i16 as f32;
                let layout = compute_editor_layout(
                    &ctx.state,
                    ctx.presenter.width as f32,
                    ctx.presenter.height as f32,
                );
                if let Some(hit) = hit_test_editor_ui(&ctx.state, &layout, x, y) {
                    match hit {
                        UiControlHit::SetMode(m) => ctx.state.mode = m,
                        UiControlHit::ToggleTheme => {
                            ctx.state.theme = match ctx.state.theme {
                                ThemeMode::Dark => ThemeMode::Light,
                                ThemeMode::Light => ThemeMode::Dark,
                            };
                        }
                        UiControlHit::CycleLocale => {
                            let idx = SUPPORTED_LOCALES
                                .iter()
                                .position(|&l| l == ctx.state.locale)
                                .unwrap_or(0);
                            ctx.state.locale =
                                SUPPORTED_LOCALES[(idx + 1) % SUPPORTED_LOCALES.len()].to_string();
                        }
                        UiControlHit::OpenDialog(dlg) => ctx.state.dialog = dlg,
                        UiControlHit::SelectFacet(f) => ctx.state.facet = f,
                        UiControlHit::SendChat => {
                            let prompt = ctx.state.ime.display_text();
                            if !prompt.trim().is_empty() {
                                ctx.state.ime.committed.clear();
                                let env_keys = get_provider_definition(&ctx.state.provider_id)
                                    .map(|d| d.env_keys)
                                    .unwrap_or(&[]);
                                let vault = open_native_vault();
                                let api_key = resolve_provider_api_key(
                                    vault.as_ref(),
                                    &ctx.state.provider_id,
                                    env_keys,
                                )
                                .ok()
                                .and_then(|(s, _)| s)
                                .unwrap_or_default();

                                if api_key.is_empty() {
                                    ctx.state.chat_messages.push(format!("User: {prompt}"));
                                    ctx.state.chat_messages.push(format!(
                                        "Assistant: No API key found in Windows Credential Manager for `{}`.",
                                        ctx.state.provider_id
                                    ));
                                } else if let Ok(cfg) = HttpsTransportConfig::for_provider(
                                    &ctx.state.provider_id,
                                    api_key,
                                    None,
                                ) {
                                    let mut transport = HttpsSseTransport::new(cfg);
                                    if let Err(err) =
                                        ctx.state.trigger_chat_turn(&prompt, &mut transport)
                                    {
                                        ctx.state
                                            .chat_messages
                                            .push(format!("Assistant error: {err:#}"));
                                    }
                                }
                            }
                        }
                        UiControlHit::PlayPause => {
                            ctx.state.playing = !ctx.state.playing;
                            if let Ok(mut g) = ctx.audio.lock() {
                                g.clock.playing = ctx.state.playing;
                            }
                        }
                        UiControlHit::MuteToggle => {
                            ctx.state.mute_recording = !ctx.state.mute_recording;
                            if let Ok(mut g) = ctx.audio.lock() {
                                g.clock.mute_recording = ctx.state.mute_recording;
                            }
                        }
                        UiControlHit::ScrubToSec(sec) => {
                            ctx.state.timeline_sec = sec;
                            if let Ok(mut g) = ctx.audio.lock() {
                                g.clock.seek(sec, &ctx.state.doc);
                            }
                        }
                        UiControlHit::TimelinePill { id, .. } | UiControlHit::Overlay(id) => {
                            ctx.state.selected_id = Some(id);
                        }
                    }
                }
                return LRESULT(0);
            }
            WM_PAINT => {
                let _ = ctx.gpu.render_to_presenter(&ctx.presenter, &ctx.state);
            }
            WM_DESTROY => {
                remove_tray_icon(hwnd);
                unsafe { PostQuitMessage(0) };
                return LRESULT(0);
            }
            _ => {}
        }
    }

    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

unsafe extern "system" fn hud_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_DESTROY {
        unsafe { PostQuitMessage(0) };
        return LRESULT(0);
    }
    let _ = PCWSTR::null();
    let _ = std::ptr::null::<c_void>();
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn read_imm_wide_string(himc: windows::Win32::UI::Input::Ime::HIMC, flag_val: u32) -> String {
    let flag = windows::Win32::UI::Input::Ime::IME_COMPOSITION_STRING(flag_val);
    let byte_len = unsafe { ImmGetCompositionStringW(himc, flag, None, 0) };
    if byte_len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; (byte_len as usize) / 2];
    unsafe {
        ImmGetCompositionStringW(
            himc,
            flag,
            Some(buf.as_mut_ptr() as *mut c_void),
            byte_len as u32,
        );
    }
    String::from_utf16_lossy(&buf)
}
