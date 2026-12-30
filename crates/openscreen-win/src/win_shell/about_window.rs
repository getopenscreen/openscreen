//! Standalone themed Win32 "About OpenScreen" window (`win_shell/about_window.rs`).
//!
//! Shown when Tray -> "About OpenScreen" is clicked while the Editor window is not on-screen
//! (e.g. HUD mode, whether the HUD bar is visible or minimized to the taskbar). Never opens
//! `editor_hwnd` and never alters HUD visibility.

use std::ffi::c_void;
use std::sync::{Arc, Mutex};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreatePen, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint,
    FillRect, GetStockObject, InvalidateRect, RoundRect, SelectObject, SetBkMode, SetTextColor,
    CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, DT_CENTER,
    DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_RTLREADING, DT_SINGLELINE, DT_VCENTER,
    FF_DONTCARE, FW_BOLD, FW_NORMAL, FW_SEMIBOLD, HBRUSH, HDC, HFONT, HGDIOBJ, NULL_BRUSH,
    OUT_DEFAULT_PRECIS, PAINTSTRUCT, PS_SOLID, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, ODS_FOCUS, ODS_SELECTED};
use windows::Win32::UI::HiDpi::AdjustWindowRectExForDpi;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus, VK_ESCAPE};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetAncestor, GetClientRect, GetDlgCtrlID, GetDlgItem,
    GetWindowLongPtrW, IsDialogMessageW, IsWindowVisible, MoveWindow, PostMessageW,
    RegisterClassExW, SendMessageW, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos,
    SetWindowTextW, ShowWindow, CS_HREDRAW, CS_VREDRAW, GA_ROOT, GWLP_USERDATA, HMENU, HTCLIENT,
    HWND_TOPMOST, IDCANCEL, IDOK, MSG, SWP_NOACTIVATE, SWP_NOZORDER, SW_HIDE, SW_SHOW,
    WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_CLOSE, WM_COMMAND, WM_DPICHANGED, WM_DRAWITEM,
    WM_KEYDOWN, WM_NCDESTROY, WM_PAINT, WM_SETCURSOR, WM_SETFONT, WM_SIZE, WNDCLASSEXW,
    WS_CAPTION, WS_CHILD, WS_EX_TOPMOST, WS_POPUP, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
};

use super::{
    apply_dwm_theme, apply_native_cursor, apply_window_app_icons, is_window_on_screen_state,
    monitor_work_area_and_id_at_cursor, open_url_in_browser, EditorWindowCtx,
};
use crate::theme::{is_rtl_locale, ThemeMode};
use crate::ui_model::{cached_locale_bundle, NativeCursorKind};

pub(super) const WM_ABOUT_REFRESH: u32 = WM_APP + 66;
pub(super) const WM_ABOUT_SAVE_DIAGNOSTICS: u32 = WM_APP + 67;

const ID_BTN_WEBSITE: u16 = 3101;
const ID_BTN_GITHUB: u16 = 3102;
const ID_BTN_COPY_INFO: u16 = 3103;
const ID_BTN_SAVE_DIAG: u16 = 3104;
const ID_BTN_CLOSE: u16 = 3105;

const BS_OWNERDRAW: u32 = 0x0000_000B;
const BN_CLICKED: u16 = 0;

const ABOUT_CLIENT_W_DIP: i32 = 468;
const ABOUT_CLIENT_H_DIP: i32 = 324;

pub(crate) const ABOUT_WEBSITE_URL: &str = "https://getopenscreen.com";
pub(crate) const ABOUT_GITHUB_URL: &str = "https://github.com/getopenscreen/openscreen";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AboutWindowTarget {
    EditorModal,
    StandaloneWindow,
}

/// Decide whether Tray -> "About OpenScreen" opens the in-Editor modal or the standalone window.
/// Opens inside Editor ONLY when Editor is visible AND not minimized; otherwise opens standalone
/// so HUD mode (visible or minimized) never opens or reveals the Editor.
pub(crate) fn choose_about_window_target(
    editor_visible: bool,
    editor_iconic: bool,
) -> AboutWindowTarget {
    if is_window_on_screen_state(editor_visible, editor_iconic) {
        AboutWindowTarget::EditorModal
    } else {
        AboutWindowTarget::StandaloneWindow
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AboutDialogContent {
    pub window_title: String,
    pub app_title: String,
    pub version_badge: String,
    pub platform_label: String,
    pub gpu_label: String,
    pub gpu_value: String,
    pub license_text: String,
    pub website_label: String,
    pub github_label: String,
    pub copy_label: String,
    pub diagnostics_label: String,
    pub close_label: String,
    pub copied_feedback: String,
    pub rtl: bool,
}

impl AboutDialogContent {
    pub(crate) fn for_locale(
        locale: &str,
        version: &str,
        arch: &str,
        gpu_backend: &str,
    ) -> Self {
        let bundle = cached_locale_bundle(locale);
        let fr = locale.starts_with("fr");
        let fa = locale.starts_with("fa");
        let copy_label = if fr {
            "Copier les infos".to_string()
        } else if locale.starts_with("en") {
            "Copy Info".to_string()
        } else {
            bundle.get("common.actions.copy", "Copy Info").to_string()
        };
        let copied_feedback = if fr {
            "Informations système copiées dans le presse-papiers".to_string()
        } else if fa {
            "اطلاعات سیستم در کلیپ‌بورد کپی شد".to_string()
        } else {
            "Copied system info to clipboard".to_string()
        };
        Self {
            window_title: bundle
                .get("common.actions.about", "About OpenScreen")
                .to_string(),
            app_title: "OpenScreen".to_string(),
            version_badge: format!("v{version}"),
            platform_label: format!("OpenScreen Native (windows/{arch})"),
            gpu_label: "Renderer & Compositor".to_string(),
            gpu_value: gpu_backend.to_string(),
            license_text: "© OpenScreen Contributors · Released under the MIT License".to_string(),
            website_label: "getopenscreen.com ↗".to_string(),
            github_label: "GitHub Repository ↗".to_string(),
            copy_label,
            diagnostics_label: bundle
                .get("common.actions.saveDiagnostics", "Save Diagnostics")
                .to_string(),
            close_label: bundle.get("common.actions.close", "Close").to_string(),
            copied_feedback,
            rtl: is_rtl_locale(locale),
        }
    }
}

pub(crate) fn format_about_clipboard_info(
    version: &str,
    arch: &str,
    gpu_backend: &str,
) -> String {
    format!(
        "OpenScreen v{version}\nOS: Windows ({arch})\nGPU: {gpu_backend}\nLicense: MIT (OpenScreen Contributors)"
    )
}

#[derive(Clone, Copy)]
struct AboutPalette {
    bg: u32,
    card_bg: u32,
    btn_bg: u32,
    btn_pressed: u32,
    border: u32,
    accent_bg: u32,
    accent_pressed: u32,
    accent_fg: u32,
    accent_text: u32,
    fg: u32,
    muted: u32,
}

impl AboutPalette {
    const fn for_theme(theme: ThemeMode) -> Self {
        // Win32 COLORREF is 0x00BBGGRR.
        match theme {
            ThemeMode::Dark => Self {
                bg: 0x001c_1714,             // #14171c
                card_bg: 0x0024_1e1a,        // #1a1e24
                btn_bg: 0x0032_2924,         // #242932
                btn_pressed: 0x0041_362e,    // #2e3641
                border: 0x0048_3d35,         // #353d48
                accent_bg: 0x0065_9c00,      // #009c65
                accent_pressed: 0x0052_8000, // #008052
                accent_fg: 0x000d_0908,      // #08090d
                accent_text: 0x008b_b534,    // #34b58b
                fg: 0x00ef_e9e6,             // #e6e9ef
                muted: 0x00a8_9e94,          // #949ea8
            },
            ThemeMode::Light => Self {
                bg: 0x00fc_faf8,             // #f8fafc
                card_bg: 0x00f3_eff0,        // #f0eff3
                btn_bg: 0x00ff_ffff,         // #ffffff
                btn_pressed: 0x00e8_e2dc,    // #dce2e8
                border: 0x00dd_d3c9,         // #c9d3dd
                accent_bg: 0x0065_9c00,      // #009c65
                accent_pressed: 0x0052_8000, // #008052
                accent_fg: 0x00ff_ffff,      // #ffffff
                accent_text: 0x0058_8500,    // #008558
                fg: 0x002a_170f,             // #0f172a
                muted: 0x0074_6455,          // #556474
            },
        }
    }
}

pub(super) struct AboutSharedState {
    pub theme: ThemeMode,
    pub locale: String,
    pub gpu_backend: String,
    pub status_line: Option<String>,
}

struct AboutWindowState {
    editor_hwnd: HWND,
    shared: Arc<Mutex<AboutSharedState>>,
    theme: ThemeMode,
    content: AboutDialogContent,
    status_line: Option<String>,
    scale: f32,
    bg_brush: HBRUSH,
    title_font: HFONT,
    ui_font: HFONT,
    ui_semibold_font: HFONT,
    small_font: HFONT,
}

impl AboutWindowState {
    fn palette(&self) -> AboutPalette {
        AboutPalette::for_theme(self.theme)
    }

    fn s(&self, dip: i32) -> i32 {
        ((dip as f32) * self.scale).round() as i32
    }

    unsafe fn rebuild_resources(&mut self) {
        if !self.bg_brush.is_invalid() {
            let _ = DeleteObject(self.bg_brush);
        }
        self.bg_brush = CreateSolidBrush(COLORREF(self.palette().bg));
    }

    unsafe fn rebuild_fonts(&mut self, hwnd: HWND) {
        for font in [
            self.title_font,
            self.ui_font,
            self.ui_semibold_font,
            self.small_font,
        ] {
            if !font.is_invalid() {
                let _ = DeleteObject(HGDIOBJ(font.0));
            }
        }
        self.title_font = make_font(((20.0 * self.scale).round()) as i32, FW_BOLD.0 as i32);
        self.ui_font = make_font(((12.5 * self.scale).round()) as i32, FW_NORMAL.0 as i32);
        self.ui_semibold_font =
            make_font(((12.5 * self.scale).round()) as i32, FW_SEMIBOLD.0 as i32);
        self.small_font = make_font(((11.5 * self.scale).round()) as i32, FW_NORMAL.0 as i32);
        for id in [
            ID_BTN_WEBSITE,
            ID_BTN_GITHUB,
            ID_BTN_COPY_INFO,
            ID_BTN_SAVE_DIAG,
            ID_BTN_CLOSE,
        ] {
            if let Ok(ch) = GetDlgItem(hwnd, i32::from(id)) {
                let _ = SendMessageW(ch, WM_SETFONT, WPARAM(self.ui_font.0 as usize), LPARAM(0));
            }
        }
    }

    unsafe fn update_scale(&mut self, hwnd: HWND, new_scale: f32) {
        let clamped = new_scale.max(1.0);
        if (self.scale - clamped).abs() < 0.01 {
            return;
        }
        self.scale = clamped;
        self.rebuild_fonts(hwnd);
        self.layout_children(hwnd);
        let _ = InvalidateRect(hwnd, None, true);
    }

    unsafe fn sync_button_names(&self, hwnd: HWND) {
        let buttons = [
            (ID_BTN_WEBSITE, self.content.website_label.as_str()),
            (ID_BTN_GITHUB, self.content.github_label.as_str()),
            (ID_BTN_COPY_INFO, self.content.copy_label.as_str()),
            (ID_BTN_SAVE_DIAG, self.content.diagnostics_label.as_str()),
            (ID_BTN_CLOSE, self.content.close_label.as_str()),
        ];
        for (id, label) in buttons {
            if let Ok(ch) = GetDlgItem(hwnd, i32::from(id)) {
                set_window_text_str(ch, label);
            }
        }
    }

    unsafe fn sync_from_shared(&mut self, hwnd: HWND) {
        if let Ok(guard) = self.shared.lock() {
            self.theme = guard.theme;
            self.content = AboutDialogContent::for_locale(
                &guard.locale,
                crate::settings_store::APP_VERSION,
                std::env::consts::ARCH,
                &guard.gpu_backend,
            );
            self.status_line = guard.status_line.clone();
        }
        apply_dwm_theme(hwnd, self.theme);
        self.rebuild_resources();
        set_window_text_str(hwnd, &self.content.window_title);
        self.sync_button_names(hwnd);
        let _ = InvalidateRect(hwnd, None, true);
    }

    unsafe fn layout_children(&self, hwnd: HWND) {
        let mut crc = RECT::default();
        if GetClientRect(hwnd, &mut crc).is_err() {
            return;
        }
        let cw = (crc.right - crc.left).max(self.s(300));
        let pad = self.s(24);
        let iw = (cw - pad * 2).max(self.s(240));
        let gap = self.s(10);
        let half_w = (iw - gap) / 2;
        let links_y = self.s(164);
        let link_h = self.s(34);

        if let Ok(ch) = GetDlgItem(hwnd, i32::from(ID_BTN_WEBSITE)) {
            let _ = MoveWindow(ch, pad, links_y, half_w, link_h, true);
        }
        if let Ok(ch) = GetDlgItem(hwnd, i32::from(ID_BTN_GITHUB)) {
            let _ = MoveWindow(ch, pad + half_w + gap, links_y, iw - half_w - gap, link_h, true);
        }

        let btn_gap = self.s(8);
        let fy = (crc.bottom - self.s(54)).max(self.s(250));
        let fh = self.s(34);
        let close_w = self.s(96);
        let copy_w = self.s(116);
        let diag_w = (iw - copy_w - close_w - btn_gap * 2).max(self.s(120));

        if let Ok(ch) = GetDlgItem(hwnd, i32::from(ID_BTN_COPY_INFO)) {
            let _ = MoveWindow(ch, pad, fy, copy_w, fh, true);
        }
        if let Ok(ch) = GetDlgItem(hwnd, i32::from(ID_BTN_SAVE_DIAG)) {
            let _ = MoveWindow(ch, pad + copy_w + btn_gap, fy, diag_w, fh, true);
        }
        if let Ok(ch) = GetDlgItem(hwnd, i32::from(ID_BTN_CLOSE)) {
            let _ = MoveWindow(ch, pad + iw - close_w, fy, close_w, fh, true);
        }
    }

    unsafe fn paint(&self, hwnd: HWND, hdc: HDC) {
        let pal = self.palette();
        let mut crc = RECT::default();
        let _ = GetClientRect(hwnd, &mut crc);
        let _ = FillRect(hdc, &crc, self.bg_brush);

        let cw = crc.right - crc.left;
        let pad = self.s(24);
        let iw = (cw - pad * 2).max(self.s(200));
        let _ = SetBkMode(hdc, TRANSPARENT);
        let rtl_flag = if self.content.rtl {
            DT_RTLREADING
        } else {
            Default::default()
        };

        // 1. Title row: "OpenScreen" + version badge
        let prev_font = SelectObject(hdc, HGDIOBJ(self.title_font.0));
        SetTextColor(hdc, COLORREF(pal.fg));
        let mut title_rc = RECT {
            left: pad,
            top: self.s(18),
            right: pad + iw - self.s(116),
            bottom: self.s(54),
        };
        draw_text_str(
            hdc,
            &self.content.app_title,
            &mut title_rc,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );

        // Version pill badge on the right of the header
        let badge_w = self.s(108);
        let badge_h = self.s(26);
        let badge_rc = RECT {
            left: pad + iw - badge_w,
            top: self.s(23),
            right: pad + iw,
            bottom: self.s(23) + badge_h,
        };
        draw_rounded_rect(hdc, badge_rc, self.s(12), pal.card_bg, pal.accent_bg);
        let _ = SelectObject(hdc, HGDIOBJ(self.ui_semibold_font.0));
        SetTextColor(hdc, COLORREF(pal.accent_text));
        let mut badge_txt = badge_rc;
        draw_text_str(
            hdc,
            &self.content.version_badge,
            &mut badge_txt,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
        );

        // 2. Platform & version card
        let card1 = RECT {
            left: pad,
            top: self.s(66),
            right: pad + iw,
            bottom: self.s(104),
        };
        draw_rounded_rect(hdc, card1, self.s(8), pal.card_bg, pal.border);
        let _ = SelectObject(hdc, HGDIOBJ(self.ui_semibold_font.0));
        SetTextColor(hdc, COLORREF(pal.fg));
        let mut c1_left = RECT {
            left: card1.left + self.s(12),
            top: card1.top,
            right: card1.right - self.s(108),
            bottom: card1.bottom,
        };
        draw_text_str(
            hdc,
            &self.content.platform_label,
            &mut c1_left,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
        );
        SetTextColor(hdc, COLORREF(pal.accent_text));
        let mut c1_right = RECT {
            left: card1.right - self.s(108),
            top: card1.top,
            right: card1.right - self.s(12),
            bottom: card1.bottom,
        };
        draw_text_str(
            hdc,
            &self.content.version_badge,
            &mut c1_right,
            DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
        );

        // 3. GPU backend card
        let card2 = RECT {
            left: pad,
            top: self.s(112),
            right: pad + iw,
            bottom: self.s(150),
        };
        draw_rounded_rect(hdc, card2, self.s(8), pal.card_bg, pal.border);
        let _ = SelectObject(hdc, HGDIOBJ(self.ui_semibold_font.0));
        SetTextColor(hdc, COLORREF(pal.fg));
        let mut c2_left = RECT {
            left: card2.left + self.s(12),
            top: card2.top,
            right: card2.left + self.s(176),
            bottom: card2.bottom,
        };
        draw_text_str(
            hdc,
            &self.content.gpu_label,
            &mut c2_left,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
        );
        let _ = SelectObject(hdc, HGDIOBJ(self.small_font.0));
        SetTextColor(hdc, COLORREF(pal.muted));
        let mut c2_right = RECT {
            left: card2.left + self.s(176),
            top: card2.top,
            right: card2.right - self.s(12),
            bottom: card2.bottom,
        };
        draw_text_str(
            hdc,
            &self.content.gpu_value,
            &mut c2_right,
            DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
        );

        // 4. License line
        let _ = SelectObject(hdc, HGDIOBJ(self.small_font.0));
        SetTextColor(hdc, COLORREF(pal.muted));
        let mut lic_rc = RECT {
            left: pad,
            top: self.s(210),
            right: pad + iw,
            bottom: self.s(232),
        };
        draw_text_str(
            hdc,
            &self.content.license_text,
            &mut lic_rc,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
        );

        // 5. Optional inline feedback (copied info / diagnostics saved)
        if let Some(ref status) = self.status_line {
            let _ = SelectObject(hdc, HGDIOBJ(self.ui_semibold_font.0));
            SetTextColor(hdc, COLORREF(pal.accent_text));
            let mut st_rc = RECT {
                left: pad,
                top: self.s(236),
                right: pad + iw,
                bottom: self.s(258),
            };
            let align = if self.content.rtl { DT_RIGHT } else { DT_LEFT };
            draw_text_str(
                hdc,
                status,
                &mut st_rc,
                align | rtl_flag | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
            );
        }

        let _ = SelectObject(hdc, prev_font);
    }

    unsafe fn draw_owner_button(&self, dis: &DRAWITEMSTRUCT) {
        let pal = self.palette();
        let id = dis.CtlID as u16;
        let pressed = (dis.itemState.0 & ODS_SELECTED.0) != 0;
        let focused = (dis.itemState.0 & ODS_FOCUS.0) != 0;
        let is_primary = id == ID_BTN_CLOSE;
        let label = match id {
            ID_BTN_WEBSITE => self.content.website_label.as_str(),
            ID_BTN_GITHUB => self.content.github_label.as_str(),
            ID_BTN_COPY_INFO => self.content.copy_label.as_str(),
            ID_BTN_SAVE_DIAG => self.content.diagnostics_label.as_str(),
            ID_BTN_CLOSE => self.content.close_label.as_str(),
            _ => "",
        };

        let fill_col = if is_primary {
            if pressed {
                pal.accent_pressed
            } else {
                pal.accent_bg
            }
        } else if pressed {
            pal.btn_pressed
        } else {
            pal.btn_bg
        };
        let border_col = if is_primary { pal.accent_bg } else { pal.border };
        let text_col = if is_primary { pal.accent_fg } else { pal.fg };

        let hdc = dis.hDC;
        let _ = FillRect(hdc, &dis.rcItem, self.bg_brush);
        draw_rounded_rect(hdc, dis.rcItem, self.s(8), fill_col, border_col);
        if focused {
            let inset = self.s(3).max(2);
            let focus_rc = RECT {
                left: dis.rcItem.left + inset,
                top: dis.rcItem.top + inset,
                right: dis.rcItem.right - inset,
                bottom: dis.rcItem.bottom - inset,
            };
            let focus_col = if is_primary {
                pal.accent_fg
            } else {
                pal.accent_text
            };
            draw_focus_ring(hdc, focus_rc, self.s(6).max(3), focus_col);
        }

        let font = if is_primary {
            self.ui_semibold_font
        } else {
            self.ui_font
        };
        let prev_font = SelectObject(hdc, HGDIOBJ(font.0));
        let _ = SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, COLORREF(text_col));
        let mut txt_rc = RECT {
            left: dis.rcItem.left + self.s(6),
            top: dis.rcItem.top,
            right: dis.rcItem.right - self.s(6),
            bottom: dis.rcItem.bottom,
        };
        let rtl_flag = if self.content.rtl {
            DT_RTLREADING
        } else {
            Default::default()
        };
        draw_text_str(
            hdc,
            label,
            &mut txt_rc,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS | rtl_flag,
        );
        let _ = SelectObject(hdc, prev_font);
    }
}

impl Drop for AboutWindowState {
    fn drop(&mut self) {
        unsafe {
            for obj in [
                HGDIOBJ(self.bg_brush.0),
                HGDIOBJ(self.title_font.0),
                HGDIOBJ(self.ui_font.0),
                HGDIOBJ(self.ui_semibold_font.0),
                HGDIOBJ(self.small_font.0),
            ] {
                if !obj.is_invalid() {
                    let _ = DeleteObject(obj);
                }
            }
        }
    }
}

unsafe fn make_font(px: i32, weight: i32) -> HFONT {
    CreateFontW(
        -px.max(9),
        0,
        0,
        0,
        weight,
        0,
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

unsafe fn draw_rounded_rect(hdc: HDC, rc: RECT, radius: i32, fill_col: u32, border_col: u32) {
    let fill_brush = CreateSolidBrush(COLORREF(fill_col));
    let border_pen = CreatePen(PS_SOLID, 1, COLORREF(border_col));
    let prev_brush = SelectObject(hdc, HGDIOBJ(fill_brush.0));
    let prev_pen = SelectObject(hdc, HGDIOBJ(border_pen.0));
    let _ = RoundRect(hdc, rc.left, rc.top, rc.right, rc.bottom, radius, radius);
    let _ = SelectObject(hdc, prev_brush);
    let _ = SelectObject(hdc, prev_pen);
    let _ = DeleteObject(fill_brush);
    let _ = DeleteObject(border_pen);
}

unsafe fn draw_focus_ring(hdc: HDC, rc: RECT, radius: i32, color: u32) {
    if rc.right <= rc.left || rc.bottom <= rc.top {
        return;
    }
    let pen = CreatePen(PS_SOLID, 2, COLORREF(color));
    let prev_brush = SelectObject(hdc, GetStockObject(NULL_BRUSH));
    let prev_pen = SelectObject(hdc, HGDIOBJ(pen.0));
    let _ = RoundRect(hdc, rc.left, rc.top, rc.right, rc.bottom, radius, radius);
    let _ = SelectObject(hdc, prev_brush);
    let _ = SelectObject(hdc, prev_pen);
    let _ = DeleteObject(pen);
}

unsafe fn draw_text_str(
    hdc: HDC,
    text: &str,
    rc: &mut RECT,
    flags: windows::Win32::Graphics::Gdi::DRAW_TEXT_FORMAT,
) {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    let _ = DrawTextW(hdc, &mut wide, rc, flags);
}

unsafe fn set_window_text_str(hwnd: HWND, text: &str) {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    wide.push(0);
    let _ = SetWindowTextW(hwnd, PCWSTR(wide.as_ptr()));
}

fn centered_window_rect(
    client_w_dip: i32,
    client_h_dip: i32,
    style: WINDOW_STYLE,
    ex_style: WINDOW_EX_STYLE,
) -> (i32, i32, i32, i32, f32) {
    let (_, (wx, wy, ww, wh), raw_scale) = monitor_work_area_and_id_at_cursor();
    let scale = raw_scale.max(1.0);
    let dpi = (scale * 96.0).round().max(96.0) as u32;
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: ((client_w_dip as f32) * scale).round() as i32,
        bottom: ((client_h_dip as f32) * scale).round() as i32,
    };
    unsafe {
        let _ = AdjustWindowRectExForDpi(&mut rc, style, false, ex_style, dpi);
    }
    let win_w = (rc.right - rc.left).max(240);
    let win_h = (rc.bottom - rc.top).max(180);
    let x = (wx + (ww - win_w as f32) * 0.5)
        .round()
        .max(wx)
        .min((wx + ww - win_w as f32).max(wx)) as i32;
    let y = (wy + (wh - win_h as f32) * 0.5)
        .round()
        .max(wy)
        .min((wy + wh - win_h as f32).max(wy)) as i32;
    (x, y, win_w, win_h, scale)
}

pub(super) fn show_about_window(ctx: &mut EditorWindowCtx) {
    if let Ok(mut guard) = ctx.about_shared.lock() {
        guard.theme = ctx.state.theme;
        guard.locale = ctx.state.locale.clone();
        guard.gpu_backend = ctx.state.gpu_backend_label.clone();
        guard.status_line = None;
    }

    let style = WS_POPUP | WS_CAPTION | WS_SYSMENU;
    let ex_style = WS_EX_TOPMOST;
    let (x, y, win_w, win_h, scale) =
        centered_window_rect(ABOUT_CLIENT_W_DIP, ABOUT_CLIENT_H_DIP, style, ex_style);

    if let Some(ah) = ctx.about_hwnd {
        let target_dpi = (scale * 96.0).round().max(96.0) as usize;
        unsafe {
            let _ = SendMessageW(ah, WM_ABOUT_REFRESH, WPARAM(target_dpi), LPARAM(0));
            let _ = SetWindowPos(ah, HWND_TOPMOST, x, y, win_w, win_h, SWP_NOACTIVATE);
            let _ = ShowWindow(ah, SW_SHOW);
            let _ = SetForegroundWindow(ah);
            focus_about_initial_button(ah);
        }
        return;
    }

    let cls = w!("OpenScreenNativeAbout");
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(about_wnd_proc),
            hInstance: hinst.into(),
            hIcon: ctx.app_icon_big,
            hIconSm: ctx.app_icon_small,
            hbrBackground: HBRUSH(std::ptr::null_mut()),
            lpszClassName: cls,
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc);

        let content = AboutDialogContent::for_locale(
            &ctx.state.locale,
            crate::settings_store::APP_VERSION,
            std::env::consts::ARCH,
            &ctx.state.gpu_backend_label,
        );
        let title_w: Vec<u16> = content.window_title.encode_utf16().chain([0]).collect();
        let Ok(ah) = CreateWindowExW(
            ex_style,
            cls,
            PCWSTR(title_w.as_ptr()),
            style,
            x,
            y,
            win_w,
            win_h,
            None,
            None,
            hinst,
            None,
        ) else {
            return;
        };

        apply_dwm_theme(ah, ctx.state.theme);
        apply_window_app_icons(ah, ctx.app_icon_big, ctx.app_icon_small);

        let title_font = make_font(((20.0 * scale).round()) as i32, FW_BOLD.0 as i32);
        let ui_font = make_font(((12.5 * scale).round()) as i32, FW_NORMAL.0 as i32);
        let ui_semibold_font = make_font(((12.5 * scale).round()) as i32, FW_SEMIBOLD.0 as i32);
        let small_font = make_font(((11.5 * scale).round()) as i32, FW_NORMAL.0 as i32);

        for (id, label) in [
            (ID_BTN_WEBSITE, content.website_label.as_str()),
            (ID_BTN_GITHUB, content.github_label.as_str()),
            (ID_BTN_COPY_INFO, content.copy_label.as_str()),
            (ID_BTN_SAVE_DIAG, content.diagnostics_label.as_str()),
            (ID_BTN_CLOSE, content.close_label.as_str()),
        ] {
            let label_w: Vec<u16> = label.encode_utf16().chain([0]).collect();
            if let Ok(ch) = CreateWindowExW(
                Default::default(),
                w!("BUTTON"),
                PCWSTR(label_w.as_ptr()),
                WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | BS_OWNERDRAW),
                0,
                0,
                10,
                10,
                ah,
                HMENU(id as usize as *mut c_void),
                hinst,
                None,
            ) {
                let _ = SendMessageW(ch, WM_SETFONT, WPARAM(ui_font.0 as usize), LPARAM(0));
            }
        }

        let pal = AboutPalette::for_theme(ctx.state.theme);
        let st = Box::new(AboutWindowState {
            editor_hwnd: ctx.editor_hwnd,
            shared: Arc::clone(&ctx.about_shared),
            theme: ctx.state.theme,
            content,
            status_line: None,
            scale,
            bg_brush: CreateSolidBrush(COLORREF(pal.bg)),
            title_font,
            ui_font,
            ui_semibold_font,
            small_font,
        });
        st.sync_button_names(ah);
        st.layout_children(ah);
        let raw = Box::into_raw(st);
        SetWindowLongPtrW(ah, GWLP_USERDATA, raw as isize);

        ctx.about_hwnd = Some(ah);
        let _ = ShowWindow(ah, SW_SHOW);
        let _ = SetForegroundWindow(ah);
        focus_about_initial_button(ah);
    }
}

unsafe fn focus_about_initial_button(hwnd: HWND) {
    if let Ok(btn) = GetDlgItem(hwnd, i32::from(ID_BTN_CLOSE)) {
        let _ = SetFocus(btn);
    } else {
        let _ = SetFocus(hwnd);
    }
}

pub(super) fn sync_about_window_theme(ctx: &EditorWindowCtx) {
    if let Ok(mut guard) = ctx.about_shared.lock() {
        guard.theme = ctx.state.theme;
    }
    if let Some(ah) = ctx.about_hwnd {
        unsafe {
            let _ = SendMessageW(ah, WM_ABOUT_REFRESH, WPARAM(0), LPARAM(0));
        }
    }
}

pub(super) fn sync_about_window_locale(ctx: &EditorWindowCtx) {
    if let Ok(mut guard) = ctx.about_shared.lock() {
        guard.locale = ctx.state.locale.clone();
    }
    if let Some(ah) = ctx.about_hwnd {
        unsafe {
            let _ = SendMessageW(ah, WM_ABOUT_REFRESH, WPARAM(0), LPARAM(0));
        }
    }
}

pub(super) fn set_about_window_status(ctx: &EditorWindowCtx, msg: String) {
    if let Ok(mut guard) = ctx.about_shared.lock() {
        guard.status_line = Some(msg);
    }
    if let Some(ah) = ctx.about_hwnd {
        unsafe {
            let _ = SendMessageW(ah, WM_ABOUT_REFRESH, WPARAM(0), LPARAM(0));
        }
    }
}

/// Close the About window cleanly when `Esc` is pressed while it or any of its child buttons
/// has keyboard focus. Returns `true` if the message was consumed.
pub(super) fn handle_escape_if_targeted(ctx: &EditorWindowCtx, msg_hwnd: HWND) -> bool {
    let Some(ah) = ctx.about_hwnd else {
        return false;
    };
    unsafe {
        if !IsWindowVisible(ah).as_bool() {
            return false;
        }
        let root = GetAncestor(msg_hwnd, GA_ROOT);
        if msg_hwnd == ah || root == ah {
            let _ = ShowWindow(ah, SW_HIDE);
            return true;
        }
    }
    false
}

/// Route standard Win32 dialog keyboard navigation (`Tab`, `Shift+Tab`, `Space`, `Enter`)
/// when the About window or one of its child buttons has focus.
pub(super) fn handle_dialog_message_if_targeted(ctx: &EditorWindowCtx, msg: &MSG) -> bool {
    let Some(ah) = ctx.about_hwnd else {
        return false;
    };
    unsafe {
        if !IsWindowVisible(ah).as_bool() {
            return false;
        }
        let root = GetAncestor(msg.hwnd, GA_ROOT);
        if msg.hwnd == ah || root == ah {
            return IsDialogMessageW(ah, msg).as_bool();
        }
    }
    false
}

unsafe extern "system" fn about_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AboutWindowState;

    match msg {
        WM_ABOUT_REFRESH => {
            if !ptr.is_null() {
                let st = &mut *ptr;
                if wparam.0 >= 96 {
                    st.update_scale(hwnd, (wparam.0 as f32) / 96.0);
                }
                st.sync_from_shared(hwnd);
                st.layout_children(hwnd);
            }
            LRESULT(0)
        }
        WM_DPICHANGED => {
            if !ptr.is_null() {
                let st = &mut *ptr;
                let new_dpi = ((wparam.0 & 0xFFFF) as u32).max(96);
                st.update_scale(hwnd, (new_dpi as f32) / 96.0);
                if lparam.0 != 0 {
                    let suggested = &*(lparam.0 as *const RECT);
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        suggested.left,
                        suggested.top,
                        suggested.right - suggested.left,
                        suggested.bottom - suggested.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
            }
            LRESULT(0)
        }
        WM_SETCURSOR => {
            if !ptr.is_null() && (lparam.0 & 0xffff) as u32 == HTCLIENT {
                let target = HWND(wparam.0 as *mut c_void);
                if target != hwnd {
                    let ctl_id = GetDlgCtrlID(target) as u16;
                    if matches!(
                        ctl_id,
                        ID_BTN_WEBSITE
                            | ID_BTN_GITHUB
                            | ID_BTN_COPY_INFO
                            | ID_BTN_SAVE_DIAG
                            | ID_BTN_CLOSE
                    ) {
                        apply_native_cursor(NativeCursorKind::Hand);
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
                st.paint(hwnd, hdc);
            }
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_SIZE => {
            if !ptr.is_null() {
                let st = &*ptr;
                st.layout_children(hwnd);
                let _ = InvalidateRect(hwnd, None, true);
            }
            LRESULT(0)
        }
        WM_KEYDOWN if wparam.0 as u16 == VK_ESCAPE.0 => {
            let _ = ShowWindow(hwnd, SW_HIDE);
            LRESULT(0)
        }
        WM_COMMAND => {
            if !ptr.is_null() {
                let st = &mut *ptr;
                let mut ctl_id = (wparam.0 & 0xFFFF) as u16;
                let notify = ((wparam.0 >> 16) & 0xFFFF) as u16;
                if ctl_id == IDCANCEL.0 as u16 {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                    return LRESULT(0);
                }
                if ctl_id == IDOK.0 as u16 {
                    let focused = GetFocus();
                    if !focused.0.is_null() && GetAncestor(focused, GA_ROOT) == hwnd {
                        ctl_id = GetDlgCtrlID(focused) as u16;
                    }
                } else if notify != BN_CLICKED {
                    return LRESULT(0);
                }
                match ctl_id {
                    ID_BTN_WEBSITE => {
                        let _ = open_url_in_browser(hwnd, ABOUT_WEBSITE_URL);
                    }
                    ID_BTN_GITHUB => {
                        let _ = open_url_in_browser(hwnd, ABOUT_GITHUB_URL);
                    }
                    ID_BTN_COPY_INFO => {
                        let info = format_about_clipboard_info(
                            crate::settings_store::APP_VERSION,
                            std::env::consts::ARCH,
                            &st.content.gpu_value,
                        );
                        if let Ok(mut cb) = arboard::Clipboard::new() {
                            if cb.set_text(info).is_ok() {
                                st.status_line = Some(st.content.copied_feedback.clone());
                                if let Ok(mut guard) = st.shared.lock() {
                                    guard.status_line = st.status_line.clone();
                                }
                                let _ = InvalidateRect(hwnd, None, true);
                            }
                        }
                    }
                    ID_BTN_SAVE_DIAG => {
                        let _ = PostMessageW(
                            st.editor_hwnd,
                            WM_ABOUT_SAVE_DIAGNOSTICS,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                    ID_BTN_CLOSE => {
                        let _ = ShowWindow(hwnd, SW_HIDE);
                    }
                    _ => {}
                }
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = ShowWindow(hwnd, SW_HIDE);
            LRESULT(0)
        }
        WM_NCDESTROY => {
            if !ptr.is_null() {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Box::from_raw(ptr));
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_about_routes_to_editor_only_when_editor_is_visible_and_not_minimized() {
        assert_eq!(
            choose_about_window_target(true, false),
            AboutWindowTarget::EditorModal
        );
        assert_eq!(
            choose_about_window_target(true, true),
            AboutWindowTarget::StandaloneWindow
        );
        assert_eq!(
            choose_about_window_target(false, false),
            AboutWindowTarget::StandaloneWindow
        );
        assert_eq!(
            choose_about_window_target(false, true),
            AboutWindowTarget::StandaloneWindow
        );
    }

    #[test]
    fn about_content_and_clipboard_info_format_cleanly_across_locales() {
        let en = AboutDialogContent::for_locale("en", "3.0.0-rc.18", "x86_64", "D3D11 + D2D");
        assert_eq!(en.window_title, "About OpenScreen");
        assert_eq!(en.version_badge, "v3.0.0-rc.18");
        assert!(en.platform_label.contains("windows/x86_64"));
        assert_eq!(en.gpu_value, "D3D11 + D2D");
        assert!(en.license_text.contains("MIT"));
        assert!(!en.rtl);

        let fr = AboutDialogContent::for_locale("fr", "3.0.0-rc.18", "x86_64", "D3D11 + D2D");
        assert_eq!(fr.window_title, "À propos d’OpenScreen");
        assert_eq!(fr.diagnostics_label, "Enregistrer les diagnostics");
        assert_eq!(fr.close_label, "Fermer");
        assert!(!fr.rtl);

        let fa = AboutDialogContent::for_locale("fa", "3.0.0-rc.18", "x86_64", "D3D11 + D2D");
        assert_eq!(fa.window_title, "دربارهٔ OpenScreen");
        assert!(fa.rtl);

        let clip = format_about_clipboard_info("3.0.0-rc.18", "x86_64", "D3D11 + D2D");
        assert!(clip.contains("OpenScreen v3.0.0-rc.18"));
        assert!(clip.contains("OS: Windows (x86_64)"));
        assert!(clip.contains("GPU: D3D11 + D2D"));
        assert!(clip.contains("MIT"));
    }
}
