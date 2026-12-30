//! Linux desktop & Wayland shell integration:
//! - Desktop-aware HUD window visibility (`minimize()` on taskbar/dock desktops, `hide()` on Hyprland/tiling/headless, camera `1x1` reduction)
//! - `org.kde.StatusNotifierItem` D-Bus tray icon via pure-Rust `zbus`
//! - `org.freedesktop.portal.GlobalShortcuts` portal via `ashpd`

use std::cell::Cell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::Result;
use ashpd::desktop::global_shortcuts::{GlobalShortcuts, NewShortcut};
use ashpd::WindowIdentifier;
use futures_util::StreamExt;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use openscreen_app::hud_bounds::{
    build_hotkey_notice, hud_default_bounds_for_work_area, should_move_hud_to_cursor_display,
    DisplayWorkArea, HotkeyNoticeKind, HudWindowRect,
};
use openscreen_app::shortcuts_store::{KeyCode, ShortcutActionId, ShortcutBinding, ShortcutMap};
use openscreen_core::keystrokes::{
    DEFAULT_KEYSTROKE_BADGE_DURATION_MS, KEY_MOD_ALT, KEY_MOD_CTRL, KEY_MOD_META, KEY_MOD_SHIFT,
};
use zbus::interface;
use zbus::zvariant::{ObjectPath, OwnedValue, Str, StructureBuilder, Value};

const OFFICIAL_TRAY_PNG: &[u8] = include_bytes!("../../../../public/openscreen.png");
const OFFICIAL_REC_TRAY_PNG: &[u8] = include_bytes!("../../../../public/rec-button.png");

/// Decode an embedded PNG into a compact 32x32 `org.kde.StatusNotifierItem` `IconPixmap` entry
/// `(width, height, big-endian ARGB32 bytes)` so D-Bus payloads stay small (~4 KiB) and crisp.
pub fn decode_sni_pixmap(png_bytes: &'static [u8]) -> Option<(i32, i32, Vec<u8>)> {
    let tex = gtk4::gdk::Texture::from_bytes(&gtk4::glib::Bytes::from_static(png_bytes)).ok()?;
    let src_w = tex.width();
    let src_h = tex.height();
    if src_w <= 0 || src_h <= 0 {
        return None;
    }
    let stride = (src_w as usize) * 4;
    let mut bgra = vec![0u8; stride * (src_h as usize)];
    tex.download(&mut bgra, stride);

    let dst_size: usize = 32;
    let mut argb = Vec::with_capacity(dst_size * dst_size * 4);
    let sw = src_w as usize;
    let sh = src_h as usize;
    for dy in 0..dst_size {
        let y0 = (dy * sh) / dst_size;
        let y1 = (((dy + 1) * sh) / dst_size).max(y0 + 1).min(sh);
        for dx in 0..dst_size {
            let x0 = (dx * sw) / dst_size;
            let x1 = (((dx + 1) * sw) / dst_size).max(x0 + 1).min(sw);
            let mut sum_a: u64 = 0;
            let mut sum_r: u64 = 0;
            let mut sum_g: u64 = 0;
            let mut sum_b: u64 = 0;
            let mut count: u64 = 0;
            for sy in y0..y1 {
                let row = sy * stride;
                for sx in x0..x1 {
                    let off = row + sx * 4;
                    let (b, g, r, a) = if cfg!(target_endian = "little") {
                        (bgra[off], bgra[off + 1], bgra[off + 2], bgra[off + 3])
                    } else {
                        (bgra[off + 3], bgra[off + 2], bgra[off + 1], bgra[off])
                    };
                    sum_a += u64::from(a);
                    sum_r += u64::from(r);
                    sum_g += u64::from(g);
                    sum_b += u64::from(b);
                    count += 1;
                }
            }
            let c = count.max(1);
            argb.extend_from_slice(&[
                (sum_a / c) as u8,
                (sum_r / c) as u8,
                (sum_g / c) as u8,
                (sum_b / c) as u8,
            ]);
        }
    }
    Some((dst_size as i32, dst_size as i32, argb))
}

fn cached_tray_pixmaps(recording: bool) -> Vec<(i32, i32, Vec<u8>)> {
    static IDLE: OnceLock<Option<(i32, i32, Vec<u8>)>> = OnceLock::new();
    static REC: OnceLock<Option<(i32, i32, Vec<u8>)>> = OnceLock::new();
    let cell = if recording {
        REC.get_or_init(|| decode_sni_pixmap(OFFICIAL_REC_TRAY_PNG))
    } else {
        IDLE.get_or_init(|| decode_sni_pixmap(OFFICIAL_TRAY_PNG))
    };
    cell.clone().into_iter().collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DesktopSessionKind {
    Wayland,
    X11,
    Headless,
}

pub fn detect_session_kind() -> DesktopSessionKind {
    let session_type = std::env::var("XDG_SESSION_TYPE").unwrap_or_default();
    if session_type.eq_ignore_ascii_case("wayland") || std::env::var_os("WAYLAND_DISPLAY").is_some()
    {
        DesktopSessionKind::Wayland
    } else if session_type.eq_ignore_ascii_case("x11") || std::env::var_os("DISPLAY").is_some() {
        DesktopSessionKind::X11
    } else {
        DesktopSessionKind::Headless
    }
}

/// Return `true` when the active Linux desktop session has a taskbar or dock where minimizing
/// the floating HUD keeps an app icon visible for easy re-opening, and `false` on headless
/// environments, Hyprland, or tiling window managers where unmapping (`hide`) is required.
pub fn desktop_supports_taskbar_minimize(
    session: DesktopSessionKind,
    desktop_env: &str,
    hyprland: bool,
) -> bool {
    if hyprland || matches!(session, DesktopSessionKind::Headless) {
        return false;
    }

    let mut has_standard_shell = false;
    for raw in desktop_env.split([':', ';', ',', '/', ' ', '\t']) {
        let token = raw.trim().to_ascii_lowercase();
        if token.is_empty() {
            continue;
        }
        let stripped = token.strip_prefix("x-").unwrap_or(&token);
        for part in std::iter::once(stripped).chain(stripped.split(['-', '_'])) {
            if matches!(
                part,
                "hyprland"
                    | "sway"
                    | "swayfx"
                    | "i3"
                    | "i3wm"
                    | "bspwm"
                    | "dwm"
                    | "river"
                    | "niri"
                    | "qtile"
                    | "awesome"
                    | "awesomewm"
                    | "xmonad"
                    | "herbstluftwm"
            ) {
                return false;
            }
            if matches!(
                part,
                "gnome"
                    | "kde"
                    | "plasma"
                    | "plasmawayland"
                    | "xfce"
                    | "xfce4"
                    | "cinnamon"
                    | "mate"
                    | "budgie"
                    | "lxqt"
                    | "lxde"
                    | "cosmic"
                    | "pantheon"
                    | "unity"
                    | "unity7"
            ) {
                has_standard_shell = true;
            }
        }
    }

    has_standard_shell || matches!(session, DesktopSessionKind::X11)
}

/// Inspect the current process environment (`XDG_CURRENT_DESKTOP`, `DESKTOP_SESSION`, and
/// Hyprland IPC gating) to decide whether user-initiated HUD hide should minimize to the
/// taskbar/dock or unmap.
pub fn current_desktop_supports_taskbar_minimize(session: DesktopSessionKind) -> bool {
    let xdg = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    let sess = std::env::var("DESKTOP_SESSION").unwrap_or_default();
    let combined = match (xdg.trim().is_empty(), sess.trim().is_empty()) {
        (false, false) => format!("{xdg}:{sess}"),
        (false, true) => xdg,
        (true, false) => sess,
        (true, true) => String::new(),
    };
    desktop_supports_taskbar_minimize(session, &combined, crate::hyprland::runs_under_hyprland())
}

/// Wayland-safe HUD visibility policy:
/// - Internal hides (`hide_bar()` for Open Studio, recording start, contract tests) always
///   unmap via `HudWindowCommand::Hide` (`set_visible(false)`).
/// - User-initiated hides (`hide_bar_for_user(supports_minimize)`) minimize on standard desktop
///   shells with a taskbar/dock (`HudWindowCommand::Minimize`) so the app icon stays visible in
///   the GNOME Dash / KDE / X11 taskbar, and unmap (`HudWindowCommand::Hide`) on Hyprland,
///   tiling WMs, and headless sessions.
/// - Reduces live camera preview to `1x1` when collapsed/hidden so PipeWire/V4L2 camera
///   sessions remain alive without tearing down exclusive streams.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HudWaylandPolicy {
    pub session: DesktopSessionKind,
    pub hud_visible: bool,
    pub recording: bool,
    pub camera_active: bool,
    pub camera_collapsed: bool,
}

impl HudWaylandPolicy {
    pub fn new(session: DesktopSessionKind) -> Self {
        Self {
            session,
            hud_visible: true,
            recording: false,
            camera_active: false,
            camera_collapsed: false,
        }
    }

    pub fn hide_bar(&mut self) -> HudWindowCommand {
        self.hud_visible = false;
        if self.camera_active {
            self.camera_collapsed = true;
        }
        // Wayland-safe: internal hide (Open Studio, recording) always unmaps.
        match self.session {
            DesktopSessionKind::Wayland | DesktopSessionKind::Headless => HudWindowCommand::Hide,
            DesktopSessionKind::X11 => HudWindowCommand::Hide,
        }
    }

    pub fn hide_bar_for_user(&mut self, supports_minimize: bool) -> HudWindowCommand {
        self.hud_visible = false;
        if self.camera_active {
            self.camera_collapsed = true;
        }
        if supports_minimize {
            HudWindowCommand::Minimize
        } else {
            HudWindowCommand::Hide
        }
    }

    pub fn show_bar(&mut self) -> HudWindowCommand {
        self.hud_visible = true;
        self.camera_collapsed = false;
        HudWindowCommand::ShowAndPresent
    }

    pub fn camera_preview_dimensions(&self) -> (i32, i32) {
        if !self.camera_active {
            return (0, 0);
        }
        if self.camera_collapsed || !self.hud_visible {
            return (1, 1);
        }
        (240, 135)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HudWindowCommand {
    Hide,
    Minimize,
    ShowAndPresent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    Activate,
    Open,
    OpenRecordingsFolder,
    RevealLatestRecording,
    StopRecording,
    UpdateNow,
    CheckUpdates,
    About,
    SaveDiagnostics,
    Quit,
    ContextMenu(i32, i32),
}

pub const MENU_ID_ROOT: i32 = 0;
pub const MENU_ID_STOP_RECORDING: i32 = 1;
pub const MENU_ID_OPEN: i32 = 2;
pub const MENU_ID_UPDATE_NOW: i32 = 3;
pub const MENU_ID_CHECK_UPDATES: i32 = 4;
pub const MENU_ID_SEP_1: i32 = 5;
pub const MENU_ID_ABOUT: i32 = 6;
pub const MENU_ID_SAVE_DIAGNOSTICS: i32 = 7;
pub const MENU_ID_SEP_2: i32 = 8;
pub const MENU_ID_QUIT: i32 = 9;
pub const MENU_ID_OPEN_RECORDINGS_FOLDER: i32 = 10;
pub const MENU_ID_REVEAL_LATEST_RECORDING: i32 = 11;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayMenuItemKind {
    Standard,
    Separator,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayMenuItem {
    pub id: i32,
    pub kind: TrayMenuItemKind,
    pub label: String,
    pub enabled: bool,
    pub visible: bool,
    pub action: Option<TrayAction>,
}

#[derive(Debug, Clone)]
pub struct TrayState {
    pub title: String,
    pub recording: bool,
    pub icon_name: String,
    pub managed_channel: bool,
    pub update_version: Option<String>,
    pub latest_recording_path: Option<PathBuf>,
    pub menu_revision: u32,
}

impl Default for TrayState {
    fn default() -> Self {
        Self {
            title: "OpenScreen".to_string(),
            recording: false,
            icon_name: "camera-video-symbolic".to_string(),
            managed_channel: false,
            update_version: None,
            latest_recording_path: None,
            menu_revision: 1,
        }
    }
}

impl TrayState {
    pub fn set_recording(&mut self, recording: bool) -> bool {
        let next_title = if recording {
            "Recording: Screen"
        } else {
            "OpenScreen"
        };
        if self.recording == recording && self.title == next_title {
            return false;
        }
        self.recording = recording;
        self.title = next_title.to_string();
        self.menu_revision = self.menu_revision.saturating_add(1);
        true
    }

    pub fn set_update_version(&mut self, version: Option<String>) -> bool {
        let normalized = version
            .map(|v| v.trim().trim_start_matches(['v', 'V']).to_string())
            .filter(|v| !v.is_empty());
        if self.update_version == normalized {
            return false;
        }
        self.update_version = normalized;
        self.menu_revision = self.menu_revision.saturating_add(1);
        true
    }

    pub fn set_latest_recording_path(&mut self, path: Option<PathBuf>) -> bool {
        if self.latest_recording_path == path {
            return false;
        }
        self.latest_recording_path = path;
        self.menu_revision = self.menu_revision.saturating_add(1);
        true
    }
}

/// Build the canonical tray menu matching `openscreen_app::ui_spec::canonical_ui_spec()`.
/// - Recording: ONLY `Stop Recording`.
/// - Idle: `Open OpenScreen`, `Open Recordings Folder`, optional `Reveal Latest Recording`
///   (when `latest_recording_path` is `Some`), optional `Update to vX.Y.Z` (when ready & not managed),
///   optional `Check for Updates` (when not managed), separator, `About OpenScreen`,
///   `Save Diagnostics`, separator, `Quit`.
pub fn build_tray_menu_items(state: &TrayState) -> Vec<TrayMenuItem> {
    if state.recording {
        return vec![TrayMenuItem {
            id: MENU_ID_STOP_RECORDING,
            kind: TrayMenuItemKind::Standard,
            label: "Stop Recording".to_string(),
            enabled: true,
            visible: true,
            action: Some(TrayAction::StopRecording),
        }];
    }

    let mut items = vec![
        TrayMenuItem {
            id: MENU_ID_OPEN,
            kind: TrayMenuItemKind::Standard,
            label: "Open OpenScreen".to_string(),
            enabled: true,
            visible: true,
            action: Some(TrayAction::Open),
        },
        TrayMenuItem {
            id: MENU_ID_OPEN_RECORDINGS_FOLDER,
            kind: TrayMenuItemKind::Standard,
            label: "Open Recordings Folder".to_string(),
            enabled: true,
            visible: true,
            action: Some(TrayAction::OpenRecordingsFolder),
        },
    ];

    if state.latest_recording_path.is_some() {
        items.push(TrayMenuItem {
            id: MENU_ID_REVEAL_LATEST_RECORDING,
            kind: TrayMenuItemKind::Standard,
            label: "Reveal Latest Recording".to_string(),
            enabled: true,
            visible: true,
            action: Some(TrayAction::RevealLatestRecording),
        });
    }

    if !state.managed_channel {
        if let Some(ver) = state
            .update_version
            .as_deref()
            .map(|v| v.trim().trim_start_matches(['v', 'V']))
            .filter(|v| !v.is_empty())
        {
            items.push(TrayMenuItem {
                id: MENU_ID_UPDATE_NOW,
                kind: TrayMenuItemKind::Standard,
                label: format!("Update to v{ver}"),
                enabled: true,
                visible: true,
                action: Some(TrayAction::UpdateNow),
            });
        }
        items.push(TrayMenuItem {
            id: MENU_ID_CHECK_UPDATES,
            kind: TrayMenuItemKind::Standard,
            label: "Check for Updates".to_string(),
            enabled: true,
            visible: true,
            action: Some(TrayAction::CheckUpdates),
        });
    }

    items.push(TrayMenuItem {
        id: MENU_ID_SEP_1,
        kind: TrayMenuItemKind::Separator,
        label: String::new(),
        enabled: true,
        visible: true,
        action: None,
    });
    items.push(TrayMenuItem {
        id: MENU_ID_ABOUT,
        kind: TrayMenuItemKind::Standard,
        label: "About OpenScreen".to_string(),
        enabled: true,
        visible: true,
        action: Some(TrayAction::About),
    });
    items.push(TrayMenuItem {
        id: MENU_ID_SAVE_DIAGNOSTICS,
        kind: TrayMenuItemKind::Standard,
        label: "Save Diagnostics".to_string(),
        enabled: true,
        visible: true,
        action: Some(TrayAction::SaveDiagnostics),
    });
    items.push(TrayMenuItem {
        id: MENU_ID_SEP_2,
        kind: TrayMenuItemKind::Separator,
        label: String::new(),
        enabled: true,
        visible: true,
        action: None,
    });
    items.push(TrayMenuItem {
        id: MENU_ID_QUIT,
        kind: TrayMenuItemKind::Standard,
        label: "Quit".to_string(),
        enabled: true,
        visible: true,
        action: Some(TrayAction::Quit),
    });
    items
}

pub fn tray_menu_action_for_id(state: &TrayState, id: i32) -> Option<TrayAction> {
    build_tray_menu_items(state)
        .into_iter()
        .find(|item| item.id == id && item.enabled && item.visible)
        .and_then(|item| item.action)
}

type DbusMenuLayout = (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>);

fn filter_props(
    mut props: HashMap<String, OwnedValue>,
    property_names: &[String],
) -> HashMap<String, OwnedValue> {
    if !property_names.is_empty() {
        props.retain(|k, _| property_names.iter().any(|wanted| wanted == k));
    }
    props
}

fn root_menu_props(property_names: &[String]) -> HashMap<String, OwnedValue> {
    let mut props = HashMap::new();
    props.insert(
        "children-display".to_string(),
        OwnedValue::from(Str::from_static("submenu")),
    );
    filter_props(props, property_names)
}

fn item_menu_props(item: &TrayMenuItem, property_names: &[String]) -> HashMap<String, OwnedValue> {
    let mut props = HashMap::new();
    match item.kind {
        TrayMenuItemKind::Separator => {
            props.insert(
                "type".to_string(),
                OwnedValue::from(Str::from_static("separator")),
            );
            props.insert("visible".to_string(), OwnedValue::from(item.visible));
        }
        TrayMenuItemKind::Standard => {
            props.insert(
                "type".to_string(),
                OwnedValue::from(Str::from_static("standard")),
            );
            props.insert(
                "label".to_string(),
                OwnedValue::from(Str::from(item.label.clone())),
            );
            props.insert("enabled".to_string(), OwnedValue::from(item.enabled));
            props.insert("visible".to_string(), OwnedValue::from(item.visible));
        }
    }
    filter_props(props, property_names)
}

fn encode_dbusmenu_child(id: i32, props: HashMap<String, OwnedValue>) -> OwnedValue {
    let empty_children: Vec<OwnedValue> = Vec::new();
    let structure = StructureBuilder::new()
        .add_field(id)
        .add_field(props)
        .add_field(empty_children)
        .build();
    OwnedValue::try_from(Value::Structure(structure)).expect("dbusmenu child layout encodes")
}

/// D-Bus `com.canonical.dbusmenu` server exported at `/MenuBar`.
pub struct DbusMenuService {
    state: Arc<Mutex<TrayState>>,
    tx: Sender<TrayAction>,
}

impl DbusMenuService {
    pub fn new(state: Arc<Mutex<TrayState>>, tx: Sender<TrayAction>) -> Self {
        Self { state, tx }
    }
}

#[interface(name = "com.canonical.dbusmenu")]
impl DbusMenuService {
    #[zbus(property)]
    async fn version(&self) -> u32 {
        3
    }

    #[zbus(property)]
    async fn text_direction(&self) -> String {
        "ltr".to_string()
    }

    #[zbus(property)]
    async fn status(&self) -> String {
        "normal".to_string()
    }

    #[zbus(property)]
    async fn icon_theme_path(&self) -> Vec<String> {
        Vec::new()
    }

    async fn get_layout(
        &self,
        parent_id: i32,
        recursion_depth: i32,
        property_names: Vec<String>,
    ) -> (u32, DbusMenuLayout) {
        let state = self.state.lock().expect("tray state").clone();
        let items = build_tray_menu_items(&state);
        if parent_id == MENU_ID_ROOT {
            let children = if recursion_depth == 0 {
                Vec::new()
            } else {
                items
                    .iter()
                    .map(|item| {
                        encode_dbusmenu_child(item.id, item_menu_props(item, &property_names))
                    })
                    .collect()
            };
            (
                state.menu_revision,
                (MENU_ID_ROOT, root_menu_props(&property_names), children),
            )
        } else if let Some(item) = items.iter().find(|it| it.id == parent_id) {
            (
                state.menu_revision,
                (item.id, item_menu_props(item, &property_names), Vec::new()),
            )
        } else {
            (state.menu_revision, (parent_id, HashMap::new(), Vec::new()))
        }
    }

    async fn get_group_properties(
        &self,
        ids: Vec<i32>,
        property_names: Vec<String>,
    ) -> Vec<(i32, HashMap<String, OwnedValue>)> {
        let state = self.state.lock().expect("tray state").clone();
        let items = build_tray_menu_items(&state);
        if ids.is_empty() {
            return items
                .iter()
                .map(|item| (item.id, item_menu_props(item, &property_names)))
                .collect();
        }
        let mut out = Vec::new();
        for id in ids {
            if id == MENU_ID_ROOT {
                out.push((MENU_ID_ROOT, root_menu_props(&property_names)));
            } else if let Some(item) = items.iter().find(|it| it.id == id) {
                out.push((item.id, item_menu_props(item, &property_names)));
            }
        }
        out
    }

    async fn get_property(&self, id: i32, name: String) -> OwnedValue {
        let state = self.state.lock().expect("tray state").clone();
        let wanted = [name];
        let props = if id == MENU_ID_ROOT {
            root_menu_props(&wanted)
        } else {
            build_tray_menu_items(&state)
                .into_iter()
                .find(|it| it.id == id)
                .map(|it| item_menu_props(&it, &wanted))
                .unwrap_or_default()
        };
        props
            .into_iter()
            .next()
            .map(|(_, v)| v)
            .unwrap_or_else(|| OwnedValue::from(Str::from_static("")))
    }

    async fn event(&self, id: i32, event_id: String, _data: OwnedValue, _timestamp: u32) {
        if event_id != "clicked" {
            return;
        }
        let state = self.state.lock().expect("tray state").clone();
        if let Some(action) = tray_menu_action_for_id(&state, id) {
            let _ = self.tx.send(action);
        }
    }

    async fn event_group(&self, events: Vec<(i32, String, OwnedValue, u32)>) -> Vec<i32> {
        let state = self.state.lock().expect("tray state").clone();
        let items = build_tray_menu_items(&state);
        let mut errors = Vec::new();
        for (id, event_id, _data, _timestamp) in events {
            let exists = id == MENU_ID_ROOT || items.iter().any(|it| it.id == id);
            if !exists {
                errors.push(id);
                continue;
            }
            if event_id != "clicked" {
                continue;
            }
            if let Some(action) = tray_menu_action_for_id(&state, id) {
                let _ = self.tx.send(action);
            }
        }
        errors
    }

    async fn about_to_show(&self, _id: i32) -> bool {
        false
    }

    async fn about_to_show_group(&self, ids: Vec<i32>) -> (Vec<i32>, Vec<i32>) {
        let state = self.state.lock().expect("tray state").clone();
        let items = build_tray_menu_items(&state);
        let errors: Vec<i32> = ids
            .into_iter()
            .filter(|&id| id != MENU_ID_ROOT && !items.iter().any(|it| it.id == id))
            .collect();
        (Vec::new(), errors)
    }

    #[zbus(signal)]
    async fn layout_updated(
        ctx: &zbus::object_server::SignalContext<'_>,
        revision: u32,
        parent: i32,
    ) -> zbus::Result<()>;
}

/// D-Bus `org.kde.StatusNotifierItem` server exported at `/StatusNotifierItem`.
pub struct StatusNotifierItemService {
    state: Arc<Mutex<TrayState>>,
    tx: Sender<TrayAction>,
}

impl StatusNotifierItemService {
    pub fn new(state: Arc<Mutex<TrayState>>, tx: Sender<TrayAction>) -> Self {
        Self { state, tx }
    }
}

#[interface(name = "org.kde.StatusNotifierItem")]
impl StatusNotifierItemService {
    #[zbus(property)]
    async fn category(&self) -> String {
        "ApplicationStatus".to_string()
    }

    #[zbus(property)]
    async fn id(&self) -> String {
        "com.getopenscreen.OpenScreen".to_string()
    }

    #[zbus(property)]
    async fn title(&self) -> String {
        self.state.lock().expect("tray state").title.clone()
    }

    #[zbus(property)]
    async fn status(&self) -> String {
        if self.state.lock().expect("tray state").recording {
            "NeedsAttention".to_string()
        } else {
            "Active".to_string()
        }
    }

    #[zbus(property)]
    async fn menu(&self) -> ObjectPath<'static> {
        ObjectPath::from_static_str_unchecked("/MenuBar")
    }

    #[zbus(property)]
    async fn item_is_menu(&self) -> bool {
        false
    }

    #[zbus(property)]
    async fn icon_name(&self) -> String {
        let s = self.state.lock().expect("tray state");
        if !cached_tray_pixmaps(s.recording).is_empty() {
            return String::new();
        }
        if s.recording {
            "media-record-symbolic".to_string()
        } else {
            s.icon_name.clone()
        }
    }

    #[zbus(property)]
    async fn icon_pixmap(&self) -> Vec<(i32, i32, Vec<u8>)> {
        let recording = self.state.lock().expect("tray state").recording;
        cached_tray_pixmaps(recording)
    }

    #[zbus(property)]
    async fn icon_theme_path(&self) -> String {
        String::new()
    }

    async fn activate(&self, _x: i32, _y: i32) {
        let recording = self.state.lock().expect("tray state").recording;
        let _ = self.tx.send(if recording {
            TrayAction::StopRecording
        } else {
            TrayAction::Activate
        });
    }

    async fn secondary_activate(&self, _x: i32, _y: i32) {
        let _ = self.tx.send(TrayAction::Activate);
    }

    async fn context_menu(&self, x: i32, y: i32) {
        let _ = self.tx.send(TrayAction::ContextMenu(x, y));
    }

    async fn scroll(&self, _delta: i32, _orientation: String) {}

    #[zbus(signal)]
    async fn new_icon(ctx: &zbus::object_server::SignalContext<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn new_title(ctx: &zbus::object_server::SignalContext<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn new_status(
        ctx: &zbus::object_server::SignalContext<'_>,
        status: &str,
    ) -> zbus::Result<()>;
}

/// Emit `com.canonical.dbusmenu.LayoutUpdated` plus SNI refresh signals after `TrayState` changes.
pub async fn emit_tray_layout_updated(
    conn: &zbus::Connection,
    revision: u32,
    recording: bool,
) -> zbus::Result<()> {
    let menu_ctx = zbus::object_server::SignalContext::new(conn, "/MenuBar")?;
    DbusMenuService::layout_updated(&menu_ctx, revision, MENU_ID_ROOT).await?;
    let sni_ctx = zbus::object_server::SignalContext::new(conn, "/StatusNotifierItem")?;
    StatusNotifierItemService::new_icon(&sni_ctx).await?;
    StatusNotifierItemService::new_title(&sni_ctx).await?;
    StatusNotifierItemService::new_status(
        &sni_ctx,
        if recording {
            "NeedsAttention"
        } else {
            "Active"
        },
    )
    .await?;
    Ok(())
}

/// Start the `org.kde.StatusNotifierItem` and `com.canonical.dbusmenu` D-Bus services on the
/// session bus and register the tray item with `org.kde.StatusNotifierWatcher` when available.
pub async fn start_status_notifier_item(
    state: Arc<Mutex<TrayState>>,
    tx: Sender<TrayAction>,
) -> Result<zbus::Connection> {
    let service = StatusNotifierItemService::new(Arc::clone(&state), tx.clone());
    let menu_service = DbusMenuService::new(state, tx);
    let bus_name = format!("org.kde.StatusNotifierItem-{}-1", std::process::id());
    let conn = zbus::connection::Builder::session()?
        .name(bus_name.as_str())?
        .serve_at("/StatusNotifierItem", service)?
        .serve_at("/MenuBar", menu_service)?
        .build()
        .await?;

    if let Ok(watcher) = zbus::Proxy::new(
        &conn,
        "org.kde.StatusNotifierWatcher",
        "/StatusNotifierWatcher",
        "org.kde.StatusNotifierWatcher",
    )
    .await
    {
        let _: std::result::Result<(), _> = watcher
            .call("RegisterStatusNotifierItem", &(bus_name.as_str(),))
            .await;
    }

    Ok(conn)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GlobalShortcutsStatus {
    Bound(Vec<String>),
    Unavailable(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortcutSpec {
    pub id: String,
    pub description: String,
    pub preferred_trigger: String,
}

/// Canonical XDG Desktop Portal `GlobalShortcuts` identifier for each global `ShortcutActionId` (PR #1809).
pub fn global_shortcut_portal_id(action: ShortcutActionId) -> &'static str {
    match action {
        ShortcutActionId::StartRecording => "start-recording",
        ShortcutActionId::PauseResumeRecording => "pause-resume-recording",
        ShortcutActionId::StopRecording => "stop-recording",
        ShortcutActionId::AddMarker => "add-marker",
        ShortcutActionId::ToggleRecording => "toggle-hud",
        _ => "toggle-hud",
    }
}

/// Map an incoming portal / X11 shortcut identifier back to its canonical `ShortcutActionId`.
pub fn shortcut_action_from_portal_id(id: &str) -> Option<ShortcutActionId> {
    match id {
        "start-recording" | "toggle-record" => Some(ShortcutActionId::StartRecording),
        "pause-resume-recording" => Some(ShortcutActionId::PauseResumeRecording),
        "stop-recording" => Some(ShortcutActionId::StopRecording),
        "add-marker" => Some(ShortcutActionId::AddMarker),
        "toggle-hud" | "open-app" => Some(ShortcutActionId::ToggleRecording),
        _ => None,
    }
}

/// Build the 5 canonical `GlobalShortcuts` specs from a `ShortcutMap` using
/// `ShortcutBinding::to_xdg_portal_trigger()` (PR #1809).
pub fn shortcut_specs_from_map(map: &ShortcutMap) -> Vec<ShortcutSpec> {
    ShortcutActionId::global_actions()
        .iter()
        .map(|&action| ShortcutSpec {
            id: global_shortcut_portal_id(action).to_string(),
            description: action.label().to_string(),
            preferred_trigger: map.binding_for(action).to_xdg_portal_trigger(),
        })
        .collect()
}

pub fn default_openscreen_shortcuts() -> Vec<ShortcutSpec> {
    shortcut_specs_from_map(&ShortcutMap::default_bindings())
}

static GLOBAL_SHORTCUTS_SUSPENDED: AtomicBool = AtomicBool::new(false);
static GLOBAL_SHORTCUTS_REVISION: AtomicU64 = AtomicU64::new(1);
static GLOBAL_SHORTCUTS_MAP: OnceLock<Mutex<ShortcutMap>> = OnceLock::new();

fn global_shortcuts_map_cell() -> &'static Mutex<ShortcutMap> {
    GLOBAL_SHORTCUTS_MAP.get_or_init(|| Mutex::new(ShortcutMap::default_bindings()))
}

/// Temporarily suspend global shortcuts while Settings / Shortcuts dialogs capture a new key combo.
pub fn set_global_shortcuts_suspended(suspended: bool) {
    GLOBAL_SHORTCUTS_SUSPENDED.store(suspended, Ordering::SeqCst);
}

pub fn are_global_shortcuts_suspended() -> bool {
    GLOBAL_SHORTCUTS_SUSPENDED.load(Ordering::SeqCst)
}

/// Publish updated shortcuts so the X11 fallback listener immediately re-grabs the new bindings.
pub fn notify_global_shortcuts_updated(map: &ShortcutMap) {
    if let Ok(mut guard) = global_shortcuts_map_cell().lock() {
        *guard = map.clone();
    }
    GLOBAL_SHORTCUTS_REVISION.fetch_add(1, Ordering::SeqCst);
}

pub fn current_global_shortcuts_map() -> ShortcutMap {
    global_shortcuts_map_cell()
        .lock()
        .map(|g| g.clone())
        .unwrap_or_else(|_| ShortcutMap::default_bindings())
}

/// Bind global shortcuts via `org.freedesktop.portal.GlobalShortcuts` (`ashpd`) and forward
/// activations to `on_activate`. Returns `Unavailable` cleanly if the desktop compositor does
/// not expose the GlobalShortcuts portal.
pub async fn bind_global_shortcuts_portal<F>(
    specs: &[ShortcutSpec],
    mut on_activate: F,
) -> GlobalShortcutsStatus
where
    F: FnMut(String) + Send + 'static,
{
    let Ok(proxy) = GlobalShortcuts::new().await else {
        return GlobalShortcutsStatus::Unavailable(
            "org.freedesktop.portal.GlobalShortcuts unavailable in this session".to_string(),
        );
    };
    let Ok(session) = proxy.create_session().await else {
        return GlobalShortcutsStatus::Unavailable(
            "GlobalShortcuts portal refused session creation".to_string(),
        );
    };
    let shortcuts: Vec<NewShortcut> = specs
        .iter()
        .map(|s| {
            NewShortcut::new(s.id.as_str(), s.description.as_str())
                .preferred_trigger(Some(s.preferred_trigger.as_str()))
        })
        .collect();

    let Ok(req) = proxy
        .bind_shortcuts(&session, &shortcuts, &WindowIdentifier::default())
        .await
    else {
        return GlobalShortcutsStatus::Unavailable(
            "GlobalShortcuts bind_shortcuts failed".to_string(),
        );
    };
    let Ok(resp) = req.response() else {
        return GlobalShortcutsStatus::Unavailable(
            "GlobalShortcuts portal cancelled by user or compositor".to_string(),
        );
    };

    let bound_ids: Vec<String> = resp
        .shortcuts()
        .iter()
        .map(|s| s.id().to_string())
        .collect();

    if let Ok(mut stream) = proxy.receive_activated().await {
        while let Some(ev) = stream.next().await {
            if are_global_shortcuts_suspended() {
                continue;
            }
            on_activate(ev.shortcut_id().to_string());
        }
    }

    GlobalShortcutsStatus::Bound(bound_ids)
}

const GNOME_MEDIA_KEYS_SCHEMA: &str = "org.gnome.settings-daemon.plugins.media-keys";
const GNOME_CUSTOM_KEY_SCHEMA: &str =
    "org.gnome.settings-daemon.plugins.media-keys.custom-keybinding:/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/openscreen-open-app/";
const GNOME_OPEN_SHORTCUT_PATH: &str =
    "/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/openscreen-open-app/";
const GNOME_ACTIVATE_CMD: &str = "gdbus call --session --dest com.getopenscreen.OpenScreen --object-path /com/getopenscreen/OpenScreen --method org.freedesktop.Application.Activate '@a{sv} {}'";

static GNOME_SHORTCUT_REGISTERED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static X11_SHORTCUTS_SHUTDOWN: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

fn parse_gsettings_string_list(raw: &str) -> Vec<String> {
    let trimmed = raw.trim();
    let trimmed = trimmed.strip_prefix("@as").unwrap_or(trimmed).trim();
    let inner = trimmed
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or("")
        .trim();
    if inner.is_empty() {
        return Vec::new();
    }
    inner
        .split(',')
        .filter_map(|part| {
            let p = part.trim();
            p.strip_prefix('\'')
                .and_then(|s| s.strip_suffix('\''))
                .or_else(|| p.strip_prefix('"').and_then(|s| s.strip_suffix('"')))
                .map(|s| s.to_string())
        })
        .collect()
}

fn format_gsettings_string_list(items: &[String]) -> String {
    if items.is_empty() {
        return "@as []".to_string();
    }
    let joined: Vec<String> = items.iter().map(|s| format!("'{s}'")).collect();
    format!("[{}]", joined.join(", "))
}

pub fn add_gsettings_custom_keybinding(existing: &str, path: &str) -> String {
    let mut items = parse_gsettings_string_list(existing);
    if !items.iter().any(|p| p == path) {
        items.push(path.to_string());
    }
    format_gsettings_string_list(&items)
}

pub fn remove_gsettings_custom_keybinding(existing: &str, path: &str) -> String {
    let mut items = parse_gsettings_string_list(existing);
    items.retain(|p| p != path);
    format_gsettings_string_list(&items)
}

fn is_gnome_session() -> bool {
    std::env::var("XDG_CURRENT_DESKTOP")
        .map(|v| v.to_ascii_uppercase().contains("GNOME"))
        .unwrap_or(false)
}

fn host_gsettings_cmd() -> std::process::Command {
    let bin = if std::path::Path::new("/usr/bin/gsettings").is_file() {
        "/usr/bin/gsettings"
    } else {
        "gsettings"
    };
    let mut cmd = std::process::Command::new(bin);
    // Strip AppImage runtime overrides so the host system's gsettings & schemas load cleanly.
    cmd.env_remove("LD_LIBRARY_PATH")
        .env_remove("GSETTINGS_SCHEMA_DIR")
        .env_remove("GIO_MODULE_DIR");
    cmd
}

/// Format a `ShortcutBinding` as a GNOME gsettings accelerator string (e.g. `"<Control><Shift>o"`).
pub fn binding_to_gnome_accel(binding: ShortcutBinding) -> String {
    let mut out = String::new();
    if binding.ctrl {
        out.push_str("<Control>");
    }
    if binding.shift {
        out.push_str("<Shift>");
    }
    if binding.alt {
        out.push_str("<Alt>");
    }
    match binding.key_code() {
        KeyCode::Char(c) => out.push(c.to_ascii_lowercase()),
        KeyCode::Function(n) => out.push_str(&format!("F{n}")),
        KeyCode::Space => out.push_str("space"),
        other => out.push_str(&other.label()),
    }
    out
}

fn install_gnome_open_shortcut() -> bool {
    let Ok(out) = host_gsettings_cmd()
        .args(["get", GNOME_MEDIA_KEYS_SCHEMA, "custom-keybindings"])
        .output()
    else {
        return false;
    };
    if !out.status.success() {
        return false;
    }
    let existing = String::from_utf8_lossy(&out.stdout);
    let updated = add_gsettings_custom_keybinding(&existing, GNOME_OPEN_SHORTCUT_PATH);
    let open_accel = binding_to_gnome_accel(
        current_global_shortcuts_map().binding_for(ShortcutActionId::ToggleRecording),
    );

    let steps: &[&[&str]] = &[
        &["set", GNOME_CUSTOM_KEY_SCHEMA, "name", "OpenScreen — Open or Focus"],
        &["set", GNOME_CUSTOM_KEY_SCHEMA, "binding", &open_accel],
        &["set", GNOME_CUSTOM_KEY_SCHEMA, "command", GNOME_ACTIVATE_CMD],
        &["set", GNOME_MEDIA_KEYS_SCHEMA, "custom-keybindings", &updated],
    ];
    for args in steps {
        let ok = host_gsettings_cmd()
            .args(*args)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !ok {
            return false;
        }
    }
    GNOME_SHORTCUT_REGISTERED.store(true, std::sync::atomic::Ordering::SeqCst);
    true
}

/// Remove only OpenScreen's own GNOME custom keybinding entry on clean app shutdown,
/// and signal any X11 fallback listener loop to exit cleanly.
pub fn cleanup_gnome_custom_shortcut() {
    X11_SHORTCUTS_SHUTDOWN.store(true, std::sync::atomic::Ordering::SeqCst);
    if !GNOME_SHORTCUT_REGISTERED.swap(false, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    let Ok(out) = host_gsettings_cmd()
        .args(["get", GNOME_MEDIA_KEYS_SCHEMA, "custom-keybindings"])
        .output()
    else {
        return;
    };
    if !out.status.success() {
        return;
    }
    let existing = String::from_utf8_lossy(&out.stdout);
    let updated = remove_gsettings_custom_keybinding(&existing, GNOME_OPEN_SHORTCUT_PATH);
    let _ = host_gsettings_cmd()
        .args(["set", GNOME_MEDIA_KEYS_SCHEMA, "custom-keybindings", &updated])
        .status();
}

/// Translate a portable virtual-key code (`ShortcutBinding::vk`) to an X11 KeySym.
pub fn vk_to_x11_keysym(vk: u16) -> Option<libc::c_ulong> {
    let sym: u64 = match vk {
        0x41..=0x5A => u64::from(vk + 32), // 'a'..='z'
        0x30..=0x39 => u64::from(vk),      // '0'..='9'
        0x20 => 0x0020,                    // XK_space
        0x08 => 0xFF08,                    // XK_BackSpace
        0x09 => 0xFF09,                    // XK_Tab
        0x0D => 0xFF0D,                    // XK_Return
        0x1B => 0xFF1B,                    // XK_Escape
        0x25 => 0xFF51,                    // XK_Left
        0x26 => 0xFF52,                    // XK_Up
        0x27 => 0xFF53,                    // XK_Right
        0x28 => 0xFF54,                    // XK_Down
        0x2E => 0xFFFF,                    // XK_Delete
        0x70..=0x87 => 0xFFBE + u64::from(vk - 0x70), // XK_F1..XK_F24
        _ => return None,
    };
    Some(sym as libc::c_ulong)
}

/// X11 `XGrabKey` fallback via `dlopen("libX11.so.6")` registering all 5 global recording
/// shortcuts with live reload on rebind and automatic ungrab while suspended during key capture.
fn run_x11_global_shortcuts_loop<F>(mut on_activate: F) -> bool
where
    F: FnMut(String),
{
    if std::env::var("DISPLAY").ok().is_none_or(|d| d.trim().is_empty()) {
        return false;
    }
    unsafe {
        let lib = libc::dlopen(c"libX11.so.6".as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
        if lib.is_null() {
            return false;
        }
        type XOpenDisplayFn = unsafe extern "C" fn(*const libc::c_char) -> *mut libc::c_void;
        type XCloseDisplayFn = unsafe extern "C" fn(*mut libc::c_void) -> libc::c_int;
        type XDefaultRootWindowFn = unsafe extern "C" fn(*mut libc::c_void) -> libc::c_ulong;
        type XKeysymToKeycodeFn = unsafe extern "C" fn(*mut libc::c_void, libc::c_ulong) -> u8;
        type XGrabKeyFn = unsafe extern "C" fn(
            *mut libc::c_void,
            libc::c_int,
            libc::c_uint,
            libc::c_ulong,
            libc::c_int,
            libc::c_int,
            libc::c_int,
        ) -> libc::c_int;
        type XUngrabKeyFn = unsafe extern "C" fn(
            *mut libc::c_void,
            libc::c_int,
            libc::c_uint,
            libc::c_ulong,
        ) -> libc::c_int;
        type XSelectInputFn =
            unsafe extern "C" fn(*mut libc::c_void, libc::c_ulong, libc::c_long) -> libc::c_int;
        type XPendingFn = unsafe extern "C" fn(*mut libc::c_void) -> libc::c_int;
        type XNextEventFn = unsafe extern "C" fn(*mut libc::c_void, *mut u8) -> libc::c_int;
        type XFlushFn = unsafe extern "C" fn(*mut libc::c_void) -> libc::c_int;
        type XErrorHandlerFn =
            unsafe extern "C" fn(*mut libc::c_void, *mut libc::c_void) -> libc::c_int;
        type XSetErrorHandlerFn =
            unsafe extern "C" fn(Option<XErrorHandlerFn>) -> Option<XErrorHandlerFn>;

        unsafe extern "C" fn ignore_x11_error(
            _dpy: *mut libc::c_void,
            _err: *mut libc::c_void,
        ) -> libc::c_int {
            0
        }

        macro_rules! load_sym {
            ($name:expr, $ty:ty) => {{
                let ptr = libc::dlsym(lib, $name.as_ptr());
                if ptr.is_null() {
                    libc::dlclose(lib);
                    return false;
                }
                std::mem::transmute::<*mut libc::c_void, $ty>(ptr)
            }};
        }

        let x_open: XOpenDisplayFn = load_sym!(c"XOpenDisplay", XOpenDisplayFn);
        let x_close: XCloseDisplayFn = load_sym!(c"XCloseDisplay", XCloseDisplayFn);
        let x_root: XDefaultRootWindowFn = load_sym!(c"XDefaultRootWindow", XDefaultRootWindowFn);
        let x_keysym_to_code: XKeysymToKeycodeFn =
            load_sym!(c"XKeysymToKeycode", XKeysymToKeycodeFn);
        let x_grab_key: XGrabKeyFn = load_sym!(c"XGrabKey", XGrabKeyFn);
        let x_ungrab_key: XUngrabKeyFn = load_sym!(c"XUngrabKey", XUngrabKeyFn);
        let x_select_input: XSelectInputFn = load_sym!(c"XSelectInput", XSelectInputFn);
        let x_pending: XPendingFn = load_sym!(c"XPending", XPendingFn);
        let x_next_event: XNextEventFn = load_sym!(c"XNextEvent", XNextEventFn);
        let x_flush: XFlushFn = load_sym!(c"XFlush", XFlushFn);
        let x_set_error_handler: XSetErrorHandlerFn =
            load_sym!(c"XSetErrorHandler", XSetErrorHandlerFn);

        x_set_error_handler(Some(ignore_x11_error));

        let dpy = x_open(std::ptr::null());
        if dpy.is_null() {
            libc::dlclose(lib);
            return false;
        }
        let root = x_root(dpy);
        const SHIFT_MASK: libc::c_uint = 1 << 0;
        const LOCK_MASK: libc::c_uint = 1 << 1;
        const CONTROL_MASK: libc::c_uint = 1 << 2;
        const MOD1_MASK: libc::c_uint = 1 << 3;
        const MOD2_MASK: libc::c_uint = 1 << 4;
        const GRAB_MODE_ASYNC: libc::c_int = 1;
        const KEY_PRESS_MASK: libc::c_long = 1 << 0;
        const KEY_PRESS_EVENT: i32 = 2;
        const ANY_KEY: libc::c_int = 0;
        const ANY_MODIFIER: libc::c_uint = 1 << 15;
        const RELEVANT_MODS: libc::c_uint = CONTROL_MASK | SHIFT_MASK | MOD1_MASK;

        let grab_all = |dpy: *mut libc::c_void,
                        root: libc::c_ulong,
                        map: &ShortcutMap|
         -> Vec<(u8, libc::c_uint, &'static str)> {
            x_ungrab_key(dpy, ANY_KEY, ANY_MODIFIER, root);
            let mut entries = Vec::new();
            for (action, binding) in map.global_bindings() {
                if !binding.is_valid_global_binding() {
                    continue;
                }
                let Some(sym) = vk_to_x11_keysym(binding.vk) else {
                    continue;
                };
                let code = x_keysym_to_code(dpy, sym);
                if code == 0 {
                    continue;
                }
                let mut mask: libc::c_uint = 0;
                if binding.ctrl {
                    mask |= CONTROL_MASK;
                }
                if binding.shift {
                    mask |= SHIFT_MASK;
                }
                if binding.alt {
                    mask |= MOD1_MASK;
                }
                for extra in [0, LOCK_MASK, MOD2_MASK, LOCK_MASK | MOD2_MASK] {
                    x_grab_key(
                        dpy,
                        code as libc::c_int,
                        mask | extra,
                        root,
                        0,
                        GRAB_MODE_ASYNC,
                        GRAB_MODE_ASYNC,
                    );
                }
                entries.push((code, mask, global_shortcut_portal_id(action)));
            }
            x_flush(dpy);
            entries
        };

        let mut active_rev = GLOBAL_SHORTCUTS_REVISION.load(Ordering::SeqCst);
        let mut active_suspended = are_global_shortcuts_suspended();
        let mut grabbed = if active_suspended {
            Vec::new()
        } else {
            grab_all(dpy, root, &current_global_shortcuts_map())
        };
        if !active_suspended && grabbed.is_empty() {
            x_close(dpy);
            libc::dlclose(lib);
            return false;
        }
        x_select_input(dpy, root, KEY_PRESS_MASK);
        x_flush(dpy);

        #[repr(C)]
        struct XKeyEventPrefix {
            kind: libc::c_int,
            _pad0: libc::c_int,
            serial: libc::c_ulong,
            send_event: libc::c_int,
            _pad1: libc::c_int,
            display: *mut libc::c_void,
            window: libc::c_ulong,
            root: libc::c_ulong,
            subwindow: libc::c_ulong,
            time: libc::c_ulong,
            x: libc::c_int,
            y: libc::c_int,
            x_root: libc::c_int,
            y_root: libc::c_int,
            state: libc::c_uint,
            keycode: libc::c_uint,
        }

        X11_SHORTCUTS_SHUTDOWN.store(false, Ordering::SeqCst);
        let mut ev_buf = [0u64; 24];
        while !X11_SHORTCUTS_SHUTDOWN.load(Ordering::Relaxed) {
            let now_suspended = are_global_shortcuts_suspended();
            let now_rev = GLOBAL_SHORTCUTS_REVISION.load(Ordering::SeqCst);
            if now_suspended != active_suspended || now_rev != active_rev {
                active_suspended = now_suspended;
                active_rev = now_rev;
                if active_suspended {
                    x_ungrab_key(dpy, ANY_KEY, ANY_MODIFIER, root);
                    x_flush(dpy);
                    grabbed.clear();
                } else {
                    grabbed = grab_all(dpy, root, &current_global_shortcuts_map());
                }
            }
            if x_pending(dpy) == 0 {
                std::thread::sleep(Duration::from_millis(25));
                continue;
            }
            let _ = x_next_event(dpy, ev_buf.as_mut_ptr() as *mut u8);
            if active_suspended {
                continue;
            }
            let kev = &*(ev_buf.as_ptr() as *const XKeyEventPrefix);
            if kev.kind == KEY_PRESS_EVENT {
                let state = kev.state & RELEVANT_MODS;
                if let Some(&(_, _, id)) = grabbed
                    .iter()
                    .find(|&&(code, mask, _)| kev.keycode == u32::from(code) && state == mask)
                {
                    on_activate(id.to_string());
                }
            }
        }
        x_ungrab_key(dpy, ANY_KEY, ANY_MODIFIER, root);
        x_close(dpy);
        libc::dlclose(lib);
        true
    }
}

/// Bind global shortcuts via `org.freedesktop.portal.GlobalShortcuts`, falling back cleanly on
/// Ubuntu 24.04 / GNOME 46 Wayland (`gsettings` custom keybinding -> D-Bus `Application.Activate`)
/// and X11 (`XGrabKey` via `libX11.so.6` covering all 5 recording & HUD shortcuts).
pub async fn bind_global_shortcuts_with_fallback<F>(
    specs: &[ShortcutSpec],
    on_activate: F,
) -> GlobalShortcutsStatus
where
    F: FnMut(String) + Send + 'static,
{
    let on_activate = Arc::new(Mutex::new(on_activate));
    let portal_cb = Arc::clone(&on_activate);
    let status = bind_global_shortcuts_portal(specs, move |id| {
        if let Ok(mut cb) = portal_cb.lock() {
            cb(id);
        }
    })
    .await;
    if matches!(status, GlobalShortcutsStatus::Bound(_)) {
        return status;
    }

    let wayland = std::env::var("WAYLAND_DISPLAY")
        .ok()
        .is_some_and(|v| !v.trim().is_empty());
    if wayland && is_gnome_session() && install_gnome_open_shortcut() {
        return GlobalShortcutsStatus::Bound(vec![
            global_shortcut_portal_id(ShortcutActionId::ToggleRecording).to_string(),
        ]);
    }

    let x11_cb = Arc::clone(&on_activate);
    if run_x11_global_shortcuts_loop(move |id| {
        if let Ok(mut cb) = x11_cb.lock() {
            cb(id);
        }
    }) {
        let ids = ShortcutActionId::global_actions()
            .iter()
            .map(|&a| global_shortcut_portal_id(a).to_string())
            .collect();
        return GlobalShortcutsStatus::Bound(ids);
    }

    status
}

// =============================================================================
// #1820 — Active Cursor Display Lookup & X11 Multi-Monitor HUD Placement
// =============================================================================

/// Logical-DIP monitor geometry & work area paired with HiDPI `scale` for X11 window placement.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct X11MonitorInfo {
    pub display_id: i64,
    pub geometry: DisplayWorkArea,
    pub work_area: DisplayWorkArea,
    pub scale: i32,
}

/// Find the monitor containing `(px, py)` in logical DIP, falling back to the nearest monitor
/// (matching `screen.getDisplayNearestPoint` in PR #1820).
pub fn find_monitor_containing_point(
    monitors: &[X11MonitorInfo],
    px: f32,
    py: f32,
) -> Option<X11MonitorInfo> {
    if monitors.is_empty() {
        return None;
    }
    if let Some(&hit) = monitors.iter().find(|m| {
        px >= m.geometry.x
            && px < m.geometry.x + m.geometry.width
            && py >= m.geometry.y
            && py < m.geometry.y + m.geometry.height
    }) {
        return Some(hit);
    }
    monitors
        .iter()
        .copied()
        .min_by(|a, b| {
            let dist_sq = |m: &X11MonitorInfo| -> f32 {
                let cx = px.clamp(m.geometry.x, m.geometry.x + m.geometry.width);
                let cy = py.clamp(m.geometry.y, m.geometry.y + m.geometry.height);
                (px - cx).powi(2) + (py - cy).powi(2)
            };
            dist_sq(a).total_cmp(&dist_sq(b))
        })
}

/// Pure SSOT placement evaluator combining `should_move_hud_to_cursor_display` and
/// `hud_default_bounds_for_work_area` (PR #1820). Gracefully returns `None` on Wayland.
#[allow(clippy::too_many_arguments)]
pub fn compute_hud_cursor_display_target(
    current_display_id: i64,
    cursor_monitor: &X11MonitorInfo,
    hud_width_dip: f32,
    hud_height_dip: f32,
    is_dragging: bool,
    is_minimized: bool,
    session: DesktopSessionKind,
    force_initial: bool,
) -> Option<HudWindowRect> {
    let is_wayland = matches!(session, DesktopSessionKind::Wayland);
    if is_wayland {
        return None;
    }
    if !force_initial
        && !should_move_hud_to_cursor_display(
            current_display_id,
            cursor_monitor.display_id,
            is_dragging,
            is_minimized,
            is_wayland,
        )
    {
        return None;
    }
    Some(hud_default_bounds_for_work_area(
        hud_width_dip,
        hud_height_dip,
        cursor_monitor.work_area,
        None,
    ))
}

/// Query global cursor position `(root_x, root_y)` in X11 device pixels (returns `None` on Wayland).
#[cfg(target_os = "linux")]
pub fn query_x11_cursor_screen_point(display: &gdk::Display) -> Option<(i32, i32)> {
    use std::ffi::c_void;

    if !display.type_().name().starts_with("GdkX11") {
        return None;
    }
    type GdkX11DisplayGetXDisplayFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
    type XDefaultRootWindowFn = unsafe extern "C" fn(*mut c_void) -> libc::c_ulong;
    type XQueryPointerFn = unsafe extern "C" fn(
        *mut c_void,
        libc::c_ulong,
        *mut libc::c_ulong,
        *mut libc::c_ulong,
        *mut libc::c_int,
        *mut libc::c_int,
        *mut libc::c_int,
        *mut libc::c_int,
        *mut libc::c_uint,
    ) -> libc::c_int;

    unsafe {
        let p_disp = libc::dlsym(libc::RTLD_DEFAULT, c"gdk_x11_display_get_xdisplay".as_ptr());
        let p_root = libc::dlsym(libc::RTLD_DEFAULT, c"XDefaultRootWindow".as_ptr());
        let p_query = libc::dlsym(libc::RTLD_DEFAULT, c"XQueryPointer".as_ptr());
        if p_disp.is_null() || p_root.is_null() || p_query.is_null() {
            return None;
        }
        let get_xdisplay: GdkX11DisplayGetXDisplayFn = std::mem::transmute(p_disp);
        let default_root: XDefaultRootWindowFn = std::mem::transmute(p_root);
        let query_pointer: XQueryPointerFn = std::mem::transmute(p_query);
        let xdisplay = get_xdisplay(glib::object::ObjectType::as_ptr(display).cast::<c_void>());
        if xdisplay.is_null() {
            return None;
        }
        let root = default_root(xdisplay);
        let mut root_ret: libc::c_ulong = 0;
        let mut child_ret: libc::c_ulong = 0;
        let mut root_x: libc::c_int = 0;
        let mut root_y: libc::c_int = 0;
        let mut win_x: libc::c_int = 0;
        let mut win_y: libc::c_int = 0;
        let mut mask: libc::c_uint = 0;
        if query_pointer(
            xdisplay,
            root,
            &mut root_ret,
            &mut child_ret,
            &mut root_x,
            &mut root_y,
            &mut win_x,
            &mut win_y,
            &mut mask,
        ) != 0
        {
            Some((root_x, root_y))
        } else {
            None
        }
    }
}

#[cfg(not(target_os = "linux"))]
pub fn query_x11_cursor_screen_point(_display: &gdk::Display) -> Option<(i32, i32)> {
    None
}

#[cfg(target_os = "linux")]
fn query_x11_net_workarea(display: &gdk::Display) -> Option<(i32, i32, i32, i32)> {
    use std::ffi::c_void;

    if !display.type_().name().starts_with("GdkX11") {
        return None;
    }
    type GdkX11DisplayGetXDisplayFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
    type XDefaultRootWindowFn = unsafe extern "C" fn(*mut c_void) -> libc::c_ulong;
    type XInternAtomFn =
        unsafe extern "C" fn(*mut c_void, *const libc::c_char, libc::c_int) -> libc::c_ulong;
    type XGetWindowPropertyFn = unsafe extern "C" fn(
        *mut c_void,
        libc::c_ulong,
        libc::c_ulong,
        libc::c_long,
        libc::c_long,
        libc::c_int,
        libc::c_ulong,
        *mut libc::c_ulong,
        *mut libc::c_int,
        *mut libc::c_ulong,
        *mut libc::c_ulong,
        *mut *mut u8,
    ) -> libc::c_int;
    type XFreeFn = unsafe extern "C" fn(*mut c_void) -> libc::c_int;

    unsafe {
        let p_disp = libc::dlsym(libc::RTLD_DEFAULT, c"gdk_x11_display_get_xdisplay".as_ptr());
        let p_root = libc::dlsym(libc::RTLD_DEFAULT, c"XDefaultRootWindow".as_ptr());
        let p_atom = libc::dlsym(libc::RTLD_DEFAULT, c"XInternAtom".as_ptr());
        let p_prop = libc::dlsym(libc::RTLD_DEFAULT, c"XGetWindowProperty".as_ptr());
        let p_free = libc::dlsym(libc::RTLD_DEFAULT, c"XFree".as_ptr());
        if p_disp.is_null()
            || p_root.is_null()
            || p_atom.is_null()
            || p_prop.is_null()
            || p_free.is_null()
        {
            return None;
        }
        let get_xdisplay: GdkX11DisplayGetXDisplayFn = std::mem::transmute(p_disp);
        let default_root: XDefaultRootWindowFn = std::mem::transmute(p_root);
        let intern_atom: XInternAtomFn = std::mem::transmute(p_atom);
        let get_prop: XGetWindowPropertyFn = std::mem::transmute(p_prop);
        let xfree: XFreeFn = std::mem::transmute(p_free);

        let xdisplay = get_xdisplay(glib::object::ObjectType::as_ptr(display).cast::<c_void>());
        if xdisplay.is_null() {
            return None;
        }
        let root = default_root(xdisplay);
        let atom = intern_atom(xdisplay, c"_NET_WORKAREA".as_ptr(), 1);
        if atom == 0 {
            return None;
        }
        const XA_CARDINAL: libc::c_ulong = 6;
        let mut actual_type: libc::c_ulong = 0;
        let mut actual_format: libc::c_int = 0;
        let mut nitems: libc::c_ulong = 0;
        let mut bytes_after: libc::c_ulong = 0;
        let mut prop_ptr: *mut u8 = std::ptr::null_mut();
        let rc = get_prop(
            xdisplay,
            root,
            atom,
            0,
            4,
            0,
            XA_CARDINAL,
            &mut actual_type,
            &mut actual_format,
            &mut nitems,
            &mut bytes_after,
            &mut prop_ptr,
        );
        if rc != 0 || prop_ptr.is_null() {
            return None;
        }
        let out = if actual_format == 32 && nitems >= 4 {
            let vals = std::slice::from_raw_parts(prop_ptr as *const libc::c_long, 4);
            let (wx, wy, ww, wh) = (vals[0] as i32, vals[1] as i32, vals[2] as i32, vals[3] as i32);
            (ww > 0 && wh > 0).then_some((wx, wy, ww, wh))
        } else {
            None
        };
        xfree(prop_ptr.cast::<c_void>());
        out
    }
}

#[cfg(not(target_os = "linux"))]
fn query_x11_net_workarea(_display: &gdk::Display) -> Option<(i32, i32, i32, i32)> {
    None
}

fn intersect_work_area(geom: DisplayWorkArea, net_wa: (f32, f32, f32, f32)) -> DisplayWorkArea {
    let (wx, wy, ww, wh) = net_wa;
    let x0 = geom.x.max(wx);
    let y0 = geom.y.max(wy);
    let x1 = (geom.x + geom.width).min(wx + ww);
    let y1 = (geom.y + geom.height).min(wy + wh);
    let iw = x1 - x0;
    let ih = y1 - y0;
    if iw >= geom.width * 0.5 && ih >= geom.height * 0.5 {
        DisplayWorkArea {
            x: x0,
            y: y0,
            width: iw,
            height: ih,
        }
    } else {
        geom
    }
}

/// Resolve the current window's display ID and the active cursor monitor on X11 (PR #1820).
/// Gracefully returns `None` on Wayland where global pointer coordinates are unavailable.
pub fn resolve_x11_monitors_and_cursor(
    display: &gdk::Display,
    current_surface: Option<&gdk::Surface>,
) -> Option<(i64, X11MonitorInfo)> {
    if !display.type_().name().starts_with("GdkX11") {
        return None;
    }
    let list = display.monitors();
    let count = list.n_items();
    if count == 0 {
        return None;
    }
    let net_wa_dev = query_x11_net_workarea(display);
    let cur_mon_rect = current_surface
        .and_then(|s| display.monitor_at_surface(s))
        .map(|m| m.geometry());

    let mut monitors = Vec::with_capacity(count as usize);
    let mut current_display_id = -1_i64;
    for idx in 0..count {
        let Some(mon) = list.item(idx).and_downcast::<gdk::Monitor>() else {
            continue;
        };
        let rect = mon.geometry();
        let scale = mon.scale_factor().max(1);
        let geom = DisplayWorkArea {
            x: rect.x() as f32,
            y: rect.y() as f32,
            width: rect.width().max(1) as f32,
            height: rect.height().max(1) as f32,
        };
        let work_area = if let Some((wx, wy, ww, wh)) = net_wa_dev {
            let sf = scale as f32;
            intersect_work_area(geom, (wx as f32 / sf, wy as f32 / sf, ww as f32 / sf, wh as f32 / sf))
        } else {
            geom
        };
        let id = i64::from(idx);
        if cur_mon_rect == Some(rect) {
            current_display_id = id;
        }
        monitors.push(X11MonitorInfo {
            display_id: id,
            geometry: geom,
            work_area,
            scale,
        });
    }
    if monitors.is_empty() {
        return None;
    }
    if current_display_id < 0 {
        current_display_id = monitors[0].display_id;
    }

    let (cx_dev, cy_dev) = query_x11_cursor_screen_point(display)?;
    // Match cursor in device pixels first so mixed-DPI X11 setups resolve accurately.
    let cursor_mon = monitors
        .iter()
        .copied()
        .find(|m| {
            let sf = m.scale.max(1) as f32;
            let px = cx_dev as f32;
            let py = cy_dev as f32;
            let mx = m.geometry.x * sf;
            let my = m.geometry.y * sf;
            let mw = m.geometry.width * sf;
            let mh = m.geometry.height * sf;
            px >= mx && px < mx + mw && py >= my && py < my + mh
        })
        .or_else(|| {
            let sf = monitors[0].scale.max(1) as f32;
            find_monitor_containing_point(&monitors, cx_dev as f32 / sf, cy_dev as f32 / sf)
        })?;
    Some((current_display_id, cursor_mon))
}

/// Resolve the `gdk::Monitor` containing `(px, py)` (device or logical coordinates), falling back
/// to monitor 0 when no monitor directly contains the point (PR #1632).
pub fn resolve_monitor_for_point(
    display: &gdk::Display,
    px: i32,
    py: i32,
) -> Option<gdk::Monitor> {
    let list = display.monitors();
    let count = list.n_items();
    let mut fallback: Option<gdk::Monitor> = None;
    for idx in 0..count {
        let Some(mon) = list.item(idx).and_downcast::<gdk::Monitor>() else {
            continue;
        };
        if fallback.is_none() {
            fallback = Some(mon.clone());
        }
        let g = mon.geometry();
        let scale = mon.scale_factor().max(1);
        let contains_dip = px >= g.x()
            && px < g.x() + g.width()
            && py >= g.y()
            && py < g.y() + g.height();
        let contains_dev = px >= g.x() * scale
            && px < (g.x() + g.width()) * scale
            && py >= g.y() * scale
            && py < (g.y() + g.height()) * scale;
        if contains_dip || contains_dev {
            return Some(mon);
        }
    }
    fallback
}

/// Move a mapped GTK4 window on X11 to `(x_dev, y_dev)` device pixels. No-op on Wayland.
#[cfg(target_os = "linux")]
pub fn move_x11_window(win: &gtk4::Window, x_dev: i32, y_dev: i32) -> bool {
    use std::ffi::c_void;

    if !win.is_mapped() {
        return false;
    }
    let Some(surface) = win.surface() else {
        return false;
    };
    let display = surface.display();
    if !surface.type_().name().starts_with("GdkX11")
        || !display.type_().name().starts_with("GdkX11")
    {
        return false;
    }
    type GdkX11DisplayGetXDisplayFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
    type GdkX11SurfaceGetXidFn = unsafe extern "C" fn(*mut c_void) -> libc::c_ulong;
    type XMoveWindowFn =
        unsafe extern "C" fn(*mut c_void, libc::c_ulong, libc::c_int, libc::c_int) -> libc::c_int;
    type XFlushFn = unsafe extern "C" fn(*mut c_void) -> libc::c_int;
    unsafe {
        let p_disp = libc::dlsym(libc::RTLD_DEFAULT, c"gdk_x11_display_get_xdisplay".as_ptr());
        let p_xid = libc::dlsym(libc::RTLD_DEFAULT, c"gdk_x11_surface_get_xid".as_ptr());
        let p_move = libc::dlsym(libc::RTLD_DEFAULT, c"XMoveWindow".as_ptr());
        let p_flush = libc::dlsym(libc::RTLD_DEFAULT, c"XFlush".as_ptr());
        if p_disp.is_null() || p_xid.is_null() || p_move.is_null() || p_flush.is_null() {
            return false;
        }
        let get_xdisplay: GdkX11DisplayGetXDisplayFn = std::mem::transmute(p_disp);
        let get_xid: GdkX11SurfaceGetXidFn = std::mem::transmute(p_xid);
        let move_window: XMoveWindowFn = std::mem::transmute(p_move);
        let flush: XFlushFn = std::mem::transmute(p_flush);
        let xdisplay = get_xdisplay(glib::object::ObjectType::as_ptr(&display).cast::<c_void>());
        let xid = get_xid(glib::object::ObjectType::as_ptr(&surface).cast::<c_void>());
        if xdisplay.is_null() || xid == 0 {
            return false;
        }
        move_window(xdisplay, xid, x_dev, y_dev);
        flush(xdisplay);
        true
    }
}

#[cfg(not(target_os = "linux"))]
pub fn move_x11_window(_win: &gtk4::Window, _x_dev: i32, _y_dev: i32) -> bool {
    false
}

/// Move and resize a mapped GTK4 window on X11 to `(x_dev, y_dev, w_dev, h_dev)` device pixels.
#[cfg(target_os = "linux")]
pub fn move_and_resize_x11_window(
    win: &gtk4::Window,
    x_dev: i32,
    y_dev: i32,
    w_dev: i32,
    h_dev: i32,
) -> bool {
    use std::ffi::c_void;

    if !win.is_mapped() {
        return false;
    }
    let Some(surface) = win.surface() else {
        return false;
    };
    let display = surface.display();
    if !surface.type_().name().starts_with("GdkX11")
        || !display.type_().name().starts_with("GdkX11")
    {
        return false;
    }
    type GdkX11DisplayGetXDisplayFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
    type GdkX11SurfaceGetXidFn = unsafe extern "C" fn(*mut c_void) -> libc::c_ulong;
    type XMoveResizeWindowFn = unsafe extern "C" fn(
        *mut c_void,
        libc::c_ulong,
        libc::c_int,
        libc::c_int,
        libc::c_uint,
        libc::c_uint,
    ) -> libc::c_int;
    type XFlushFn = unsafe extern "C" fn(*mut c_void) -> libc::c_int;
    unsafe {
        let p_disp = libc::dlsym(libc::RTLD_DEFAULT, c"gdk_x11_display_get_xdisplay".as_ptr());
        let p_xid = libc::dlsym(libc::RTLD_DEFAULT, c"gdk_x11_surface_get_xid".as_ptr());
        let p_mr = libc::dlsym(libc::RTLD_DEFAULT, c"XMoveResizeWindow".as_ptr());
        let p_flush = libc::dlsym(libc::RTLD_DEFAULT, c"XFlush".as_ptr());
        if p_disp.is_null() || p_xid.is_null() || p_mr.is_null() || p_flush.is_null() {
            return false;
        }
        let get_xdisplay: GdkX11DisplayGetXDisplayFn = std::mem::transmute(p_disp);
        let get_xid: GdkX11SurfaceGetXidFn = std::mem::transmute(p_xid);
        let move_resize: XMoveResizeWindowFn = std::mem::transmute(p_mr);
        let flush: XFlushFn = std::mem::transmute(p_flush);
        let xdisplay = get_xdisplay(glib::object::ObjectType::as_ptr(&display).cast::<c_void>());
        let xid = get_xid(glib::object::ObjectType::as_ptr(&surface).cast::<c_void>());
        if xdisplay.is_null() || xid == 0 {
            return false;
        }
        move_resize(
            xdisplay,
            xid,
            x_dev,
            y_dev,
            w_dev.max(1) as libc::c_uint,
            h_dev.max(1) as libc::c_uint,
        );
        flush(xdisplay);
        true
    }
}

#[cfg(not(target_os = "linux"))]
pub fn move_and_resize_x11_window(
    _win: &gtk4::Window,
    _x_dev: i32,
    _y_dev: i32,
    _w_dev: i32,
    _h_dev: i32,
) -> bool {
    false
}

/// Position a mapped non-focusable overlay pill top-center on the active cursor monitor on X11.
pub fn top_center_x11_window_on_cursor_monitor(
    win: &gtk4::Window,
    fallback_w: i32,
    top_margin_dip: i32,
) {
    let Some(surface) = win.surface() else {
        return;
    };
    let display = surface.display();
    let Some((_, cursor_mon)) = resolve_x11_monitors_and_cursor(&display, Some(&surface)) else {
        return;
    };
    let (_, nat_w, _, _) = win.measure(gtk4::Orientation::Horizontal, -1);
    let w_dip = nat_w.max(fallback_w) as f32;
    let wa = cursor_mon.work_area;
    let x_dip = (wa.x + (wa.width - w_dip) * 0.5).clamp(wa.x, wa.x + (wa.width - w_dip).max(0.0));
    let y_dip = wa.y + top_margin_dip.max(0) as f32;
    let sf = cursor_mon.scale.max(1) as f32;
    let _ = move_x11_window(win, (x_dip * sf).round() as i32, (y_dip * sf).round() as i32);
}

// =============================================================================
// #1809 — Brief Non-Focusable 1.8s Global Hotkey Status Toast Overlay
// =============================================================================

/// Non-focusable, click-through GTK4 overlay pill displaying global hotkey notices for `1.8s`
/// using SSOT `openscreen_app::hud_bounds::build_hotkey_notice` (PR #1809).
pub struct HotkeyStatusToastOverlay {
    pub window: gtk4::Window,
    dot: gtk4::Box,
    message_label: gtk4::Label,
    shortcut_label: gtk4::Label,
    generation: Rc<Cell<u64>>,
}

impl HotkeyStatusToastOverlay {
    pub fn new(app: &impl IsA<gtk4::Application>) -> Self {
        let window = gtk4::Window::builder()
            .application(app)
            .title("OpenScreen Status")
            .decorated(false)
            .resizable(false)
            .build();
        window.add_css_class("openscreen-hud-window");
        window.set_focusable(false);
        window.set_can_focus(false);
        window.set_can_target(false);

        let pill = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        pill.add_css_class("osd");
        pill.add_css_class("openscreen-hotkey-toast");
        pill.set_margin_top(6);
        pill.set_margin_bottom(6);
        pill.set_margin_start(6);
        pill.set_margin_end(6);

        let dot = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        dot.add_css_class("openscreen-hotkey-toast-dot");
        dot.add_css_class("openscreen-hotkey-toast-dot-mint");
        dot.set_valign(gtk4::Align::Center);

        let message_label = gtk4::Label::new(None);
        let shortcut_label = gtk4::Label::new(None);
        shortcut_label.add_css_class("openscreen-keycap");
        shortcut_label.set_visible(false);

        pill.append(&dot);
        pill.append(&message_label);
        pill.append(&shortcut_label);
        window.set_child(Some(&pill));

        Self {
            window,
            dot,
            message_label,
            shortcut_label,
            generation: Rc::new(Cell::new(0)),
        }
    }

    pub fn show_notice(&self, kind: HotkeyNoticeKind, shortcut: Option<&str>, locale: &str) {
        let payload = build_hotkey_notice(kind, shortcut, locale);
        self.message_label.set_text(&payload.message);
        if let Some(ref sc) = payload.shortcut_label {
            self.shortcut_label.set_text(sc);
            self.shortcut_label.set_visible(true);
        } else {
            self.shortcut_label.set_visible(false);
        }
        for cls in [
            "openscreen-hotkey-toast-dot-mint",
            "openscreen-hotkey-toast-dot-amber",
            "openscreen-hotkey-toast-dot-red",
            "openscreen-hotkey-toast-dot-neutral",
        ] {
            self.dot.remove_css_class(cls);
        }
        let accent_cls = match payload.accent.as_str() {
            "red" => "openscreen-hotkey-toast-dot-red",
            "amber" => "openscreen-hotkey-toast-dot-amber",
            "neutral" => "openscreen-hotkey-toast-dot-neutral",
            _ => "openscreen-hotkey-toast-dot-mint",
        };
        self.dot.add_css_class(accent_cls);

        let next_gen = self.generation.get().wrapping_add(1);
        self.generation.set(next_gen);

        // Use `set_visible(true)` rather than `present()` so this toast NEVER steals window focus.
        self.window.set_visible(true);
        let win_pos = self.window.downgrade();
        glib::idle_add_local_once(move || {
            if let Some(w) = win_pos.upgrade() {
                top_center_x11_window_on_cursor_monitor(&w, 220, 28);
            }
        });

        let gen_ref = Rc::clone(&self.generation);
        let win_hide = self.window.downgrade();
        glib::timeout_add_local_once(Duration::from_millis(payload.duration_ms.max(400)), move || {
            if gen_ref.get() == next_gen {
                if let Some(w) = win_hide.upgrade() {
                    w.set_visible(false);
                }
            }
        });
    }

    pub fn hide(&self) {
        self.generation.set(self.generation.get().wrapping_add(1));
        self.window.set_visible(false);
    }

    pub fn close(&self) {
        self.hide();
        self.window.close();
    }
}

// =============================================================================
// #1633 — Opt-In Sanitized Keystroke Monitor & Live Non-Focusable Pill Overlay
// =============================================================================

/// Raw physical key transition sampled by [`LinuxKeystrokeMonitor`] before passing through
/// SSOT `openscreen_app::hud_bounds::RecordingKeystrokeSession`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawKeystrokeSample {
    pub vk: u16,
    pub modifiers: u8,
    pub extended: bool,
    pub is_down: bool,
    pub pressed_at_mono_ms: u64,
}

/// Map an X11 modifier keysym to its portable `KEY_MOD_*` bitmask flag.
pub const fn x11_keysym_modifier_bit(keysym: u64) -> u8 {
    match keysym {
        0xFFE1 | 0xFFE2 => KEY_MOD_SHIFT,            // XK_Shift_L / R
        0xFFE3 | 0xFFE4 => KEY_MOD_CTRL,             // XK_Control_L / R
        0xFFE7..=0xFFEA => KEY_MOD_ALT,              // XK_Meta_L/R / Alt_L/R
        0xFFEB | 0xFFEC => KEY_MOD_META,             // XK_Super_L / R
        _ => 0,
    }
}

/// Map an X11 keysym to a portable Win32/USB virtual-key code + `extended` flag
/// compatible with `openscreen_core::keystrokes::sanitize_keystroke_event`.
pub const fn x11_keysym_to_vk(keysym: u64) -> Option<(u16, bool)> {
    let pair = match keysym {
        0x0061..=0x007A => ((keysym as u16) - 32, false), // 'a'..='z' -> 'A'..='Z'
        0x0041..=0x005A => (keysym as u16, false),        // 'A'..='Z'
        0x0030..=0x0039 => (keysym as u16, false),        // '0'..='9'
        0x0020 => (0x20, false),                          // Space
        0xFF08 => (0x08, false),                          // BackSpace
        0xFF09 => (0x09, false),                          // Tab
        0xFF0D => (0x0D, false),                          // Return
        0xFF8D => (0x0D, true),                           // KP_Enter (extended)
        0xFF1B => (0x1B, false),                          // Escape
        0xFF55 => (0x21, true),                           // Page_Up
        0xFF56 => (0x22, true),                           // Page_Down
        0xFF57 => (0x23, true),                           // End
        0xFF50 => (0x24, true),                           // Home
        0xFF51 => (0x25, true),                           // Left
        0xFF52 => (0x26, true),                           // Up
        0xFF53 => (0x27, true),                           // Right
        0xFF54 => (0x28, true),                           // Down
        0xFF61 => (0x2C, true),                           // Print
        0xFF63 => (0x2D, true),                           // Insert
        0xFFFF => (0x2E, true),                           // Delete
        0xFFBE..=0xFFD5 => (0x70 + (keysym - 0xFFBE) as u16, false), // F1..F24
        0x003B => (0xBA, false),                          // ;
        0x003D => (0xBB, false),                          // =
        0x002C => (0xBC, false),                          // ,
        0x002D => (0xBD, false),                          // -
        0x002E => (0xBE, false),                          // .
        0x002F => (0xBF, false),                          // /
        0x0060 => (0xC0, false),                          // `
        0x005B => (0xDB, false),                          // [
        0x005C => (0xDC, false),                          // \
        0x005D => (0xDD, false),                          // ]
        0x0027 => (0xDE, false),                          // '
        _ => return None,
    };
    Some(pair)
}

/// Pure X11 256-bit keymap diff yielding physical keydown/keyup transitions with active modifier mask.
pub fn diff_x11_keymap(
    prev: &[u8; 32],
    next: &[u8; 32],
    keycode_to_sym: impl Fn(u8) -> u64,
    mono_ms: u64,
) -> Vec<RawKeystrokeSample> {
    let mut modifiers = 0u8;
    for (byte_idx, &bits) in next.iter().enumerate() {
        if bits == 0 {
            continue;
        }
        for bit in 0..8u8 {
            if (bits & (1u8 << bit)) != 0 {
                let code = (byte_idx as u8) * 8 + bit;
                modifiers |= x11_keysym_modifier_bit(keycode_to_sym(code));
            }
        }
    }

    let mut out = Vec::new();
    for (byte_idx, (&prev_bits, &next_bits)) in prev.iter().zip(next.iter()).enumerate() {
        let changed = prev_bits ^ next_bits;
        if changed == 0 {
            continue;
        }
        for bit in 0..8u8 {
            let mask = 1u8 << bit;
            if (changed & mask) == 0 {
                continue;
            }
            let code = (byte_idx as u8) * 8 + bit;
            let sym = keycode_to_sym(code);
            if x11_keysym_modifier_bit(sym) != 0 {
                continue;
            }
            let Some((vk, extended)) = x11_keysym_to_vk(sym) else {
                continue;
            };
            let is_down = (next_bits & mask) != 0;
            out.push(RawKeystrokeSample {
                vk,
                modifiers,
                extended,
                is_down,
                pressed_at_mono_ms: mono_ms,
            });
        }
    }
    out
}

/// Opt-in background X11 `XQueryKeymap` keystroke sampler (never grabs keys; only started when
/// `RecordingPrefs::keystroke_overlay_enabled` is `true` and a take is live).
pub struct LinuxKeystrokeMonitor {
    stop_flag: Arc<AtomicBool>,
    rx: Receiver<RawKeystrokeSample>,
    started_at: Instant,
    _worker: Option<JoinHandle<()>>,
}

impl LinuxKeystrokeMonitor {
    pub fn start() -> Self {
        let stop_flag = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel::<RawKeystrokeSample>();
        let started_at = Instant::now();

        let worker = {
            let stop_ref = Arc::clone(&stop_flag);
            let origin = started_at;
            std::thread::Builder::new()
                .name("openscreen-linux-keystrokes".into())
                .spawn(move || {
                    run_x11_keystroke_sampler(stop_ref, origin, tx);
                })
                .ok()
        };

        Self {
            stop_flag,
            rx,
            started_at,
            _worker: worker,
        }
    }

    pub fn mono_ms(&self) -> u64 {
        self.started_at.elapsed().as_millis() as u64
    }

    pub fn poll_samples(&self) -> Vec<RawKeystrokeSample> {
        let mut out = Vec::new();
        while let Ok(s) = self.rx.try_recv() {
            out.push(s);
        }
        out
    }

    pub fn stop(&self) {
        self.stop_flag.store(true, Ordering::SeqCst);
    }
}

impl Drop for LinuxKeystrokeMonitor {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(target_os = "linux")]
fn run_x11_keystroke_sampler(
    stop: Arc<AtomicBool>,
    origin: Instant,
    tx: Sender<RawKeystrokeSample>,
) {
    if std::env::var("DISPLAY").ok().is_none_or(|d| d.trim().is_empty()) {
        return;
    }
    unsafe {
        let lib = libc::dlopen(c"libX11.so.6".as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
        if lib.is_null() {
            return;
        }
        type XOpenDisplayFn = unsafe extern "C" fn(*const libc::c_char) -> *mut libc::c_void;
        type XCloseDisplayFn = unsafe extern "C" fn(*mut libc::c_void) -> libc::c_int;
        type XQueryKeymapFn = unsafe extern "C" fn(*mut libc::c_void, *mut u8) -> libc::c_int;
        type XkbKeycodeToKeysymFn =
            unsafe extern "C" fn(*mut libc::c_void, u8, libc::c_uint, libc::c_uint) -> libc::c_ulong;
        type XKeycodeToKeysymFn =
            unsafe extern "C" fn(*mut libc::c_void, u8, libc::c_int) -> libc::c_ulong;

        let p_open = libc::dlsym(lib, c"XOpenDisplay".as_ptr());
        let p_close = libc::dlsym(lib, c"XCloseDisplay".as_ptr());
        let p_keymap = libc::dlsym(lib, c"XQueryKeymap".as_ptr());
        let p_xkb = libc::dlsym(lib, c"XkbKeycodeToKeysym".as_ptr());
        let p_legacy = libc::dlsym(lib, c"XKeycodeToKeysym".as_ptr());
        if p_open.is_null()
            || p_close.is_null()
            || p_keymap.is_null()
            || (p_xkb.is_null() && p_legacy.is_null())
        {
            libc::dlclose(lib);
            return;
        }
        let x_open: XOpenDisplayFn = std::mem::transmute(p_open);
        let x_close: XCloseDisplayFn = std::mem::transmute(p_close);
        let x_keymap: XQueryKeymapFn = std::mem::transmute(p_keymap);
        let xkb_sym: Option<XkbKeycodeToKeysymFn> =
            (!p_xkb.is_null()).then(|| std::mem::transmute(p_xkb));
        let legacy_sym: Option<XKeycodeToKeysymFn> =
            (!p_legacy.is_null()).then(|| std::mem::transmute(p_legacy));

        let dpy = x_open(std::ptr::null());
        if dpy.is_null() {
            libc::dlclose(lib);
            return;
        }

        // Pre-cache keycode -> keysym lookup table (256 entries) so the 15ms poll loop has zero X11 round-trips.
        let mut sym_table = [0u64; 256];
        for (code, slot) in sym_table.iter_mut().enumerate().skip(8) {
            let kc = code as u8;
            let sym = if let Some(f) = xkb_sym {
                f(dpy, kc, 0, 0) as u64
            } else if let Some(f) = legacy_sym {
                f(dpy, kc, 0) as u64
            } else {
                0
            };
            *slot = sym;
        }

        let mut prev = [0u8; 32];
        let _ = x_keymap(dpy, prev.as_mut_ptr());
        let mut next = [0u8; 32];
        while !stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(15));
            if stop.load(Ordering::Relaxed) {
                break;
            }
            let _ = x_keymap(dpy, next.as_mut_ptr());
            if next != prev {
                let mono_ms = origin.elapsed().as_millis() as u64;
                for sample in diff_x11_keymap(&prev, &next, |c| sym_table[usize::from(c)], mono_ms) {
                    if tx.send(sample).is_err() {
                        x_close(dpy);
                        libc::dlclose(lib);
                        return;
                    }
                }
                prev = next;
            }
        }
        x_close(dpy);
        libc::dlclose(lib);
    }
}

#[cfg(not(target_os = "linux"))]
fn run_x11_keystroke_sampler(
    _stop: Arc<AtomicBool>,
    _origin: Instant,
    _tx: Sender<RawKeystrokeSample>,
) {
}

/// Non-focusable, click-through live keystroke badge pill shown top-center while recording when
/// opt-in `keystroke_overlay_enabled` is active (PR #1633).
pub struct LiveKeystrokePillOverlay {
    pub window: gtk4::Window,
    label: gtk4::Label,
    generation: Rc<Cell<u64>>,
}

impl LiveKeystrokePillOverlay {
    pub fn new(app: &impl IsA<gtk4::Application>) -> Self {
        let window = gtk4::Window::builder()
            .application(app)
            .title("Keystrokes")
            .decorated(false)
            .resizable(false)
            .build();
        window.add_css_class("openscreen-hud-window");
        window.set_focusable(false);
        window.set_can_focus(false);
        window.set_can_target(false);

        let label = gtk4::Label::new(None);
        label.add_css_class("osd");
        label.add_css_class("openscreen-keystroke-live-pill");
        label.set_margin_top(6);
        label.set_margin_bottom(6);
        label.set_margin_start(6);
        label.set_margin_end(6);
        window.set_child(Some(&label));

        Self {
            window,
            label,
            generation: Rc::new(Cell::new(0)),
        }
    }

    pub fn show_label(&self, text: &str) {
        if text.trim().is_empty() {
            return;
        }
        self.label.set_text(text);
        let next_gen = self.generation.get().wrapping_add(1);
        self.generation.set(next_gen);
        self.window.set_visible(true);
        let win_pos = self.window.downgrade();
        glib::idle_add_local_once(move || {
            if let Some(w) = win_pos.upgrade() {
                top_center_x11_window_on_cursor_monitor(&w, 140, 68);
            }
        });
        let gen_ref = Rc::clone(&self.generation);
        let win_hide = self.window.downgrade();
        glib::timeout_add_local_once(
            Duration::from_millis(DEFAULT_KEYSTROKE_BADGE_DURATION_MS),
            move || {
                if gen_ref.get() == next_gen {
                    if let Some(w) = win_hide.upgrade() {
                        w.set_visible(false);
                    }
                }
            },
        );
    }

    pub fn hide(&self) {
        self.generation.set(self.generation.get().wrapping_add(1));
        self.window.set_visible(false);
    }

    pub fn close(&self) {
        self.hide();
        self.window.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hud_wayland_policy_hides_instead_of_minimizing_and_shrinks_camera_1x1() {
        let mut policy = HudWaylandPolicy::new(DesktopSessionKind::Wayland);
        policy.camera_active = true;
        assert_eq!(policy.camera_preview_dimensions(), (240, 135));

        let cmd = policy.hide_bar();
        assert_eq!(cmd, HudWindowCommand::Hide);
        assert!(!policy.hud_visible);
        assert_eq!(policy.camera_preview_dimensions(), (1, 1));

        let show = policy.show_bar();
        assert_eq!(show, HudWindowCommand::ShowAndPresent);
        assert!(policy.hud_visible);
        assert_eq!(policy.camera_preview_dimensions(), (240, 135));

        assert_eq!(default_openscreen_shortcuts().len(), 5);
        for &action in ShortcutActionId::global_actions() {
            let pid = global_shortcut_portal_id(action);
            assert_eq!(shortcut_action_from_portal_id(pid), Some(action));
        }

        // #1820: Active cursor monitor selection + Wayland no-op guard
        let left_mon = X11MonitorInfo {
            display_id: 0,
            geometry: DisplayWorkArea {
                x: -1920.0,
                y: 0.0,
                width: 1920.0,
                height: 1080.0,
            },
            work_area: DisplayWorkArea {
                x: -1920.0,
                y: 28.0,
                width: 1920.0,
                height: 1052.0,
            },
            scale: 1,
        };
        let main_mon = X11MonitorInfo {
            display_id: 1,
            geometry: DisplayWorkArea {
                x: 0.0,
                y: 0.0,
                width: 2560.0,
                height: 1440.0,
            },
            work_area: DisplayWorkArea {
                x: 0.0,
                y: 32.0,
                width: 2560.0,
                height: 1408.0,
            },
            scale: 1,
        };
        let picked = find_monitor_containing_point(&[left_mon, main_mon], -400.0, 500.0).unwrap();
        assert_eq!(picked.display_id, 0);
        assert!(compute_hud_cursor_display_target(
            1,
            &picked,
            640.0,
            56.0,
            false,
            false,
            DesktopSessionKind::Wayland,
            false,
        )
        .is_none());
        let target = compute_hud_cursor_display_target(
            1,
            &picked,
            640.0,
            56.0,
            false,
            false,
            DesktopSessionKind::X11,
            false,
        )
        .unwrap();
        assert!((target.x + target.width * 0.5 - (-960.0)).abs() <= 1.0);
        // Same monitor does not move unless `force_initial`
        assert!(compute_hud_cursor_display_target(
            0,
            &picked,
            640.0,
            56.0,
            false,
            false,
            DesktopSessionKind::X11,
            false,
        )
        .is_none());

        // #1633: X11 keymap diff extracts modifier + shortcut keydown/keyup accurately
        let mut prev = [0u8; 32];
        let mut next = [0u8; 32];
        // keycode 37 = Ctrl_L, keycode 54 = 'c'
        next[37 / 8] |= 1u8 << (37 % 8);
        next[54 / 8] |= 1u8 << (54 % 8);
        let lookup = |code: u8| match code {
            37 => 0xFFE3, // XK_Control_L
            54 => 0x0063, // XK_c
            _ => 0,
        };
        let samples = diff_x11_keymap(&prev, &next, lookup, 123);
        assert_eq!(samples.len(), 1);
        assert_eq!(samples[0].vk, b'C' as u16);
        assert_eq!(samples[0].modifiers, KEY_MOD_CTRL);
        assert!(samples[0].is_down);
        prev = next;
        next[54 / 8] &= !(1u8 << (54 % 8));
        let releases = diff_x11_keymap(&prev, &next, lookup, 180);
        assert_eq!(releases.len(), 1);
        assert!(!releases[0].is_down);

        let idle = decode_sni_pixmap(OFFICIAL_TRAY_PNG).expect("idle tray PNG decodes");
        assert_eq!((idle.0, idle.1), (32, 32));
        assert_eq!(idle.2.len(), 32 * 32 * 4);

        let rec = decode_sni_pixmap(OFFICIAL_REC_TRAY_PNG).expect("recording tray PNG decodes");
        assert_eq!((rec.0, rec.1), (32, 32));
        assert_eq!(rec.2.len(), 32 * 32 * 4);

        let added_empty = add_gsettings_custom_keybinding("@as []", GNOME_OPEN_SHORTCUT_PATH);
        assert_eq!(added_empty, format!("['{GNOME_OPEN_SHORTCUT_PATH}']"));
        let added_existing = add_gsettings_custom_keybinding(
            "['/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/custom0/']",
            GNOME_OPEN_SHORTCUT_PATH,
        );
        assert!(added_existing.contains("custom0/") && added_existing.contains("openscreen-open-app/"));
        let idempotent = add_gsettings_custom_keybinding(&added_existing, GNOME_OPEN_SHORTCUT_PATH);
        assert_eq!(idempotent, added_existing);
        let removed = remove_gsettings_custom_keybinding(&added_existing, GNOME_OPEN_SHORTCUT_PATH);
        assert_eq!(
            removed,
            "['/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/custom0/']"
        );
        assert_eq!(
            remove_gsettings_custom_keybinding(&added_empty, GNOME_OPEN_SHORTCUT_PATH),
            "@as []"
        );
    }

    #[test]
    fn desktop_supports_taskbar_minimize_covers_standard_shells_tiling_wms_and_headless() {
        // Headless and Hyprland sessions always return false.
        assert!(!desktop_supports_taskbar_minimize(
            DesktopSessionKind::Headless,
            "GNOME",
            false,
        ));
        assert!(!desktop_supports_taskbar_minimize(
            DesktopSessionKind::Headless,
            "",
            false,
        ));
        assert!(!desktop_supports_taskbar_minimize(
            DesktopSessionKind::Wayland,
            "GNOME",
            true,
        ));
        assert!(!desktop_supports_taskbar_minimize(
            DesktopSessionKind::X11,
            "KDE",
            true,
        ));

        // Tiling WMs return false on both Wayland and X11, even when paired with GNOME.
        for tiling in [
            "sway",
            "SWAY",
            "i3",
            "i3:GNOME",
            "i3-with-shmlog",
            "bspwm",
            "dwm",
            "river",
            "niri",
            "qtile",
            "awesome",
            "Hyprland",
            "hyprland",
        ] {
            assert!(
                !desktop_supports_taskbar_minimize(DesktopSessionKind::Wayland, tiling, false),
                "expected tiling WM `{tiling}` on Wayland to disable taskbar minimize"
            );
            assert!(
                !desktop_supports_taskbar_minimize(DesktopSessionKind::X11, tiling, false),
                "expected tiling WM `{tiling}` on X11 to disable taskbar minimize"
            );
        }

        // Standard desktop shells with a taskbar/dock return true on Wayland and X11.
        for shell in [
            "GNOME",
            "ubuntu:GNOME",
            "GNOME-Classic:GNOME",
            "KDE",
            "KDE:plasma",
            "XFCE",
            "X-XFCE",
            "CINNAMON",
            "X-Cinnamon",
            "MATE",
            "BUDGIE",
            "Budgie:GNOME",
            "LXQT",
            "LXQt",
            "COSMIC",
            "PANTHEON",
            "Pantheon",
            "UNITY",
            "Unity:Unity7:ubuntu",
        ] {
            assert!(
                desktop_supports_taskbar_minimize(DesktopSessionKind::Wayland, shell, false),
                "expected standard desktop `{shell}` on Wayland to support taskbar minimize"
            );
            assert!(
                desktop_supports_taskbar_minimize(DesktopSessionKind::X11, shell, false),
                "expected standard desktop `{shell}` on X11 to support taskbar minimize"
            );
        }

        // Non-tiling X11 falls back to true; unknown Wayland compositor falls back safely to false.
        assert!(desktop_supports_taskbar_minimize(
            DesktopSessionKind::X11,
            "",
            false,
        ));
        assert!(desktop_supports_taskbar_minimize(
            DesktopSessionKind::X11,
            "Openbox",
            false,
        ));
        assert!(!desktop_supports_taskbar_minimize(
            DesktopSessionKind::Wayland,
            "",
            false,
        ));
        assert!(!desktop_supports_taskbar_minimize(
            DesktopSessionKind::Wayland,
            "custom-compositor",
            false,
        ));
    }

    #[test]
    fn hud_wayland_policy_hide_bar_for_user_minimizes_or_hides_and_shrinks_camera() {
        let mut policy = HudWaylandPolicy::new(DesktopSessionKind::Wayland);
        policy.camera_active = true;
        assert_eq!(policy.camera_preview_dimensions(), (240, 135));

        // Standard desktop user hide -> Minimize + 1x1 camera shrink.
        assert_eq!(policy.hide_bar_for_user(true), HudWindowCommand::Minimize);
        assert!(!policy.hud_visible);
        assert_eq!(policy.camera_preview_dimensions(), (1, 1));

        // Restore resets visibility and camera dimensions.
        assert_eq!(policy.show_bar(), HudWindowCommand::ShowAndPresent);
        assert!(policy.hud_visible);
        assert_eq!(policy.camera_preview_dimensions(), (240, 135));

        // Hyprland / tiling / headless user hide -> Hide + 1x1 camera shrink.
        assert_eq!(policy.hide_bar_for_user(false), HudWindowCommand::Hide);
        assert!(!policy.hud_visible);
        assert_eq!(policy.camera_preview_dimensions(), (1, 1));

        // Internal hide_bar() always returns Hide regardless of session.
        for session in [
            DesktopSessionKind::Wayland,
            DesktopSessionKind::X11,
            DesktopSessionKind::Headless,
        ] {
            let mut p = HudWaylandPolicy::new(session);
            assert_eq!(p.hide_bar(), HudWindowCommand::Hide);
        }
    }

    #[test]
    fn dbusmenu_layout_and_actions_match_canonical_ui_spec_states() {
        // 1. Idle (unmanaged channel, no update ready, no latest recording yet)
        let mut st = TrayState::default();
        let idle = build_tray_menu_items(&st);
        let idle_ids: Vec<i32> = idle.iter().map(|i| i.id).collect();
        assert_eq!(
            idle_ids,
            vec![
                MENU_ID_OPEN,
                MENU_ID_OPEN_RECORDINGS_FOLDER,
                MENU_ID_CHECK_UPDATES,
                MENU_ID_SEP_1,
                MENU_ID_ABOUT,
                MENU_ID_SAVE_DIAGNOSTICS,
                MENU_ID_SEP_2,
                MENU_ID_QUIT,
            ]
        );
        let idle_labels: Vec<&str> = idle.iter().map(|i| i.label.as_str()).collect();
        assert_eq!(
            idle_labels,
            vec![
                "Open OpenScreen",
                "Open Recordings Folder",
                "Check for Updates",
                "",
                "About OpenScreen",
                "Save Diagnostics",
                "",
                "Quit",
            ]
        );
        assert_eq!(
            tray_menu_action_for_id(&st, MENU_ID_OPEN),
            Some(TrayAction::Open)
        );
        assert_eq!(
            tray_menu_action_for_id(&st, MENU_ID_OPEN_RECORDINGS_FOLDER),
            Some(TrayAction::OpenRecordingsFolder)
        );
        assert_eq!(
            tray_menu_action_for_id(&st, MENU_ID_REVEAL_LATEST_RECORDING),
            None
        );
        assert_eq!(tray_menu_action_for_id(&st, MENU_ID_UPDATE_NOW), None);
        assert_eq!(
            tray_menu_action_for_id(&st, MENU_ID_CHECK_UPDATES),
            Some(TrayAction::CheckUpdates)
        );
        assert_eq!(
            tray_menu_action_for_id(&st, MENU_ID_ABOUT),
            Some(TrayAction::About)
        );
        assert_eq!(
            tray_menu_action_for_id(&st, MENU_ID_SAVE_DIAGNOSTICS),
            Some(TrayAction::SaveDiagnostics)
        );
        assert_eq!(
            tray_menu_action_for_id(&st, MENU_ID_QUIT),
            Some(TrayAction::Quit)
        );
        assert_eq!(tray_menu_action_for_id(&st, MENU_ID_STOP_RECORDING), None);

        // 2. Idle + update ready + latest recording present
        assert!(st.set_latest_recording_path(Some(PathBuf::from("/tmp/take-1.mp4"))));
        assert_eq!(st.menu_revision, 2);
        assert!(st.set_update_version(Some("v3.1.0".to_string())));
        assert_eq!(st.menu_revision, 3);
        let upd = build_tray_menu_items(&st);
        let upd_ids: Vec<i32> = upd.iter().map(|i| i.id).collect();
        assert_eq!(
            upd_ids,
            vec![
                MENU_ID_OPEN,
                MENU_ID_OPEN_RECORDINGS_FOLDER,
                MENU_ID_REVEAL_LATEST_RECORDING,
                MENU_ID_UPDATE_NOW,
                MENU_ID_CHECK_UPDATES,
                MENU_ID_SEP_1,
                MENU_ID_ABOUT,
                MENU_ID_SAVE_DIAGNOSTICS,
                MENU_ID_SEP_2,
                MENU_ID_QUIT,
            ]
        );
        assert_eq!(upd[2].label, "Reveal Latest Recording");
        assert_eq!(upd[3].label, "Update to v3.1.0");
        assert_eq!(
            tray_menu_action_for_id(&st, MENU_ID_REVEAL_LATEST_RECORDING),
            Some(TrayAction::RevealLatestRecording)
        );
        assert_eq!(
            tray_menu_action_for_id(&st, MENU_ID_UPDATE_NOW),
            Some(TrayAction::UpdateNow)
        );
        // Verify child encoding produces a valid zvariant OwnedValue matching `(ia{sv}av)`
        let child_val = encode_dbusmenu_child(upd[3].id, item_menu_props(&upd[3], &[]));
        assert!(matches!(&*child_val, Value::Structure(_)));
        assert_eq!(child_val.value_signature().as_str(), "(ia{sv}av)");
        let label_only = item_menu_props(&upd[3], &["label".to_string()]);
        assert_eq!(label_only.len(), 1);
        assert!(label_only.contains_key("label"));
        let root_props = root_menu_props(&[]);
        assert!(root_props.contains_key("children-display"));

        // 3. Idle + managed channel (Flatpak/Snap/Nix hides BOTH update items even if version set)
        st.managed_channel = true;
        let managed = build_tray_menu_items(&st);
        let managed_ids: Vec<i32> = managed.iter().map(|i| i.id).collect();
        assert_eq!(
            managed_ids,
            vec![
                MENU_ID_OPEN,
                MENU_ID_OPEN_RECORDINGS_FOLDER,
                MENU_ID_REVEAL_LATEST_RECORDING,
                MENU_ID_SEP_1,
                MENU_ID_ABOUT,
                MENU_ID_SAVE_DIAGNOSTICS,
                MENU_ID_SEP_2,
                MENU_ID_QUIT,
            ]
        );
        assert_eq!(tray_menu_action_for_id(&st, MENU_ID_UPDATE_NOW), None);
        assert_eq!(tray_menu_action_for_id(&st, MENU_ID_CHECK_UPDATES), None);

        // 4. Recording state: ONLY Stop Recording
        st.managed_channel = false;
        assert!(st.set_recording(true));
        assert_eq!(st.menu_revision, 4);
        let rec_items = build_tray_menu_items(&st);
        assert_eq!(rec_items.len(), 1);
        assert_eq!(rec_items[0].id, MENU_ID_STOP_RECORDING);
        assert_eq!(rec_items[0].label, "Stop Recording");
        assert_eq!(
            tray_menu_action_for_id(&st, MENU_ID_STOP_RECORDING),
            Some(TrayAction::StopRecording)
        );
        assert_eq!(tray_menu_action_for_id(&st, MENU_ID_OPEN), None);
        assert_eq!(tray_menu_action_for_id(&st, MENU_ID_OPEN_RECORDINGS_FOLDER), None);
        assert_eq!(tray_menu_action_for_id(&st, MENU_ID_QUIT), None);
    }
}
