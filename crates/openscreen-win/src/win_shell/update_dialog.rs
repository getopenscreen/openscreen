//! Standalone themed Win32 "Check for Updates" feedback window (`win_shell/update_dialog.rs`).
//!
//! Opens immediately in the foreground on any manual "Check for Updates" click (Tray, HUD Device
//! Settings, or Editor App Menu) and updates live in-place when the background worker finishes.
//! Never opens `editor_hwnd`, and never pops for silent periodic background checks.

use std::ffi::c_void;
use std::sync::{Arc, Mutex};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreatePen, CreateSolidBrush, DeleteObject, DrawTextW, Ellipse,
    EndPaint, FillRect, GetStockObject, InvalidateRect, RoundRect, SelectObject, SetBkColor,
    SetBkMode, SetTextColor, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET,
    DEFAULT_PITCH, DT_CENTER, DT_END_ELLIPSIS, DT_NOPREFIX, DT_RTLREADING, DT_SINGLELINE,
    DT_VCENTER, FF_DONTCARE, FW_NORMAL, FW_SEMIBOLD, HBRUSH, HDC, HFONT, HGDIOBJ, NULL_BRUSH,
    OUT_DEFAULT_PRECIS, PAINTSTRUCT, PS_SOLID, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Accessibility::NotifyWinEvent;
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, ODS_FOCUS, ODS_SELECTED};
use windows::Win32::UI::HiDpi::AdjustWindowRectExForDpi;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus, VK_ESCAPE};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetAncestor, GetClientRect, GetDlgCtrlID, GetDlgItem,
    GetWindowLongPtrW, GetWindowLongW, IsDialogMessageW, IsWindowVisible, MoveWindow, PostMessageW,
    RegisterClassExW, SendMessageW, SetForegroundWindow, SetWindowLongPtrW, SetWindowLongW,
    SetWindowPos, SetWindowTextW, ShowWindow, CHILDID_SELF, CS_HREDRAW, CS_VREDRAW,
    EVENT_OBJECT_LIVEREGIONCHANGED, EVENT_OBJECT_NAMECHANGE, GA_ROOT, GWL_EXSTYLE, GWL_STYLE,
    GWLP_USERDATA, HMENU, HTCLIENT, HWND_TOPMOST, IDCANCEL, IDOK, MSG, OBJID_CLIENT,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, SW_SHOW,
    WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_CLOSE, WM_COMMAND, WM_CTLCOLORSTATIC, WM_DPICHANGED,
    WM_DRAWITEM, WM_KEYDOWN, WM_NCDESTROY, WM_PAINT, WM_SETCURSOR, WM_SETFONT, WM_SIZE,
    WNDCLASSEXW, WS_CAPTION, WS_CHILD, WS_EX_RTLREADING, WS_EX_TOPMOST, WS_POPUP, WS_SYSMENU,
    WS_TABSTOP, WS_VISIBLE,
};

use super::{
    apply_dwm_theme, apply_native_cursor, apply_window_app_icons,
    monitor_work_area_and_id_at_cursor, open_url_in_browser, EditorWindowCtx,
};
use crate::theme::{is_rtl_locale, ThemeMode};
use crate::ui_model::{cached_locale_bundle, NativeCursorKind};

pub(super) const WM_UPDATE_DIALOG_REFRESH: u32 = WM_APP + 72;
pub(super) const WM_UPDATE_DIALOG_TRIGGER_INSTALL: u32 = WM_APP + 73;
pub(super) const WM_UPDATE_DIALOG_TRIGGER_RETRY: u32 = WM_APP + 74;

const ID_BTN_PRIMARY: u16 = 3201;
const ID_BTN_SECONDARY: u16 = 3202;
const ID_LBL_HEADLINE: u16 = 3203;
const ID_LBL_BODY: u16 = 3204;

const BS_OWNERDRAW: u32 = 0x0000_000B;
const BN_CLICKED: u16 = 0;
const SS_LEFT: u32 = 0x0000_0000;
const SS_RIGHT: u32 = 0x0000_0002;
const SS_NOPREFIX: u32 = 0x0000_0080;

const UPDATE_CLIENT_W_DIP: i32 = 460;
const UPDATE_CLIENT_H_DIP: i32 = 216;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum UpdateDialogState {
    Checking {
        current_version: String,
    },
    UpToDate {
        current_version: String,
    },
    ReadyToInstall {
        current_version: String,
        new_version: String,
    },
    UpdateAvailable {
        current_version: String,
        new_version: String,
        release_url: String,
    },
    ReleasePageOpenFailed {
        current_version: String,
        new_version: String,
        release_url: String,
    },
    InstallBlocked {
        current_version: String,
        new_version: String,
        reason: String,
    },
    Failed {
        error: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UpdateDialogPrimaryAction {
    RestartAndInstall,
    OpenReleasePage,
    Retry,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UpdateBadgeKind {
    Neutral,
    Success,
    Accent,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UpdateDialogView {
    pub window_title: String,
    pub headline: String,
    pub body: String,
    pub primary_action: Option<UpdateDialogPrimaryAction>,
    pub primary_label: Option<String>,
    pub secondary_label: String,
    pub badge_kind: UpdateBadgeKind,
    pub rtl: bool,
}

pub(crate) fn format_update_dialog_view(
    state: &UpdateDialogState,
    locale: &str,
) -> UpdateDialogView {
    let bundle = cached_locale_bundle(locale);
    let en = locale.starts_with("en");
    let fr = locale.starts_with("fr");
    let fa = locale.starts_with("fa");
    let rtl = is_rtl_locale(locale);
    let window_title = bundle
        .get("common.actions.checkForUpdates", "Check for Updates")
        .to_string();
    let close_label = bundle.get("common.actions.close", "Close").to_string();
    let later_label = if fr {
        "Plus tard".to_string()
    } else if fa {
        "بعداً".to_string()
    } else if en {
        "Later".to_string()
    } else {
        close_label.clone()
    };

    match state {
        UpdateDialogState::Checking { current_version } => {
            let headline = if fr {
                "Recherche de mises à jour…".to_string()
            } else if fa {
                "در حال بررسی به‌روزرسانی…".to_string()
            } else if en {
                "Checking for updates…".to_string()
            } else {
                bundle
                    .get(
                        "launch.deviceSettings.checkingForUpdates",
                        "Checking for updates…",
                    )
                    .to_string()
            };
            let body = if fr {
                format!("Version actuelle : v{current_version}")
            } else if fa {
                format!("نسخهٔ فعلی: v{current_version}")
            } else {
                format!("Current version: v{current_version}")
            };
            UpdateDialogView {
                window_title,
                headline,
                body,
                primary_action: None,
                primary_label: None,
                secondary_label: close_label,
                badge_kind: UpdateBadgeKind::Neutral,
                rtl,
            }
        }
        UpdateDialogState::UpToDate { current_version } => {
            let headline = if fr {
                format!("OpenScreen est à jour (v{current_version})")
            } else if en {
                format!("You are up to date (v{current_version})")
            } else {
                bundle
                    .get(
                        "common.updates.current",
                        "You are up to date (v{{currentVersion}})",
                    )
                    .replace("{{currentVersion}}", current_version)
            };
            let body = if fr {
                "Vous utilisez la dernière version disponible.".to_string()
            } else if fa {
                "شما از آخرین نسخهٔ موجود استفاده می‌کنید.".to_string()
            } else {
                "You are running the latest available release.".to_string()
            };
            UpdateDialogView {
                window_title,
                headline,
                body,
                primary_action: None,
                primary_label: None,
                secondary_label: close_label,
                badge_kind: UpdateBadgeKind::Success,
                rtl,
            }
        }
        UpdateDialogState::ReadyToInstall {
            current_version,
            new_version,
        } => {
            let headline = if fr {
                format!("Mise à jour prête : v{new_version} (version actuelle v{current_version})")
            } else if en {
                format!("Update ready: v{new_version} (current v{current_version})")
            } else {
                bundle
                    .get(
                        "common.updates.readyToInstall",
                        "Update ready: v{{latestVersion}} (current v{{currentVersion}})",
                    )
                    .replace("{{latestVersion}}", new_version)
                    .replace("{{currentVersion}}", current_version)
            };
            let body = if fr {
                "Redémarrez OpenScreen pour terminer l'installation. Vos enregistrements et projets sont conservés.".to_string()
            } else if fa {
                "برای پایان نصب، OpenScreen را دوباره اجرا کنید. ضبط‌ها و پروژه‌های شما حفظ می‌شوند.".to_string()
            } else {
                "Restart OpenScreen to finish installing. Your recordings and projects are preserved.".to_string()
            };
            let primary_label = if fr {
                "Redémarrer et installer".to_string()
            } else if en {
                "Restart & Install".to_string()
            } else {
                bundle
                    .get("common.actions.restartNow", "Restart & Install")
                    .to_string()
            };
            UpdateDialogView {
                window_title,
                headline,
                body,
                primary_action: Some(UpdateDialogPrimaryAction::RestartAndInstall),
                primary_label: Some(primary_label),
                secondary_label: later_label,
                badge_kind: UpdateBadgeKind::Accent,
                rtl,
            }
        }
        UpdateDialogState::UpdateAvailable {
            current_version,
            new_version,
            ..
        } => {
            let headline = if fr {
                format!("Mise à jour disponible : v{new_version}")
            } else if en {
                format!("Update available: v{new_version}")
            } else {
                bundle
                    .get(
                        "common.updates.available",
                        "Update available: v{{latestVersion}}",
                    )
                    .replace("{{latestVersion}}", new_version)
                    .replace("{{currentVersion}}", current_version)
            };
            let body = if fr {
                format!(
                    "Version actuelle : v{current_version}. Ouvrez la page de téléchargement pour installer la mise à jour."
                )
            } else if fa {
                format!(
                    "نسخهٔ فعلی: v{current_version}. برای دریافت نسخهٔ جدید، صفحهٔ انتشار را باز کنید."
                )
            } else {
                format!(
                    "Current version: v{current_version}. Open the release page to download the update."
                )
            };
            let primary_label = if fr {
                "Ouvrir la page de téléchargement".to_string()
            } else if en {
                "Open Release Page".to_string()
            } else {
                bundle
                    .get("common.actions.viewRelease", "Open Release Page")
                    .to_string()
            };
            UpdateDialogView {
                window_title,
                headline,
                body,
                primary_action: Some(UpdateDialogPrimaryAction::OpenReleasePage),
                primary_label: Some(primary_label),
                secondary_label: later_label,
                badge_kind: UpdateBadgeKind::Accent,
                rtl,
            }
        }
        UpdateDialogState::ReleasePageOpenFailed {
            current_version,
            new_version,
            release_url,
        } => {
            let headline = if fr {
                "Impossible d'ouvrir la page de téléchargement dans le navigateur".to_string()
            } else if fa {
                "باز کردن صفحهٔ انتشار در مرورگر ممکن نشد".to_string()
            } else {
                "Could not open release page in browser".to_string()
            };
            let body = if fr {
                format!(
                    "La mise à jour v{new_version} (actuelle v{current_version}) est disponible sur {release_url}."
                )
            } else if fa {
                format!(
                    "نسخهٔ v{new_version} (فعلی v{current_version}) در نشانی {release_url} در دسترس است."
                )
            } else {
                format!(
                    "Update v{new_version} (current v{current_version}) is available at {release_url}."
                )
            };
            let primary_label = if fr {
                "Ouvrir la page de téléchargement".to_string()
            } else if en {
                "Open Release Page".to_string()
            } else {
                bundle
                    .get("common.actions.viewRelease", "Open Release Page")
                    .to_string()
            };
            UpdateDialogView {
                window_title,
                headline,
                body,
                primary_action: Some(UpdateDialogPrimaryAction::OpenReleasePage),
                primary_label: Some(primary_label),
                secondary_label: later_label,
                badge_kind: UpdateBadgeKind::Error,
                rtl,
            }
        }
        UpdateDialogState::InstallBlocked {
            current_version,
            new_version,
            reason,
        } => {
            let body = if !new_version.is_empty() {
                if fr {
                    format!(
                        "La mise à jour v{new_version} (version actuelle v{current_version}) est prête. Terminez l'action en cours puis réessayez."
                    )
                } else if fa {
                    format!(
                        "به‌روزرسانی v{new_version} (نسخهٔ فعلی v{current_version}) آماده است. پس از رفع مانع دوباره تلاش کنید."
                    )
                } else {
                    format!(
                        "Update v{new_version} (current v{current_version}) is ready. Finish up and click Restart & Install again."
                    )
                }
            } else if fr {
                "Terminez l'action en cours puis cliquez à nouveau sur Redémarrer et installer."
                    .to_string()
            } else if fa {
                "پس از رفع مانع دوباره روی نصب و راه‌اندازی دوباره کلیک کنید.".to_string()
            } else {
                "Finish up and click Restart & Install again.".to_string()
            };
            let primary_label = if fr {
                "Redémarrer et installer".to_string()
            } else if en {
                "Restart & Install".to_string()
            } else {
                bundle
                    .get("common.actions.restartNow", "Restart & Install")
                    .to_string()
            };
            UpdateDialogView {
                window_title,
                headline: reason.clone(),
                body,
                primary_action: Some(UpdateDialogPrimaryAction::RestartAndInstall),
                primary_label: Some(primary_label),
                secondary_label: later_label,
                badge_kind: UpdateBadgeKind::Error,
                rtl,
            }
        }
        UpdateDialogState::Failed { error } => {
            let headline = if fr {
                format!("Recherche de mises à jour impossible : {error}")
            } else if en {
                format!("Update check failed: {error}")
            } else {
                format!(
                    "{}: {error}",
                    bundle.get("common.updates.failed", "Update check failed")
                )
            };
            let body = if fr {
                "Vérifiez votre connexion Internet puis réessayez.".to_string()
            } else if fa {
                "اتصال اینترنت خود را بررسی کرده و دوباره تلاش کنید.".to_string()
            } else {
                "Check your internet connection and try again.".to_string()
            };
            let primary_label = if fr {
                "Réessayer".to_string()
            } else if en {
                "Retry".to_string()
            } else {
                bundle
                    .get("common.actions.tryAgain", "Retry")
                    .to_string()
            };
            UpdateDialogView {
                window_title,
                headline,
                body,
                primary_action: Some(UpdateDialogPrimaryAction::Retry),
                primary_label: Some(primary_label),
                secondary_label: close_label,
                badge_kind: UpdateBadgeKind::Error,
                rtl,
            }
        }
    }
}

#[derive(Clone, Copy)]
struct UpdatePalette {
    bg: u32,
    btn_bg: u32,
    btn_pressed: u32,
    border: u32,
    accent_bg: u32,
    accent_pressed: u32,
    accent_fg: u32,
    fg: u32,
    muted: u32,
    error_fg: u32,
}

impl UpdatePalette {
    const fn for_theme(theme: ThemeMode) -> Self {
        match theme {
            ThemeMode::Dark => Self {
                bg: 0x001c_1714,             // #14171c
                btn_bg: 0x0032_2924,         // #242932
                btn_pressed: 0x0041_362e,    // #2e3641
                border: 0x0048_3d35,         // #353d48
                accent_bg: 0x0065_9c00,      // #009c65
                accent_pressed: 0x0052_8000, // #008052
                accent_fg: 0x000d_0908,      // #08090d
                fg: 0x00ef_e9e6,             // #e6e9ef
                muted: 0x00a8_9e94,          // #949ea8
                error_fg: 0x0071_71f8,       // #f87171
            },
            ThemeMode::Light => Self {
                bg: 0x00fc_faf8,             // #f8fafc
                btn_bg: 0x00ff_ffff,         // #ffffff
                btn_pressed: 0x00e8_e2dc,    // #dce2e8
                border: 0x00dd_d3c9,         // #c9d3dd
                accent_bg: 0x0065_9c00,      // #009c65
                accent_pressed: 0x0052_8000, // #008052
                accent_fg: 0x00ff_ffff,      // #ffffff
                fg: 0x002a_170f,             // #0f172a
                muted: 0x0074_6455,          // #556474
                error_fg: 0x0026_26dc,       // #dc2626
            },
        }
    }
}

pub(super) struct UpdateDialogShared {
    pub theme: ThemeMode,
    pub locale: String,
    pub state: UpdateDialogState,
}

struct UpdateDialogWindowState {
    editor_hwnd: HWND,
    shared: Arc<Mutex<UpdateDialogShared>>,
    theme: ThemeMode,
    locale: String,
    state: UpdateDialogState,
    view: UpdateDialogView,
    scale: f32,
    bg_brush: HBRUSH,
    headline_font: HFONT,
    ui_font: HFONT,
    ui_semibold_font: HFONT,
}

impl UpdateDialogWindowState {
    fn palette(&self) -> UpdatePalette {
        UpdatePalette::for_theme(self.theme)
    }

    fn s(&self, dip: i32) -> i32 {
        ((dip as f32) * self.scale).round() as i32
    }

    unsafe fn rebuild_brushes(&mut self) {
        if !self.bg_brush.is_invalid() {
            let _ = DeleteObject(self.bg_brush);
        }
        self.bg_brush = CreateSolidBrush(COLORREF(self.palette().bg));
    }

    unsafe fn rebuild_fonts(&mut self, hwnd: HWND) {
        for font in [self.headline_font, self.ui_font, self.ui_semibold_font] {
            if !font.is_invalid() {
                let _ = DeleteObject(HGDIOBJ(font.0));
            }
        }
        self.headline_font = make_font(((14.0 * self.scale).round()) as i32, FW_SEMIBOLD.0 as i32);
        self.ui_font = make_font(((12.5 * self.scale).round()) as i32, FW_NORMAL.0 as i32);
        self.ui_semibold_font =
            make_font(((12.5 * self.scale).round()) as i32, FW_SEMIBOLD.0 as i32);
        if let Ok(ch) = GetDlgItem(hwnd, i32::from(ID_LBL_HEADLINE)) {
            let _ = SendMessageW(
                ch,
                WM_SETFONT,
                WPARAM(self.headline_font.0 as usize),
                LPARAM(0),
            );
        }
        for id in [ID_LBL_BODY, ID_BTN_PRIMARY, ID_BTN_SECONDARY] {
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

    unsafe fn sync_button_names(&self, hwnd: HWND, notify_live_change: bool) {
        let labels = [
            (ID_LBL_HEADLINE, self.view.headline.as_str()),
            (ID_LBL_BODY, self.view.body.as_str()),
        ];
        for (id, text) in labels {
            if let Ok(ch) = GetDlgItem(hwnd, i32::from(id)) {
                let style = GetWindowLongW(ch, GWL_STYLE) as u32;
                let align_bits = if self.view.rtl { SS_RIGHT } else { SS_LEFT };
                let desired_style = (style & !0x1F) | align_bits | SS_NOPREFIX;
                if desired_style != style {
                    SetWindowLongW(ch, GWL_STYLE, desired_style as i32);
                }
                let ex_style = GetWindowLongW(ch, GWL_EXSTYLE) as u32;
                let desired_ex = if self.view.rtl {
                    ex_style | WS_EX_RTLREADING.0
                } else {
                    ex_style & !WS_EX_RTLREADING.0
                };
                if desired_ex != ex_style {
                    SetWindowLongW(ch, GWL_EXSTYLE, desired_ex as i32);
                }
                if desired_style != style || desired_ex != ex_style {
                    let _ = SetWindowPos(
                        ch,
                        None,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                    );
                }
                set_window_text_str(ch, text);
                if notify_live_change && IsWindowVisible(hwnd).as_bool() {
                    NotifyWinEvent(
                        EVENT_OBJECT_NAMECHANGE,
                        ch,
                        OBJID_CLIENT.0,
                        CHILDID_SELF as i32,
                    );
                    NotifyWinEvent(
                        EVENT_OBJECT_LIVEREGIONCHANGED,
                        ch,
                        OBJID_CLIENT.0,
                        CHILDID_SELF as i32,
                    );
                }
            }
        }
        let buttons = [
            (
                ID_BTN_PRIMARY,
                self.view.primary_label.as_deref().unwrap_or(""),
            ),
            (ID_BTN_SECONDARY, self.view.secondary_label.as_str()),
        ];
        for (id, label) in buttons {
            if let Ok(ch) = GetDlgItem(hwnd, i32::from(id)) {
                set_window_text_str(ch, label);
            }
        }
    }

    unsafe fn focus_visible_button(&self, hwnd: HWND) {
        let preferred = if self.view.primary_action.is_some() {
            ID_BTN_PRIMARY
        } else {
            ID_BTN_SECONDARY
        };
        if let Ok(btn) = GetDlgItem(hwnd, i32::from(preferred)) {
            if IsWindowVisible(btn).as_bool() {
                let _ = SetFocus(btn);
                return;
            }
        }
        if let Ok(btn) = GetDlgItem(hwnd, i32::from(ID_BTN_SECONDARY)) {
            let _ = SetFocus(btn);
        } else {
            let _ = SetFocus(hwnd);
        }
    }

    unsafe fn sync_from_shared(&mut self, hwnd: HWND) {
        let prev_headline = self.view.headline.clone();
        let prev_body = self.view.body.clone();
        if let Ok(guard) = self.shared.lock() {
            self.theme = guard.theme;
            self.locale = guard.locale.clone();
            self.state = guard.state.clone();
        }
        self.view = format_update_dialog_view(&self.state, &self.locale);
        let text_changed = self.view.headline != prev_headline || self.view.body != prev_body;
        apply_dwm_theme(hwnd, self.theme);
        self.rebuild_brushes();
        set_window_text_str(hwnd, &self.view.window_title);
        self.sync_button_names(hwnd, text_changed);
        self.layout_children(hwnd);
        let focused = GetFocus();
        if !focused.0.is_null()
            && (focused == hwnd
                || (GetAncestor(focused, GA_ROOT) == hwnd && !IsWindowVisible(focused).as_bool()))
        {
            self.focus_visible_button(hwnd);
        }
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
        let dot_sz = self.s(10);
        let text_inset = dot_sz + self.s(10);
        let hl_x = if self.view.rtl { pad } else { pad + text_inset };
        let hl_w = (iw - text_inset).max(self.s(160));
        if let Ok(ch) = GetDlgItem(hwnd, i32::from(ID_LBL_HEADLINE)) {
            let _ = MoveWindow(ch, hl_x, self.s(22), hl_w, self.s(64), true);
        }
        if let Ok(ch) = GetDlgItem(hwnd, i32::from(ID_LBL_BODY)) {
            let _ = MoveWindow(ch, pad, self.s(92), iw, self.s(54), true);
        }
        let fy = (crc.bottom - self.s(54)).max(self.s(146));
        let fh = self.s(34);
        let gap = self.s(10);

        if self.view.primary_action.is_some() {
            let primary_w = match self.view.primary_action {
                Some(UpdateDialogPrimaryAction::Retry) => self.s(128),
                Some(UpdateDialogPrimaryAction::OpenReleasePage) => self.s(220),
                Some(UpdateDialogPrimaryAction::RestartAndInstall) => self.s(196),
                None => self.s(140),
            }
            .min(iw - self.s(110));
            let secondary_w = self.s(104);
            let px = pad + iw - primary_w;
            let sx = (px - gap - secondary_w).max(pad);
            if let Ok(ch) = GetDlgItem(hwnd, i32::from(ID_BTN_PRIMARY)) {
                let _ = MoveWindow(ch, px, fy, primary_w, fh, true);
                let _ = ShowWindow(ch, SW_SHOW);
            }
            if let Ok(ch) = GetDlgItem(hwnd, i32::from(ID_BTN_SECONDARY)) {
                let _ = MoveWindow(ch, sx, fy, secondary_w, fh, true);
                let _ = ShowWindow(ch, SW_SHOW);
            }
        } else {
            if let Ok(ch) = GetDlgItem(hwnd, i32::from(ID_BTN_PRIMARY)) {
                let _ = ShowWindow(ch, SW_HIDE);
            }
            let close_w = self.s(108);
            if let Ok(ch) = GetDlgItem(hwnd, i32::from(ID_BTN_SECONDARY)) {
                let _ = MoveWindow(ch, pad + iw - close_w, fy, close_w, fh, true);
                let _ = ShowWindow(ch, SW_SHOW);
            }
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

        // Status indicator dot next to headline
        let dot_sz = self.s(10);
        let dot_col = match self.view.badge_kind {
            UpdateBadgeKind::Neutral => pal.muted,
            UpdateBadgeKind::Success | UpdateBadgeKind::Accent => pal.accent_bg,
            UpdateBadgeKind::Error => pal.error_fg,
        };
        let dot_x = if self.view.rtl {
            pad + iw - dot_sz
        } else {
            pad
        };
        let dot_y = self.s(28);
        let dot_brush = CreateSolidBrush(COLORREF(dot_col));
        let dot_pen = CreatePen(PS_SOLID, 1, COLORREF(dot_col));
        let prev_b = SelectObject(hdc, HGDIOBJ(dot_brush.0));
        let prev_p = SelectObject(hdc, HGDIOBJ(dot_pen.0));
        let _ = Ellipse(hdc, dot_x, dot_y, dot_x + dot_sz, dot_y + dot_sz);
        let _ = SelectObject(hdc, prev_b);
        let _ = SelectObject(hdc, prev_p);
        let _ = DeleteObject(dot_brush);
        let _ = DeleteObject(dot_pen);
    }

    unsafe fn draw_owner_button(&self, dis: &DRAWITEMSTRUCT) {
        let pal = self.palette();
        let id = dis.CtlID as u16;
        let pressed = (dis.itemState.0 & ODS_SELECTED.0) != 0;
        let focused = (dis.itemState.0 & ODS_FOCUS.0) != 0;
        let is_primary =
            id == ID_BTN_PRIMARY || (id == ID_BTN_SECONDARY && self.view.primary_action.is_none());
        let label = match id {
            ID_BTN_PRIMARY => self.view.primary_label.as_deref().unwrap_or(""),
            ID_BTN_SECONDARY => self.view.secondary_label.as_str(),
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
                pal.accent_bg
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
            left: dis.rcItem.left + self.s(8),
            top: dis.rcItem.top,
            right: dis.rcItem.right - self.s(8),
            bottom: dis.rcItem.bottom,
        };
        let rtl_flag = if self.view.rtl {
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

impl Drop for UpdateDialogWindowState {
    fn drop(&mut self) {
        unsafe {
            for obj in [
                HGDIOBJ(self.bg_brush.0),
                HGDIOBJ(self.headline_font.0),
                HGDIOBJ(self.ui_font.0),
                HGDIOBJ(self.ui_semibold_font.0),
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
    let win_h = (rc.bottom - rc.top).max(160);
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

/// Immediately open (or foreground) the standalone Check-for-Updates dialog with `initial_state`.
pub(super) fn show_update_dialog(ctx: &mut EditorWindowCtx, initial_state: UpdateDialogState) {
    if let Ok(mut guard) = ctx.update_dialog_shared.lock() {
        guard.theme = ctx.state.theme;
        guard.locale = ctx.state.locale.clone();
        guard.state = initial_state.clone();
    }

    let style = WS_POPUP | WS_CAPTION | WS_SYSMENU;
    let ex_style = WS_EX_TOPMOST;
    let (x, y, win_w, win_h, scale) =
        centered_window_rect(UPDATE_CLIENT_W_DIP, UPDATE_CLIENT_H_DIP, style, ex_style);

    if let Some(uh) = ctx.update_dialog_hwnd {
        let target_dpi = (scale * 96.0).round().max(96.0) as usize;
        unsafe {
            let _ = SendMessageW(uh, WM_UPDATE_DIALOG_REFRESH, WPARAM(target_dpi), LPARAM(0));
            let _ = SetWindowPos(uh, HWND_TOPMOST, x, y, win_w, win_h, SWP_NOACTIVATE);
            let _ = ShowWindow(uh, SW_SHOW);
            let _ = SetForegroundWindow(uh);
            let ptr = GetWindowLongPtrW(uh, GWLP_USERDATA) as *const UpdateDialogWindowState;
            if !ptr.is_null() {
                (*ptr).focus_visible_button(uh);
            } else {
                let _ = SetFocus(uh);
            }
        }
        return;
    }

    let cls = w!("OpenScreenNativeUpdateDialog");
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(update_dialog_wnd_proc),
            hInstance: hinst.into(),
            hIcon: ctx.app_icon_big,
            hIconSm: ctx.app_icon_small,
            hbrBackground: HBRUSH(std::ptr::null_mut()),
            lpszClassName: cls,
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc);

        let view = format_update_dialog_view(&initial_state, &ctx.state.locale);
        let title_w: Vec<u16> = view.window_title.encode_utf16().chain([0]).collect();
        let Ok(uh) = CreateWindowExW(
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

        apply_dwm_theme(uh, ctx.state.theme);
        apply_window_app_icons(uh, ctx.app_icon_big, ctx.app_icon_small);

        let headline_font = make_font(((14.0 * scale).round()) as i32, FW_SEMIBOLD.0 as i32);
        let ui_font = make_font(((12.5 * scale).round()) as i32, FW_NORMAL.0 as i32);
        let ui_semibold_font = make_font(((12.5 * scale).round()) as i32, FW_SEMIBOLD.0 as i32);

        let static_ex = if view.rtl {
            WS_EX_RTLREADING
        } else {
            Default::default()
        };
        let static_align = if view.rtl { SS_RIGHT } else { SS_LEFT };
        for (id, text, font) in [
            (ID_LBL_HEADLINE, view.headline.as_str(), headline_font),
            (ID_LBL_BODY, view.body.as_str(), ui_font),
        ] {
            let text_w: Vec<u16> = text.encode_utf16().chain([0]).collect();
            if let Ok(ch) = CreateWindowExW(
                static_ex,
                w!("STATIC"),
                PCWSTR(text_w.as_ptr()),
                WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | static_align | SS_NOPREFIX),
                0,
                0,
                10,
                10,
                uh,
                HMENU(id as usize as *mut c_void),
                hinst,
                None,
            ) {
                let _ = SendMessageW(ch, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(0));
            }
        }

        for (id, label) in [
            (ID_BTN_PRIMARY, view.primary_label.as_deref().unwrap_or("")),
            (ID_BTN_SECONDARY, view.secondary_label.as_str()),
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
                uh,
                HMENU(id as usize as *mut c_void),
                hinst,
                None,
            ) {
                let _ = SendMessageW(ch, WM_SETFONT, WPARAM(ui_font.0 as usize), LPARAM(0));
            }
        }

        let pal = UpdatePalette::for_theme(ctx.state.theme);
        let st = Box::new(UpdateDialogWindowState {
            editor_hwnd: ctx.editor_hwnd,
            shared: Arc::clone(&ctx.update_dialog_shared),
            theme: ctx.state.theme,
            locale: ctx.state.locale.clone(),
            state: initial_state,
            view,
            scale,
            bg_brush: CreateSolidBrush(COLORREF(pal.bg)),
            headline_font,
            ui_font,
            ui_semibold_font,
        });
        st.sync_button_names(uh, false);
        st.layout_children(uh);
        let raw = Box::into_raw(st);
        SetWindowLongPtrW(uh, GWLP_USERDATA, raw as isize);

        ctx.update_dialog_hwnd = Some(uh);
        let _ = ShowWindow(uh, SW_SHOW);
        let _ = SetForegroundWindow(uh);
        (*raw).focus_visible_button(uh);
    }
}

pub(super) fn hide_update_dialog(ctx: &EditorWindowCtx) {
    if let Some(uh) = ctx.update_dialog_hwnd {
        unsafe {
            let _ = ShowWindow(uh, SW_HIDE);
        }
    }
}

/// Update the standalone Check-for-Updates dialog live in-place when the worker finishes.
pub(super) fn update_dialog_set_state(ctx: &EditorWindowCtx, next: UpdateDialogState) {
    if let Ok(mut guard) = ctx.update_dialog_shared.lock() {
        guard.theme = ctx.state.theme;
        guard.locale = ctx.state.locale.clone();
        guard.state = next;
    }
    if let Some(uh) = ctx.update_dialog_hwnd {
        unsafe {
            let _ = SendMessageW(uh, WM_UPDATE_DIALOG_REFRESH, WPARAM(0), LPARAM(0));
        }
    }
}

pub(super) fn sync_update_dialog_theme(ctx: &EditorWindowCtx) {
    if let Ok(mut guard) = ctx.update_dialog_shared.lock() {
        guard.theme = ctx.state.theme;
    }
    if let Some(uh) = ctx.update_dialog_hwnd {
        unsafe {
            let _ = SendMessageW(uh, WM_UPDATE_DIALOG_REFRESH, WPARAM(0), LPARAM(0));
        }
    }
}

pub(super) fn sync_update_dialog_locale(ctx: &EditorWindowCtx) {
    if let Ok(mut guard) = ctx.update_dialog_shared.lock() {
        guard.locale = ctx.state.locale.clone();
    }
    if let Some(uh) = ctx.update_dialog_hwnd {
        unsafe {
            let _ = SendMessageW(uh, WM_UPDATE_DIALOG_REFRESH, WPARAM(0), LPARAM(0));
        }
    }
}

/// Close the Check-for-Updates window cleanly when `Esc` is pressed while it or any child button
/// has keyboard focus. Returns `true` if the message was consumed.
pub(super) fn handle_escape_if_targeted(ctx: &EditorWindowCtx, msg_hwnd: HWND) -> bool {
    let Some(uh) = ctx.update_dialog_hwnd else {
        return false;
    };
    unsafe {
        if !IsWindowVisible(uh).as_bool() {
            return false;
        }
        let root = GetAncestor(msg_hwnd, GA_ROOT);
        if msg_hwnd == uh || root == uh {
            let _ = ShowWindow(uh, SW_HIDE);
            return true;
        }
    }
    false
}

/// Route standard Win32 dialog keyboard navigation (`Tab`, `Shift+Tab`, `Space`, `Enter`)
/// when the Check-for-Updates window or one of its child buttons has focus.
pub(super) fn handle_dialog_message_if_targeted(ctx: &EditorWindowCtx, msg: &MSG) -> bool {
    let Some(uh) = ctx.update_dialog_hwnd else {
        return false;
    };
    unsafe {
        if !IsWindowVisible(uh).as_bool() {
            return false;
        }
        let root = GetAncestor(msg.hwnd, GA_ROOT);
        if msg.hwnd == uh || root == uh {
            return IsDialogMessageW(uh, msg).as_bool();
        }
    }
    false
}

unsafe extern "system" fn update_dialog_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut UpdateDialogWindowState;

    match msg {
        WM_UPDATE_DIALOG_REFRESH => {
            if !ptr.is_null() {
                let st = &mut *ptr;
                if wparam.0 >= 96 {
                    st.update_scale(hwnd, (wparam.0 as f32) / 96.0);
                }
                st.sync_from_shared(hwnd);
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
                    if matches!(ctl_id, ID_BTN_PRIMARY | ID_BTN_SECONDARY) {
                        apply_native_cursor(NativeCursorKind::Hand);
                        return LRESULT(1);
                    }
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_CTLCOLORSTATIC => {
            if !ptr.is_null() {
                let st = &*ptr;
                let pal = st.palette();
                let hdc = HDC(wparam.0 as *mut c_void);
                let ctl_hwnd = HWND(lparam.0 as *mut c_void);
                let ctl_id = GetDlgCtrlID(ctl_hwnd) as u16;
                let text_col = if ctl_id == ID_LBL_HEADLINE {
                    if st.view.badge_kind == UpdateBadgeKind::Error {
                        pal.error_fg
                    } else {
                        pal.fg
                    }
                } else {
                    pal.muted
                };
                SetTextColor(hdc, COLORREF(text_col));
                SetBkColor(hdc, COLORREF(pal.bg));
                let _ = SetBkMode(hdc, TRANSPARENT);
                return LRESULT(st.bg_brush.0 as isize);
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
                    ID_BTN_PRIMARY => match st.view.primary_action {
                        Some(UpdateDialogPrimaryAction::RestartAndInstall) => {
                            // Keep dialog visible until the main window confirms readiness;
                            // if recording/unsaved-changes blocks install, the dialog updates
                            // in-place with the rejection reason instead of vanishing silently.
                            let _ = PostMessageW(
                                st.editor_hwnd,
                                WM_UPDATE_DIALOG_TRIGGER_INSTALL,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                        Some(UpdateDialogPrimaryAction::OpenReleasePage) => {
                            let (cur_ver, new_ver, url) = match &st.state {
                                UpdateDialogState::UpdateAvailable {
                                    current_version,
                                    new_version,
                                    release_url,
                                }
                                | UpdateDialogState::ReleasePageOpenFailed {
                                    current_version,
                                    new_version,
                                    release_url,
                                } => (
                                    current_version.clone(),
                                    new_version.clone(),
                                    if release_url.is_empty() {
                                        openscreen_app::updater::DEFAULT_RELEASE_PAGE_URL
                                            .to_string()
                                    } else {
                                        release_url.clone()
                                    },
                                ),
                                _ => (
                                    crate::settings_store::APP_VERSION.to_string(),
                                    String::new(),
                                    openscreen_app::updater::DEFAULT_RELEASE_PAGE_URL.to_string(),
                                ),
                            };
                            if open_url_in_browser(hwnd, &url) {
                                let _ = ShowWindow(hwnd, SW_HIDE);
                            } else {
                                if let Ok(mut guard) = st.shared.lock() {
                                    guard.state = UpdateDialogState::ReleasePageOpenFailed {
                                        current_version: cur_ver,
                                        new_version: new_ver,
                                        release_url: url,
                                    };
                                }
                                st.sync_from_shared(hwnd);
                            }
                        }
                        Some(UpdateDialogPrimaryAction::Retry) => {
                            let _ = PostMessageW(
                                st.editor_hwnd,
                                WM_UPDATE_DIALOG_TRIGGER_RETRY,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                        None => {}
                    },
                    ID_BTN_SECONDARY => {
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
    fn update_dialog_formats_all_states_in_en_fr_and_fa() {
        let checking_en = format_update_dialog_view(
            &UpdateDialogState::Checking {
                current_version: "3.0.0-rc.18".into(),
            },
            "en",
        );
        assert_eq!(checking_en.headline, "Checking for updates…");
        assert_eq!(checking_en.primary_action, None);
        assert_eq!(checking_en.secondary_label, "Close");

        let checking_fr = format_update_dialog_view(
            &UpdateDialogState::Checking {
                current_version: "3.0.0-rc.18".into(),
            },
            "fr",
        );
        assert_eq!(checking_fr.headline, "Recherche de mises à jour…");
        assert_eq!(checking_fr.secondary_label, "Fermer");

        let up_en = format_update_dialog_view(
            &UpdateDialogState::UpToDate {
                current_version: "3.0.0-rc.18".into(),
            },
            "en",
        );
        assert_eq!(up_en.headline, "You are up to date (v3.0.0-rc.18)");
        assert_eq!(up_en.primary_action, None);
        assert_eq!(up_en.secondary_label, "Close");

        let up_fr = format_update_dialog_view(
            &UpdateDialogState::UpToDate {
                current_version: "3.0.0-rc.18".into(),
            },
            "fr",
        );
        assert_eq!(up_fr.headline, "OpenScreen est à jour (v3.0.0-rc.18)");
        assert_eq!(up_fr.secondary_label, "Fermer");

        let ready_en = format_update_dialog_view(
            &UpdateDialogState::ReadyToInstall {
                current_version: "3.0.0-rc.17".into(),
                new_version: "3.0.0-rc.18".into(),
            },
            "en",
        );
        assert_eq!(
            ready_en.headline,
            "Update ready: v3.0.0-rc.18 (current v3.0.0-rc.17)"
        );
        assert_eq!(
            ready_en.primary_action,
            Some(UpdateDialogPrimaryAction::RestartAndInstall)
        );
        assert_eq!(ready_en.primary_label.as_deref(), Some("Restart & Install"));
        assert_eq!(ready_en.secondary_label, "Later");

        let avail_en = format_update_dialog_view(
            &UpdateDialogState::UpdateAvailable {
                current_version: "3.0.0-rc.17".into(),
                new_version: "3.0.0-rc.18".into(),
                release_url: "https://github.com/getopenscreen/openscreen/releases".into(),
            },
            "en",
        );
        assert_eq!(avail_en.headline, "Update available: v3.0.0-rc.18");
        assert_eq!(
            avail_en.primary_action,
            Some(UpdateDialogPrimaryAction::OpenReleasePage)
        );
        assert_eq!(
            avail_en.primary_label.as_deref(),
            Some("Open Release Page")
        );
        assert_eq!(avail_en.secondary_label, "Later");

        let err_en = format_update_dialog_view(
            &UpdateDialogState::Failed {
                error: "network timeout".into(),
            },
            "en",
        );
        assert_eq!(err_en.headline, "Update check failed: network timeout");
        assert_eq!(err_en.primary_action, Some(UpdateDialogPrimaryAction::Retry));
        assert_eq!(err_en.primary_label.as_deref(), Some("Retry"));
        assert_eq!(err_en.secondary_label, "Close");

        let fa = format_update_dialog_view(
            &UpdateDialogState::Checking {
                current_version: "3.0.0-rc.18".into(),
            },
            "fa",
        );
        assert!(fa.rtl);
        assert_eq!(fa.headline, "در حال بررسی به‌روزرسانی…");

        let blocked = format_update_dialog_view(
            &UpdateDialogState::InstallBlocked {
                current_version: "3.0.0-rc.17".into(),
                new_version: "3.0.0-rc.18".into(),
                reason: "Stop recording before installing the update.".into(),
            },
            "en",
        );
        assert_eq!(
            blocked.headline,
            "Stop recording before installing the update."
        );
        assert_eq!(blocked.badge_kind, UpdateBadgeKind::Error);
        assert_eq!(
            blocked.primary_action,
            Some(UpdateDialogPrimaryAction::RestartAndInstall)
        );
        assert_eq!(blocked.primary_label.as_deref(), Some("Restart & Install"));
        assert_eq!(blocked.secondary_label, "Later");

        let browser_err = format_update_dialog_view(
            &UpdateDialogState::ReleasePageOpenFailed {
                current_version: "3.0.0-rc.17".into(),
                new_version: "3.0.0-rc.18".into(),
                release_url: "https://github.com/getopenscreen/openscreen/releases".into(),
            },
            "en",
        );
        assert_eq!(
            browser_err.headline,
            "Could not open release page in browser"
        );
        assert_eq!(browser_err.badge_kind, UpdateBadgeKind::Error);
        assert_eq!(
            browser_err.primary_action,
            Some(UpdateDialogPrimaryAction::OpenReleasePage)
        );
        assert!(browser_err
            .body
            .contains("https://github.com/getopenscreen/openscreen/releases"));
    }
}
