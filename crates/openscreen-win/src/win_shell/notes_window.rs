//! Floating Win32 Speaker Notes window with formatting & teleprompter toolbar (`notes.toolbar`,
//! `notes.teleprompter_scroll`).
//!
//! Uses `MSFTEDIT.DLL` (`RICHEDIT50W`) for native bold/italic/bullet formatting and pixel-exact
//! `EM_SETSCROLLPOS` smooth auto-scrolling, falling back cleanly to a standard Win32 `EDIT`
//! control if `Msftedit.dll` is unavailable. Mirror mode renders a horizontally flipped GDI
//! presentation viewport (`SetWorldTransform` with `eM11 = -1.0`).

use std::ffi::c_void;
use std::path::PathBuf;
use std::time::Instant;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreatePen, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint,
    FillRect, IntersectClipRect, InvalidateRect, ModifyWorldTransform, RestoreDC, RoundRect,
    SaveDC, SelectObject, SetBkColor, SetBkMode, SetGraphicsMode, SetTextColor, SetWorldTransform,
    CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, DT_CALCRECT,
    DT_CENTER, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DT_WORDBREAK, FF_DONTCARE,
    FW_BOLD, FW_NORMAL, FW_SEMIBOLD, GM_ADVANCED, HBRUSH, HDC, HFONT, HGDIOBJ, MWT_IDENTITY,
    OUT_DEFAULT_PRECIS, PAINTSTRUCT, PS_SOLID, TRANSPARENT, XFORM,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, LoadLibraryW};
use windows::Win32::UI::Controls::{
    SetWindowTheme, DRAWITEMSTRUCT, ODS_DISABLED, ODS_SELECTED,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, IsWindowEnabled, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetClientRect, GetDlgCtrlID, GetDlgItem, GetScrollInfo,
    GetWindowLongPtrW, GetWindowTextLengthW, GetWindowTextW, IsWindowVisible, KillTimer,
    MoveWindow, PostMessageW, RegisterClassExW, SendMessageW, SetForegroundWindow, SetTimer,
    SetWindowLongPtrW, SetWindowTextW, ShowWindow, CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA, HMENU,
    HTCLIENT, MINMAXINFO, SB_VERT, SCROLLINFO, SIF_PAGE, SIF_POS, SIF_RANGE, SW_HIDE, SW_SHOW,
    WINDOW_STYLE, WM_APP, WM_CLOSE, WM_COMMAND, WM_CTLCOLOREDIT, WM_CTLCOLORSTATIC, WM_DRAWITEM,
    WM_GETMINMAXINFO, WM_LBUTTONDOWN, WM_MOUSEWHEEL, WM_NCDESTROY, WM_PAINT, WM_SETCURSOR,
    WM_SETFONT, WM_SIZE, WM_TIMER, WM_USER, WNDCLASSEXW, WS_CAPTION, WS_CHILD, WS_EX_TOPMOST,
    WS_POPUP, WS_SYSMENU, WS_THICKFRAME, WS_VISIBLE,
};

use super::{
    apply_dwm_theme, apply_hud_content_protection, apply_window_app_icons, notes_file_path,
    EditorWindowCtx,
};
use crate::notes_teleprompter::{
    apply_plain_text_format, compute_notes_toolbar_layout, NotesRect, NotesTeleprompterState,
    NotesToolbarLayout, PlainFormatKind, TeleprompterTickOutcome, TogglePlayOutcome, ID_BTN_BOLD,
    ID_BTN_BULLET, ID_BTN_CLEAR, ID_BTN_FONT_DEC, ID_BTN_FONT_INC, ID_BTN_ITALIC, ID_BTN_MIRROR,
    ID_BTN_PLAY_PAUSE, ID_BTN_RESET, ID_BTN_SPEED_DEC, ID_BTN_SPEED_INC, ID_LBL_FONT,
    ID_LBL_SPEED, ID_NOTES_EDIT, MAX_NOTES_FONT_SIZE, MAX_TELEPROMPTER_SPEED, MIN_NOTES_FONT_SIZE,
    MIN_TELEPROMPTER_SPEED, NOTES_WINDOW_DEFAULT_H, NOTES_WINDOW_DEFAULT_W, NOTES_WINDOW_MIN_H,
    NOTES_WINDOW_MIN_W,
};
use crate::theme::ThemeMode;

pub(super) const WM_NOTES_SYNC_THEME: u32 = WM_APP + 61;
const WM_NOTES_PAUSE: u32 = WM_APP + 62;
pub(super) const WM_NOTES_WINDOW_CLOSED: u32 = WM_APP + 63;

const NOTES_TIMER_ID: usize = 0x4E4F_5445;
const NOTES_TIMER_INTERVAL_MS: u32 = 16; // ~60 Hz smooth scroll

// Win32 Button / Static / Edit / RichEdit message constants.
const BS_OWNERDRAW: u32 = 0x0000_000B;
const SS_CENTER: u32 = 0x0000_0001;
const SS_CENTERIMAGE: u32 = 0x0000_0200;
const WS_VSCROLL_BIT: u32 = 0x0020_0000;
const ES_MULTILINE: u32 = 0x0004;
const ES_AUTOVSCROLL: u32 = 0x0040;
const ES_WANTRETURN: u32 = 0x1000;
const BN_CLICKED: u16 = 0;
const EN_CHANGE: u16 = 0x0300;
const ENM_CHANGE: usize = 0x0000_0001;

const EM_GETSEL: u32 = 0x00B0;
const EM_SETSEL: u32 = 0x00B1;
const EM_LINESCROLL: u32 = 0x00B6;
const EM_GETFIRSTVISIBLELINE: u32 = 0x00CE;
const EM_SETREADONLY: u32 = 0x00CF;

const EM_GETCHARFORMAT: u32 = WM_USER + 58;
const EM_GETPARAFORMAT: u32 = WM_USER + 61;
const EM_SETBKGNDCOLOR: u32 = WM_USER + 67;
const EM_SETCHARFORMAT: u32 = WM_USER + 68;
const EM_SETEVENTMASK: u32 = WM_USER + 69;
const EM_SETPARAFORMAT: u32 = WM_USER + 71;
const EM_GETSCROLLPOS: u32 = WM_USER + 221;
const EM_SETSCROLLPOS: u32 = WM_USER + 222;

const SCF_SELECTION: usize = 0x0001;
const SCF_ALL: usize = 0x0004;

const CFM_BOLD: u32 = 0x0000_0001;
const CFM_ITALIC: u32 = 0x0000_0002;
const CFM_FACE: u32 = 0x2000_0000;
const CFM_COLOR: u32 = 0x4000_0000;
const CFM_SIZE: u32 = 0x8000_0000;
const CFE_BOLD: u32 = 0x0001;
const CFE_ITALIC: u32 = 0x0002;

const PFM_NUMBERING: u32 = 0x0000_0020;
const PFN_BULLET: u16 = 0x0001;

#[repr(C)]
struct CharFormatW {
    cb_size: u32,
    dw_mask: u32,
    dw_effects: u32,
    y_height: i32,
    y_offset: i32,
    cr_text_color: u32,
    b_char_set: u8,
    b_pitch_and_family: u8,
    sz_face_name: [u16; 32],
}

impl Default for CharFormatW {
    fn default() -> Self {
        Self {
            cb_size: std::mem::size_of::<Self>() as u32,
            dw_mask: 0,
            dw_effects: 0,
            y_height: 0,
            y_offset: 0,
            cr_text_color: 0,
            b_char_set: 0,
            b_pitch_and_family: 0,
            sz_face_name: [0; 32],
        }
    }
}

#[repr(C)]
struct ParaFormat {
    cb_size: u32,
    dw_mask: u32,
    w_numbering: u16,
    w_effects: u16,
    dx_start_indent: i32,
    dx_right_indent: i32,
    dx_offset: i32,
    w_alignment: u16,
    c_tab_count: i16,
    rgx_tabs: [i32; 32],
}

impl Default for ParaFormat {
    fn default() -> Self {
        Self {
            cb_size: std::mem::size_of::<Self>() as u32,
            dw_mask: 0,
            w_numbering: 0,
            w_effects: 0,
            dx_start_indent: 0,
            dx_right_indent: 0,
            dx_offset: 0,
            w_alignment: 0,
            c_tab_count: 0,
            rgx_tabs: [0; 32],
        }
    }
}

#[derive(Clone, Copy)]
struct NotesPalette {
    bg: u32,
    toolbar_bg: u32,
    btn_bg: u32,
    btn_pressed: u32,
    btn_border: u32,
    active_bg: u32,
    active_fg: u32,
    fg: u32,
    muted: u32,
    danger_fg: u32,
}

impl NotesPalette {
    const fn for_theme(theme: ThemeMode) -> Self {
        // Win32 COLORREF is 0x00BBGGRR.
        match theme {
            ThemeMode::Dark => Self {
                bg: 0x001c_1714,          // #14171c
                toolbar_bg: 0x0024_1e1a,  // #1a1e24
                btn_bg: 0x0032_2924,      // #242932
                btn_pressed: 0x0041_362e, // #2e3641
                btn_border: 0x0048_3d35,  // #353d48
                active_bg: 0x0065_9c00,   // #009c65 (BGR)
                active_fg: 0x000d_0908,   // #08090d
                fg: 0x00ef_e9e6,          // #e6e9ef
                muted: 0x00a8_9e94,       // #949ea8
                danger_fg: 0x0071_71f8,   // #f87171
            },
            ThemeMode::Light => Self {
                bg: 0x00fc_faf8,          // #f8fafc
                toolbar_bg: 0x00f3_eff0,  // #f0eff3
                btn_bg: 0x00ff_ffff,      // #ffffff
                btn_pressed: 0x00e8_e2dc, // #dce2e8
                btn_border: 0x00dd_d3c9,  // #c9d3dd
                active_bg: 0x0065_9c00,   // #009c65 (BGR)
                active_fg: 0x000d_0908,   // #08090d
                fg: 0x002a_170f,          // #0f172a
                muted: 0x0074_6455,       // #556474
                danger_fg: 0x0026_26dc,   // #dc2626
            },
        }
    }
}

struct NotesWindowState {
    editor_hwnd: HWND,
    edit_hwnd: HWND,
    is_richedit: bool,
    settings_dir: PathBuf,
    theme: ThemeMode,
    teleprompter: NotesTeleprompterState,
    layout: NotesToolbarLayout,
    bg_brush: HBRUSH,
    toolbar_brush: HBRUSH,
    ui_font: HFONT,
    ui_bold_font: HFONT,
    ui_italic_font: HFONT,
    edit_font: HFONT,
    last_tick: Instant,
    plain_scroll_line: i32,
}

impl NotesWindowState {
    fn palette(&self) -> NotesPalette {
        NotesPalette::for_theme(self.theme)
    }

    unsafe fn rebuild_brushes(&mut self) {
        if !self.bg_brush.is_invalid() {
            let _ = DeleteObject(self.bg_brush);
        }
        if !self.toolbar_brush.is_invalid() {
            let _ = DeleteObject(self.toolbar_brush);
        }
        let pal = self.palette();
        self.bg_brush = CreateSolidBrush(COLORREF(pal.bg));
        self.toolbar_brush = CreateSolidBrush(COLORREF(pal.toolbar_bg));
    }

    unsafe fn rebuild_edit_font(&mut self) {
        if !self.edit_font.is_invalid() {
            let _ = DeleteObject(self.edit_font);
        }
        self.edit_font = make_font(self.teleprompter.font_size_px, FW_NORMAL.0 as i32);
    }

    unsafe fn apply_edit_theme_and_font(&self) {
        let pal = self.palette();
        if self.is_richedit {
            let _ = SendMessageW(
                self.edit_hwnd,
                EM_SETBKGNDCOLOR,
                WPARAM(0),
                LPARAM(pal.bg as isize),
            );
            let mut cf = CharFormatW {
                dw_mask: CFM_COLOR | CFM_SIZE | CFM_FACE,
                y_height: self.teleprompter.font_size_px * 15,
                cr_text_color: pal.fg,
                ..Default::default()
            };
            let face: Vec<u16> = "Segoe UI".encode_utf16().collect();
            for (dst, &src) in cf.sz_face_name.iter_mut().zip(face.iter()) {
                *dst = src;
            }
            let _ = SendMessageW(
                self.edit_hwnd,
                EM_SETCHARFORMAT,
                WPARAM(SCF_ALL),
                LPARAM(&mut cf as *mut CharFormatW as isize),
            );
        } else {
            let _ = SendMessageW(
                self.edit_hwnd,
                WM_SETFONT,
                WPARAM(self.edit_font.0 as usize),
                LPARAM(1),
            );
        }
        let theme_name = if self.theme == ThemeMode::Dark {
            w!("DarkMode_Explorer")
        } else {
            w!("Explorer")
        };
        let _ = SetWindowTheme(self.edit_hwnd, theme_name, PCWSTR::null());
    }

    unsafe fn apply_font_size_only(&self) {
        if self.is_richedit {
            let mut cf = CharFormatW {
                dw_mask: CFM_SIZE,
                y_height: self.teleprompter.font_size_px * 15,
                ..Default::default()
            };
            let _ = SendMessageW(
                self.edit_hwnd,
                EM_SETCHARFORMAT,
                WPARAM(SCF_ALL),
                LPARAM(&mut cf as *mut CharFormatW as isize),
            );
        } else {
            let _ = SendMessageW(
                self.edit_hwnd,
                WM_SETFONT,
                WPARAM(self.edit_font.0 as usize),
                LPARAM(1),
            );
        }
    }

    unsafe fn read_text(&self) -> String {
        let len = GetWindowTextLengthW(self.edit_hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; (len as usize) + 1];
        let copied = GetWindowTextW(self.edit_hwnd, &mut buf);
        String::from_utf16_lossy(&buf[..copied.max(0) as usize])
    }

    unsafe fn save_text(&self) {
        let text = self.read_text();
        if let Err(err) = std::fs::create_dir_all(&self.settings_dir) {
            eprintln!("[win_shell] create settings dir for notes failed: {err}");
        }
        if let Err(err) = std::fs::write(notes_file_path(&self.settings_dir), text) {
            eprintln!("[win_shell] write notes.txt failed: {err}");
        }
    }

    unsafe fn query_scroll_metrics(&self, hwnd: HWND) -> (f64, f64) {
        if self.teleprompter.mirrored {
            let max_s = self.measure_mirrored_max_scroll(hwnd);
            return (self.teleprompter.scroll_pos_px.clamp(0.0, max_s), max_s);
        }
        let mut si = SCROLLINFO {
            cbSize: std::mem::size_of::<SCROLLINFO>() as u32,
            fMask: SIF_RANGE | SIF_PAGE | SIF_POS,
            ..Default::default()
        };
        let has_si = GetScrollInfo(self.edit_hwnd, SB_VERT, &mut si).is_ok();
        if self.is_richedit {
            let mut pt = POINT::default();
            let _ = SendMessageW(
                self.edit_hwnd,
                EM_GETSCROLLPOS,
                WPARAM(0),
                LPARAM(&mut pt as *mut POINT as isize),
            );
            let max_s = if has_si {
                if si.nPage > 0 {
                    (si.nMax - (si.nPage as i32) + 1).max(0) as f64
                } else {
                    (si.nMax - si.nMin).max(0) as f64
                }
            } else {
                0.0
            };
            (f64::from(pt.y.max(0)), max_s)
        } else {
            let line_h = f64::from((self.teleprompter.font_size_px + 4).max(12));
            let first_line =
                SendMessageW(self.edit_hwnd, EM_GETFIRSTVISIBLELINE, WPARAM(0), LPARAM(0)).0
                    as i32;
            let max_lines = if has_si {
                if si.nPage > 0 {
                    (si.nMax - (si.nPage as i32) + 1).max(0)
                } else {
                    (si.nMax - si.nMin).max(0)
                }
            } else {
                0
            };
            (f64::from(first_line.max(0)) * line_h, f64::from(max_lines) * line_h)
        }
    }

    unsafe fn apply_scroll_px(&mut self, hwnd: HWND, target_px: f64) {
        let clamped = target_px.max(0.0);
        if self.teleprompter.mirrored {
            let rc = to_win_rect(self.layout.edit_rect);
            let _ = InvalidateRect(hwnd, Some(&rc), true);
            return;
        }
        if self.is_richedit {
            let mut pt = POINT {
                x: 0,
                y: clamped.round() as i32,
            };
            let _ = SendMessageW(
                self.edit_hwnd,
                EM_SETSCROLLPOS,
                WPARAM(0),
                LPARAM(&mut pt as *mut POINT as isize),
            );
        } else {
            let line_h = f64::from((self.teleprompter.font_size_px + 4).max(12));
            let target_line = (clamped / line_h).floor() as i32;
            let cur_line =
                SendMessageW(self.edit_hwnd, EM_GETFIRSTVISIBLELINE, WPARAM(0), LPARAM(0)).0
                    as i32;
            let delta = target_line - cur_line;
            if delta != 0 {
                let _ = SendMessageW(
                    self.edit_hwnd,
                    EM_LINESCROLL,
                    WPARAM(0),
                    LPARAM(delta as isize),
                );
            }
            self.plain_scroll_line = target_line;
        }
    }

    unsafe fn measure_mirrored_max_scroll(&self, hwnd: HWND) -> f64 {
        let text = self.read_text();
        if text.is_empty() {
            return 0.0;
        }
        let hdc = windows::Win32::Graphics::Gdi::GetDC(hwnd);
        if hdc.is_invalid() {
            return 0.0;
        }
        let prev = SelectObject(hdc, HGDIOBJ(self.edit_font.0));
        let mut calc = RECT {
            left: 0,
            top: 0,
            right: (self.layout.edit_rect.width - 16).max(32),
            bottom: 0,
        };
        let mut wide: Vec<u16> = text.encode_utf16().collect();
        let _ = DrawTextW(
            hdc,
            &mut wide,
            &mut calc,
            DT_CALCRECT | DT_WORDBREAK | DT_LEFT | DT_NOPREFIX,
        );
        let _ = SelectObject(hdc, prev);
        let _ = windows::Win32::Graphics::Gdi::ReleaseDC(hwnd, hdc);
        let content_h = (calc.bottom - calc.top + 24).max(0);
        let view_h = self.layout.edit_rect.height.max(1);
        f64::from((content_h - view_h).max(0))
    }

    unsafe fn sync_edit_lock_and_visibility(&self, hwnd: HWND) {
        let locked = self.teleprompter.editing_locked();
        let _ = SendMessageW(
            self.edit_hwnd,
            EM_SETREADONLY,
            WPARAM(usize::from(locked)),
            LPARAM(0),
        );
        let _ = ShowWindow(
            self.edit_hwnd,
            if self.teleprompter.mirrored { SW_HIDE } else { SW_SHOW },
        );
        // Disable formatting buttons while editing is locked, and disable min/max steppers.
        for id in [ID_BTN_BOLD, ID_BTN_ITALIC, ID_BTN_BULLET] {
            if let Ok(ch) = GetDlgItem(hwnd, i32::from(id)) {
                let _ = EnableWindow(ch, !locked);
            }
        }
        if let Ok(ch) = GetDlgItem(hwnd, i32::from(ID_BTN_FONT_DEC)) {
            let _ = EnableWindow(ch, self.teleprompter.font_size_px > MIN_NOTES_FONT_SIZE);
        }
        if let Ok(ch) = GetDlgItem(hwnd, i32::from(ID_BTN_FONT_INC)) {
            let _ = EnableWindow(ch, self.teleprompter.font_size_px < MAX_NOTES_FONT_SIZE);
        }
        if let Ok(ch) = GetDlgItem(hwnd, i32::from(ID_BTN_SPEED_DEC)) {
            let _ = EnableWindow(
                ch,
                self.teleprompter.speed_px_per_sec > MIN_TELEPROMPTER_SPEED + 0.01,
            );
        }
        if let Ok(ch) = GetDlgItem(hwnd, i32::from(ID_BTN_SPEED_INC)) {
            let _ = EnableWindow(
                ch,
                self.teleprompter.speed_px_per_sec < MAX_TELEPROMPTER_SPEED - 0.01,
            );
        }
    }

    unsafe fn refresh_toolbar_labels(&self, hwnd: HWND) {
        if let Ok(lbl) = GetDlgItem(hwnd, i32::from(ID_LBL_FONT)) {
            set_window_text_str(lbl, &self.teleprompter.font_size_label());
        }
        if let Ok(lbl) = GetDlgItem(hwnd, i32::from(ID_LBL_SPEED)) {
            set_window_text_str(lbl, &self.teleprompter.speed_label());
        }
        self.sync_edit_lock_and_visibility(hwnd);
        let _ = InvalidateRect(hwnd, None, true);
    }

    unsafe fn start_timer(&mut self, hwnd: HWND) {
        self.last_tick = Instant::now();
        let _ = SetTimer(hwnd, NOTES_TIMER_ID, NOTES_TIMER_INTERVAL_MS, None);
    }

    unsafe fn stop_timer(&mut self, hwnd: HWND) {
        let _ = KillTimer(hwnd, NOTES_TIMER_ID);
    }

    unsafe fn toggle_richedit_char_effect(&mut self, mask: u32, effect: u32) -> bool {
        let mut cf = CharFormatW {
            dw_mask: mask,
            ..Default::default()
        };
        let _ = SendMessageW(
            self.edit_hwnd,
            EM_GETCHARFORMAT,
            WPARAM(SCF_SELECTION),
            LPARAM(&mut cf as *mut CharFormatW as isize),
        );
        let next_on = (cf.dw_effects & effect) == 0;
        let mut next = CharFormatW {
            dw_mask: mask,
            dw_effects: if next_on { effect } else { 0 },
            ..Default::default()
        };
        let _ = SendMessageW(
            self.edit_hwnd,
            EM_SETCHARFORMAT,
            WPARAM(SCF_SELECTION),
            LPARAM(&mut next as *mut CharFormatW as isize),
        );
        next_on
    }

    unsafe fn toggle_richedit_bullet(&mut self) -> bool {
        let mut pf = ParaFormat {
            dw_mask: PFM_NUMBERING,
            ..Default::default()
        };
        let _ = SendMessageW(
            self.edit_hwnd,
            EM_GETPARAFORMAT,
            WPARAM(0),
            LPARAM(&mut pf as *mut ParaFormat as isize),
        );
        let next_on = pf.w_numbering != PFN_BULLET;
        let mut next = ParaFormat {
            dw_mask: PFM_NUMBERING,
            w_numbering: if next_on { PFN_BULLET } else { 0 },
            ..Default::default()
        };
        let _ = SendMessageW(
            self.edit_hwnd,
            EM_SETPARAFORMAT,
            WPARAM(0),
            LPARAM(&mut next as *mut ParaFormat as isize),
        );
        next_on
    }

    unsafe fn apply_plain_fallback(&mut self, kind: PlainFormatKind) {
        let mut sel_start: u32 = 0;
        let mut sel_end: u32 = 0;
        let _ = SendMessageW(
            self.edit_hwnd,
            EM_GETSEL,
            WPARAM(&mut sel_start as *mut u32 as usize),
            LPARAM(&mut sel_end as *mut u32 as isize),
        );
        let current = self.read_text();
        let (updated, new_s, new_e) =
            apply_plain_text_format(&current, sel_start as usize, sel_end as usize, kind);
        set_window_text_str(self.edit_hwnd, &updated);
        let _ = SendMessageW(
            self.edit_hwnd,
            EM_SETSEL,
            WPARAM(new_s),
            LPARAM(new_e as isize),
        );
    }

    unsafe fn paint_mirrored_viewport(&self, hdc: HDC) {
        let pal = self.palette();
        let rc = to_win_rect(self.layout.edit_rect);
        let _ = FillRect(hdc, &rc, self.bg_brush);

        let text = self.read_text();
        let display = if text.trim().is_empty() {
            "Speaker notes (mirrored preview)"
        } else {
            text.as_str()
        };

        let saved = SaveDC(hdc);
        let _ = IntersectClipRect(hdc, rc.left, rc.top, rc.right, rc.bottom);
        let _ = SetGraphicsMode(hdc, GM_ADVANCED);
        // Horizontal mirror around the center of the edit viewport.
        let xf = XFORM {
            eM11: -1.0,
            eM12: 0.0,
            eM21: 0.0,
            eM22: 1.0,
            eDx: (rc.left + rc.right) as f32,
            eDy: 0.0,
        };
        let _ = SetWorldTransform(hdc, &xf);
        let _ = SetBkMode(hdc, TRANSPARENT);
        SetTextColor(
            hdc,
            COLORREF(if text.trim().is_empty() { pal.muted } else { pal.fg }),
        );
        let prev_font = SelectObject(hdc, HGDIOBJ(self.edit_font.0));
        let scroll_i = self.teleprompter.scroll_pos_px.round() as i32;
        let mut text_rc = RECT {
            left: rc.left + 8,
            top: rc.top + 8 - scroll_i,
            right: rc.right - 8,
            bottom: rc.bottom + 100_000,
        };
        let mut wide: Vec<u16> = display.encode_utf16().collect();
        let _ = DrawTextW(
            hdc,
            &mut wide,
            &mut text_rc,
            DT_WORDBREAK | DT_LEFT | DT_NOPREFIX,
        );
        let _ = SelectObject(hdc, prev_font);
        let _ = ModifyWorldTransform(hdc, None, MWT_IDENTITY);
        let _ = RestoreDC(hdc, saved);
    }

    unsafe fn draw_owner_button(&self, dis: &DRAWITEMSTRUCT) {
        let pal = self.palette();
        let id = dis.CtlID as u16;
        let pressed = (dis.itemState.0 & ODS_SELECTED.0) != 0;
        let disabled = (dis.itemState.0 & ODS_DISABLED.0) != 0;
        let active = match id {
            ID_BTN_BOLD => self.teleprompter.bold_active,
            ID_BTN_ITALIC => self.teleprompter.italic_active,
            ID_BTN_BULLET => self.teleprompter.bullet_active,
            ID_BTN_PLAY_PAUSE => self.teleprompter.playing,
            ID_BTN_MIRROR => self.teleprompter.mirrored,
            _ => false,
        };
        let label = match id {
            ID_BTN_BOLD => "B",
            ID_BTN_ITALIC => "I",
            ID_BTN_BULLET => "•",
            ID_BTN_FONT_DEC => "A-",
            ID_BTN_FONT_INC => "A+",
            ID_BTN_CLEAR => "Clear",
            ID_BTN_PLAY_PAUSE => {
                if self.teleprompter.playing {
                    "Pause"
                } else {
                    "Play"
                }
            }
            ID_BTN_SPEED_DEC => "-",
            ID_BTN_SPEED_INC => "+",
            ID_BTN_MIRROR => {
                if self.teleprompter.mirrored {
                    "Mirror *"
                } else {
                    "Mirror"
                }
            }
            ID_BTN_RESET => "Top",
            _ => "",
        };

        let fill_col = if active {
            pal.active_bg
        } else if pressed {
            pal.btn_pressed
        } else {
            pal.btn_bg
        };
        let border_col = if active { pal.active_bg } else { pal.btn_border };
        let text_col = if disabled {
            pal.muted
        } else if active {
            pal.active_fg
        } else if id == ID_BTN_CLEAR {
            pal.danger_fg
        } else {
            pal.fg
        };

        let hdc = dis.hDC;
        let _ = FillRect(hdc, &dis.rcItem, self.toolbar_brush);
        let fill_brush = CreateSolidBrush(COLORREF(fill_col));
        let border_pen = CreatePen(PS_SOLID, 1, COLORREF(border_col));
        let prev_brush = SelectObject(hdc, HGDIOBJ(fill_brush.0));
        let prev_pen = SelectObject(hdc, HGDIOBJ(border_pen.0));
        let _ = RoundRect(
            hdc,
            dis.rcItem.left,
            dis.rcItem.top,
            dis.rcItem.right,
            dis.rcItem.bottom,
            8,
            8,
        );
        let _ = SelectObject(hdc, prev_brush);
        let _ = SelectObject(hdc, prev_pen);
        let _ = DeleteObject(fill_brush);
        let _ = DeleteObject(border_pen);

        let font = match id {
            ID_BTN_BOLD | ID_BTN_PLAY_PAUSE => self.ui_bold_font,
            ID_BTN_ITALIC => self.ui_italic_font,
            _ => self.ui_font,
        };
        let prev_font = SelectObject(hdc, HGDIOBJ(font.0));
        let _ = SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, COLORREF(text_col));
        let mut txt_rc = dis.rcItem;
        let mut wide: Vec<u16> = label.encode_utf16().collect();
        let _ = DrawTextW(
            hdc,
            &mut wide,
            &mut txt_rc,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        let _ = SelectObject(hdc, prev_font);
    }
}

impl Drop for NotesWindowState {
    fn drop(&mut self) {
        unsafe {
            if !self.bg_brush.is_invalid() {
                let _ = DeleteObject(self.bg_brush);
            }
            if !self.toolbar_brush.is_invalid() {
                let _ = DeleteObject(self.toolbar_brush);
            }
            if !self.ui_font.is_invalid() {
                let _ = DeleteObject(self.ui_font);
            }
            if !self.ui_bold_font.is_invalid() {
                let _ = DeleteObject(self.ui_bold_font);
            }
            if !self.ui_italic_font.is_invalid() {
                let _ = DeleteObject(self.ui_italic_font);
            }
            if !self.edit_font.is_invalid() {
                let _ = DeleteObject(self.edit_font);
            }
        }
    }
}

unsafe fn make_font(px: i32, weight: i32) -> HFONT {
    make_font_styled(px, weight, false)
}

unsafe fn make_font_styled(px: i32, weight: i32, italic: bool) -> HFONT {
    CreateFontW(
        -px.max(8),
        0,
        0,
        0,
        weight,
        u32::from(italic),
        0,
        0,
        DEFAULT_CHARSET.0 as u32,
        OUT_DEFAULT_PRECIS.0 as u32,
        CLIP_DEFAULT_PRECIS.0 as u32,
        CLEARTYPE_QUALITY.0 as u32,
        (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
        w!("Segoe UI"),
    )
}

fn to_win_rect(r: NotesRect) -> RECT {
    RECT {
        left: r.x,
        top: r.y,
        right: r.right(),
        bottom: r.bottom(),
    }
}

unsafe fn set_window_text_str(hwnd: HWND, text: &str) {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    wide.push(0);
    let _ = SetWindowTextW(hwnd, PCWSTR(wide.as_ptr()));
}

pub(super) fn sync_notes_window_theme(ctx: &EditorWindowCtx) {
    if let Some(nh) = ctx.notes_hwnd {
        unsafe {
            let _ = SendMessageW(
                nh,
                WM_NOTES_SYNC_THEME,
                WPARAM(usize::from(ctx.state.theme == ThemeMode::Dark)),
                LPARAM(0),
            );
        }
    }
}

pub(super) fn toggle_notes_window(editor_hwnd: HWND, ctx: &mut EditorWindowCtx) {
    if let Some(nh) = ctx.notes_hwnd {
        unsafe {
            if IsWindowVisible(nh).as_bool() {
                super::save_notes_window_text(ctx);
                let _ = SendMessageW(nh, WM_NOTES_PAUSE, WPARAM(0), LPARAM(0));
                let _ = ShowWindow(nh, SW_HIDE);
                ctx.state.notes_window_open = false;
            } else {
                sync_notes_window_theme(ctx);
                let _ = ShowWindow(nh, SW_SHOW);
                let _ = SetForegroundWindow(nh);
                ctx.state.notes_window_open = true;
            }
        }
        return;
    }

    let cls = w!("OpenScreenNativeNotes");
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(notes_wnd_proc),
            hInstance: hinst.into(),
            hIcon: ctx.app_icon_big,
            hIconSm: ctx.app_icon_small,
            hbrBackground: HBRUSH(std::ptr::null_mut()),
            lpszClassName: cls,
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc);
        let Ok(nh) = CreateWindowExW(
            WS_EX_TOPMOST,
            cls,
            w!("Speaker Notes"),
            WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME,
            120,
            120,
            NOTES_WINDOW_DEFAULT_W,
            NOTES_WINDOW_DEFAULT_H,
            None,
            None,
            hinst,
            None,
        ) else {
            return;
        };

        apply_dwm_theme(nh, ctx.state.theme);
        apply_window_app_icons(nh, ctx.app_icon_big, ctx.app_icon_small);
        let _ = apply_hud_content_protection(nh, ctx.hud.content_protection_enabled);

        let mut crc = RECT::default();
        let _ = GetClientRect(nh, &mut crc);
        let layout = compute_notes_toolbar_layout(crc.right - crc.left, crc.bottom - crc.top);

        let ui_font = make_font(12, FW_SEMIBOLD.0 as i32);
        let ui_bold_font = make_font(12, FW_BOLD.0 as i32);
        let ui_italic_font = make_font_styled(12, FW_SEMIBOLD.0 as i32, true);
        let teleprompter = NotesTeleprompterState::new();
        let edit_font = make_font(teleprompter.font_size_px, FW_NORMAL.0 as i32);

        // Create toolbar buttons (owner-drawn) and readout labels.
        for (id, rect) in layout.toolbar_controls() {
            let is_label = matches!(id, ID_LBL_FONT | ID_LBL_SPEED);
            let class_name = if is_label { w!("STATIC") } else { w!("BUTTON") };
            let style = if is_label {
                WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | SS_CENTER | SS_CENTERIMAGE)
            } else {
                WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | BS_OWNERDRAW)
            };
            if let Ok(ch) = CreateWindowExW(
                Default::default(),
                class_name,
                w!(""),
                style,
                rect.x,
                rect.y,
                rect.width,
                rect.height,
                nh,
                HMENU(id as usize as *mut c_void),
                hinst,
                None,
            ) {
                let _ = SendMessageW(ch, WM_SETFONT, WPARAM(ui_font.0 as usize), LPARAM(0));
            }
        }

        // Prefer RichEdit50W (`MSFTEDIT.DLL`) for rich Bold/Italic/Bullet & smooth pixel scroll,
        // falling back cleanly to standard `EDIT` if unavailable.
        let _ = LoadLibraryW(w!("Msftedit.dll"));
        let edit_style = WINDOW_STYLE(
            WS_CHILD.0
                | WS_VISIBLE.0
                | WS_VSCROLL_BIT
                | ES_MULTILINE
                | ES_AUTOVSCROLL
                | ES_WANTRETURN,
        );
        let (edit_hwnd, is_richedit) = match CreateWindowExW(
            Default::default(),
            w!("RICHEDIT50W"),
            w!(""),
            edit_style,
            layout.edit_rect.x,
            layout.edit_rect.y,
            layout.edit_rect.width,
            layout.edit_rect.height,
            nh,
            HMENU(ID_NOTES_EDIT as usize as *mut c_void),
            hinst,
            None,
        ) {
            Ok(eh) => {
                let _ = SendMessageW(eh, EM_SETEVENTMASK, WPARAM(0), LPARAM(ENM_CHANGE as isize));
                (eh, true)
            }
            Err(_) => {
                let Ok(eh) = CreateWindowExW(
                    Default::default(),
                    w!("EDIT"),
                    w!(""),
                    edit_style,
                    layout.edit_rect.x,
                    layout.edit_rect.y,
                    layout.edit_rect.width,
                    layout.edit_rect.height,
                    nh,
                    HMENU(ID_NOTES_EDIT as usize as *mut c_void),
                    hinst,
                    None,
                ) else {
                    let _ = DeleteObject(ui_font);
                    let _ = DeleteObject(ui_bold_font);
                    let _ = DeleteObject(ui_italic_font);
                    let _ = DeleteObject(edit_font);
                    return;
                };
                (eh, false)
            }
        };

        let pal = NotesPalette::for_theme(ctx.state.theme);
        let st = Box::new(NotesWindowState {
            editor_hwnd,
            edit_hwnd,
            is_richedit,
            settings_dir: ctx.state.settings_dir.clone(),
            theme: ctx.state.theme,
            teleprompter,
            layout,
            bg_brush: CreateSolidBrush(COLORREF(pal.bg)),
            toolbar_brush: CreateSolidBrush(COLORREF(pal.toolbar_bg)),
            ui_font,
            ui_bold_font,
            ui_italic_font,
            edit_font,
            last_tick: Instant::now(),
            plain_scroll_line: 0,
        });

        st.apply_edit_theme_and_font();
        if let Ok(saved) = std::fs::read_to_string(notes_file_path(&ctx.state.settings_dir)) {
            set_window_text_str(edit_hwnd, &saved);
        }
        st.refresh_toolbar_labels(nh);

        let raw = Box::into_raw(st);
        SetWindowLongPtrW(nh, GWLP_USERDATA, raw as isize);

        ctx.notes_edit_hwnd = Some(edit_hwnd);
        ctx.notes_hwnd = Some(nh);
        ctx.state.notes_window_open = true;
        let _ = ShowWindow(nh, SW_SHOW);
    }
}

unsafe extern "system" fn notes_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut NotesWindowState;

    match msg {
        WM_GETMINMAXINFO => {
            if lparam.0 != 0 {
                let mmi = &mut *(lparam.0 as *mut MINMAXINFO);
                mmi.ptMinTrackSize.x = NOTES_WINDOW_MIN_W;
                mmi.ptMinTrackSize.y = NOTES_WINDOW_MIN_H;
            }
            LRESULT(0)
        }
        WM_NOTES_SYNC_THEME => {
            if !ptr.is_null() {
                let st = &mut *ptr;
                st.theme = if wparam.0 != 0 {
                    ThemeMode::Dark
                } else {
                    ThemeMode::Light
                };
                apply_dwm_theme(hwnd, st.theme);
                st.rebuild_brushes();
                st.apply_edit_theme_and_font();
                let _ = InvalidateRect(hwnd, None, true);
            }
            LRESULT(0)
        }
        WM_NOTES_PAUSE => {
            if !ptr.is_null() {
                let st = &mut *ptr;
                if st.teleprompter.playing {
                    st.teleprompter.pause();
                    st.stop_timer(hwnd);
                    st.refresh_toolbar_labels(hwnd);
                } else {
                    st.stop_timer(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_CTLCOLOREDIT => {
            if !ptr.is_null() {
                let st = &*ptr;
                let pal = st.palette();
                let hdc = HDC(wparam.0 as *mut c_void);
                SetTextColor(hdc, COLORREF(pal.fg));
                SetBkColor(hdc, COLORREF(pal.bg));
                return LRESULT(st.bg_brush.0 as isize);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_CTLCOLORSTATIC => {
            if !ptr.is_null() {
                let st = &*ptr;
                let pal = st.palette();
                let hdc = HDC(wparam.0 as *mut c_void);
                SetTextColor(hdc, COLORREF(pal.muted));
                SetBkColor(hdc, COLORREF(pal.toolbar_bg));
                return LRESULT(st.toolbar_brush.0 as isize);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_SETCURSOR => {
            if !ptr.is_null() && (lparam.0 & 0xffff) as u32 == HTCLIENT {
                let st = &*ptr;
                let target = HWND(wparam.0 as *mut c_void);
                if target != st.edit_hwnd && target != hwnd {
                    let ctl_id = GetDlgCtrlID(target) as u16;
                    if matches!(
                        ctl_id,
                        ID_BTN_BOLD
                            | ID_BTN_ITALIC
                            | ID_BTN_BULLET
                            | ID_BTN_FONT_DEC
                            | ID_BTN_FONT_INC
                            | ID_BTN_PLAY_PAUSE
                            | ID_BTN_SPEED_DEC
                            | ID_BTN_SPEED_INC
                            | ID_BTN_MIRROR
                            | ID_BTN_RESET
                            | ID_BTN_CLEAR
                    ) {
                        super::apply_native_cursor(if IsWindowEnabled(target).as_bool() {
                            crate::ui_model::NativeCursorKind::Hand
                        } else {
                            crate::ui_model::NativeCursorKind::Arrow
                        });
                        return LRESULT(1);
                    }
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_DRAWITEM => {
            if !ptr.is_null() && lparam.0 != 0 {
                let st = &*ptr;
                let dis = &*(lparam.0 as *const DRAWITEMSTRUCT);
                st.draw_owner_button(dis);
                return LRESULT(1);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            if !ptr.is_null() {
                let st = &*ptr;
                let mut crc = RECT::default();
                let _ = GetClientRect(hwnd, &mut crc);
                let _ = FillRect(hdc, &crc, st.bg_brush);
                let tb_rc = to_win_rect(st.layout.toolbar_rect);
                let _ = FillRect(hdc, &tb_rc, st.toolbar_brush);
                // Crisp 1px separator under the toolbar.
                let sep_brush = CreateSolidBrush(COLORREF(st.palette().btn_border));
                let sep_rc = RECT {
                    left: 0,
                    top: st.layout.toolbar_rect.bottom(),
                    right: crc.right,
                    bottom: st.layout.toolbar_rect.bottom() + 1,
                };
                let _ = FillRect(hdc, &sep_rc, sep_brush);
                let _ = DeleteObject(sep_brush);

                if st.teleprompter.mirrored {
                    st.paint_mirrored_viewport(hdc);
                }
            }
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_SIZE => {
            if !ptr.is_null() {
                let st = &mut *ptr;
                let mut rc = RECT::default();
                if GetClientRect(hwnd, &mut rc).is_ok() {
                    let lay = compute_notes_toolbar_layout(rc.right - rc.left, rc.bottom - rc.top);
                    st.layout = lay;
                    for (id, r) in lay.toolbar_controls() {
                        if let Ok(ch) = GetDlgItem(hwnd, i32::from(id)) {
                            let _ = MoveWindow(ch, r.x, r.y, r.width, r.height, true);
                        }
                    }
                    let _ = MoveWindow(
                        st.edit_hwnd,
                        lay.edit_rect.x,
                        lay.edit_rect.y,
                        lay.edit_rect.width,
                        lay.edit_rect.height,
                        true,
                    );
                    let _ = InvalidateRect(hwnd, None, true);
                }
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            if !ptr.is_null() {
                let st = &mut *ptr;
                let ctl_id = (wparam.0 & 0xFFFF) as u16;
                let notify = ((wparam.0 >> 16) & 0xFFFF) as u16;

                if ctl_id == ID_NOTES_EDIT {
                    if notify == EN_CHANGE && st.teleprompter.playing {
                        st.teleprompter.pause();
                        st.stop_timer(hwnd);
                        st.refresh_toolbar_labels(hwnd);
                    }
                    return LRESULT(0);
                }
                if notify != BN_CLICKED {
                    return LRESULT(0);
                }

                match ctl_id {
                    ID_BTN_BOLD if !st.teleprompter.editing_locked() => {
                        if st.is_richedit {
                            st.teleprompter.bold_active =
                                st.toggle_richedit_char_effect(CFM_BOLD, CFE_BOLD);
                        } else {
                            st.apply_plain_fallback(PlainFormatKind::Bold);
                        }
                        let _ = SetFocus(st.edit_hwnd);
                        st.refresh_toolbar_labels(hwnd);
                    }
                    ID_BTN_ITALIC if !st.teleprompter.editing_locked() => {
                        if st.is_richedit {
                            st.teleprompter.italic_active =
                                st.toggle_richedit_char_effect(CFM_ITALIC, CFE_ITALIC);
                        } else {
                            st.apply_plain_fallback(PlainFormatKind::Italic);
                        }
                        let _ = SetFocus(st.edit_hwnd);
                        st.refresh_toolbar_labels(hwnd);
                    }
                    ID_BTN_BULLET if !st.teleprompter.editing_locked() => {
                        if st.is_richedit {
                            st.teleprompter.bullet_active = st.toggle_richedit_bullet();
                        } else {
                            st.apply_plain_fallback(PlainFormatKind::Bullet);
                        }
                        let _ = SetFocus(st.edit_hwnd);
                        st.refresh_toolbar_labels(hwnd);
                    }
                    ID_BTN_FONT_DEC => {
                        st.teleprompter.decrease_font_size();
                        st.rebuild_edit_font();
                        st.apply_font_size_only();
                        st.refresh_toolbar_labels(hwnd);
                    }
                    ID_BTN_FONT_INC => {
                        st.teleprompter.increase_font_size();
                        st.rebuild_edit_font();
                        st.apply_font_size_only();
                        st.refresh_toolbar_labels(hwnd);
                    }
                    ID_BTN_CLEAR => {
                        st.teleprompter.reset_to_top();
                        st.stop_timer(hwnd);
                        set_window_text_str(st.edit_hwnd, "");
                        st.apply_scroll_px(hwnd, 0.0);
                        st.save_text();
                        st.refresh_toolbar_labels(hwnd);
                    }
                    ID_BTN_PLAY_PAUSE => {
                        let (actual_px, max_px) = st.query_scroll_metrics(hwnd);
                        match st.teleprompter.toggle_play(actual_px, max_px) {
                            TogglePlayOutcome::StartedFromTop => {
                                st.apply_scroll_px(hwnd, 0.0);
                                st.start_timer(hwnd);
                            }
                            TogglePlayOutcome::Started => {
                                st.start_timer(hwnd);
                            }
                            TogglePlayOutcome::Paused => {
                                st.stop_timer(hwnd);
                            }
                        }
                        st.refresh_toolbar_labels(hwnd);
                    }
                    ID_BTN_SPEED_DEC => {
                        st.teleprompter.decrease_speed();
                        st.refresh_toolbar_labels(hwnd);
                    }
                    ID_BTN_SPEED_INC => {
                        st.teleprompter.increase_speed();
                        st.refresh_toolbar_labels(hwnd);
                    }
                    ID_BTN_MIRROR => {
                        let (actual_px, _) = st.query_scroll_metrics(hwnd);
                        st.teleprompter.scroll_pos_px = actual_px;
                        let now_mirrored = st.teleprompter.toggle_mirror();
                        st.refresh_toolbar_labels(hwnd);
                        if !now_mirrored {
                            let target = st.teleprompter.scroll_pos_px;
                            st.apply_scroll_px(hwnd, target);
                        }
                    }
                    ID_BTN_RESET => {
                        st.teleprompter.reset_to_top();
                        st.stop_timer(hwnd);
                        st.apply_scroll_px(hwnd, 0.0);
                        st.refresh_toolbar_labels(hwnd);
                    }
                    _ => {}
                }
            }
            LRESULT(0)
        }
        WM_TIMER => {
            if !ptr.is_null() && wparam.0 == NOTES_TIMER_ID {
                let st = &mut *ptr;
                let now = Instant::now();
                let elapsed_ms = now.duration_since(st.last_tick).as_secs_f64() * 1000.0;
                st.last_tick = now;
                let (actual_px, max_px) = st.query_scroll_metrics(hwnd);
                match st.teleprompter.tick(elapsed_ms, actual_px, max_px) {
                    TeleprompterTickOutcome::Idle => {
                        st.stop_timer(hwnd);
                    }
                    TeleprompterTickOutcome::Scrolled { target_scroll_px } => {
                        st.apply_scroll_px(hwnd, target_scroll_px);
                    }
                    TeleprompterTickOutcome::ReachedEnd { target_scroll_px } => {
                        st.apply_scroll_px(hwnd, target_scroll_px);
                        st.stop_timer(hwnd);
                        st.refresh_toolbar_labels(hwnd);
                    }
                }
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_MOUSEWHEEL => {
            if !ptr.is_null() {
                let st = &mut *ptr;
                if st.teleprompter.mirrored {
                    let delta = ((wparam.0 >> 16) as u16) as i16;
                    let step_px = -(f64::from(delta) / 120.0) * 48.0;
                    let max_px = st.measure_mirrored_max_scroll(hwnd);
                    let next = st.teleprompter.scroll_by_wheel(step_px, max_px);
                    st.apply_scroll_px(hwnd, next);
                    return LRESULT(0);
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_LBUTTONDOWN => {
            if !ptr.is_null() {
                let st = &mut *ptr;
                // Clicking inside the mirrored presentation viewport pauses playback cleanly.
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                if st.teleprompter.playing && y >= st.layout.edit_rect.y {
                    st.teleprompter.pause();
                    st.stop_timer(hwnd);
                    st.refresh_toolbar_labels(hwnd);
                    return LRESULT(0);
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_CLOSE => {
            if !ptr.is_null() {
                let st = &mut *ptr;
                st.teleprompter.pause();
                st.stop_timer(hwnd);
                st.save_text();
                let _ = PostMessageW(st.editor_hwnd, WM_NOTES_WINDOW_CLOSED, WPARAM(0), LPARAM(0));
            }
            let _ = ShowWindow(hwnd, SW_HIDE);
            LRESULT(0)
        }
        WM_NCDESTROY => {
            if !ptr.is_null() {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                let mut st = Box::from_raw(ptr);
                st.stop_timer(hwnd);
                st.save_text();
                drop(st);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
