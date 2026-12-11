//! Win32 Editor window + Click-Through HUD window (`#[cfg(windows)]`).
//!
//! Handles:
//! - `SetWindowDisplayAffinity(..., WDA_EXCLUDEFROMCAPTURE)` for HUD capture exclusion
//!   (respecting `OPENSCREEN_DISABLE_CONTENT_PROTECTION=1`)
//! - Dynamic click-through toggle via `WS_EX_TRANSPARENT`
//! - IME composition events (`WM_IME_STARTCOMPOSITION`, `WM_IME_COMPOSITION`, `WM_CHAR`)
//! - DirectComposition zero-copy attachment via [`ZeroCopyGpuPipeline`]

use std::ffi::c_void;

use anyhow::Result;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::Ime::{
    ImmGetCompositionStringW, ImmGetContext, ImmReleaseContext, GCS_COMPSTR, GCS_CURSORPOS,
    GCS_RESULTSTR,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetWindowLongPtrW, GetWindowLongW,
    PeekMessageW, PostQuitMessage, RegisterClassExW, SetWindowDisplayAffinity, SetWindowLongPtrW,
    SetWindowLongW, ShowWindow, TranslateMessage, CS_HREDRAW, CS_VREDRAW, GWL_EXSTYLE,
    GWLP_USERDATA, MSG, PM_REMOVE, SW_SHOW, WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WM_CHAR,
    WM_DESTROY, WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION, WM_IME_STARTCOMPOSITION,
    WM_LBUTTONDOWN, WM_PAINT, WM_QUIT, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_OVERLAPPEDWINDOW, WS_POPUP,
};

use crate::ui_model::{
    compute_editor_layout, hit_test_editor_ui, EditorPilotState, HudPilotState, UiControlHit,
};
use crate::win_gpu::{DirectCompositionPresenter, ZeroCopyGpuPipeline};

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
/// buttons accept OS cursor hits (`SetIgnoreMouseEvents` parity).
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

struct EditorWindowCtx {
    state: EditorPilotState,
    gpu: ZeroCopyGpuPipeline,
    presenter: DirectCompositionPresenter,
}

pub struct Win32PilotSession {
    pub editor_hwnd: HWND,
    pub hud_hwnd: HWND,
    ctx: Box<EditorWindowCtx>,
}

impl Win32PilotSession {
    pub fn create(state: EditorPilotState, width: u32, height: u32) -> Result<Self> {
        let hinstance = unsafe { GetModuleHandleW(None)? };
        let editor_cls = w!("OpenScreenNativeEditorPilot");
        let hud_cls = w!("OpenScreenNativeHudPilot");

        unsafe {
            let wc_ed = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(editor_wnd_proc),
                hInstance: hinstance.into(),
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
                w!("OpenScreen Native Pilot"),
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
            gpu,
            presenter,
        });
        unsafe {
            SetWindowLongPtrW(
                editor_hwnd,
                GWLP_USERDATA,
                (&*ctx as *const EditorWindowCtx) as isize,
            );
            let _ = ShowWindow(editor_hwnd, SW_SHOW);
        }

        Ok(Self {
            editor_hwnd,
            hud_hwnd,
            ctx,
        })
    }

    pub fn pump_once(&self) -> Result<bool> {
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
        let _ = self
            .ctx
            .gpu
            .render_to_presenter(&self.ctx.presenter, &self.ctx.state)?;
        Ok(true)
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
                        let cursor = unsafe {
                            ImmGetCompositionStringW(himc, GCS_CURSORPOS, None, 0)
                        }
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
                        UiControlHit::PlayPause => ctx.state.playing = !ctx.state.playing,
                        UiControlHit::MuteToggle => {
                            ctx.state.mute_recording = !ctx.state.mute_recording
                        }
                        UiControlHit::ScrubToSec(sec) => ctx.state.timeline_sec = sec,
                        UiControlHit::TimelinePill { id, .. }
                        | UiControlHit::Overlay(id) => ctx.state.selected_id = Some(id),
                    }
                }
                return LRESULT(0);
            }
            WM_PAINT => {
                let _ = ctx.gpu.render_to_presenter(&ctx.presenter, &ctx.state);
            }
            WM_DESTROY => {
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

fn read_imm_wide_string(
    himc: windows::Win32::UI::Input::Ime::HIMC,
    flag_val: u32,
) -> String {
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
