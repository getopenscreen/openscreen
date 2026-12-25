//! Linux desktop & Wayland shell integration:
//! - Wayland-safe HUD window behavior (`hide()` instead of `minimize()`, camera `1x1` reduction)
//! - `org.kde.StatusNotifierItem` D-Bus tray icon via pure-Rust `zbus`
//! - `org.freedesktop.portal.GlobalShortcuts` portal via `ashpd`

use std::collections::HashMap;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, OnceLock};

use anyhow::Result;
use ashpd::desktop::global_shortcuts::{GlobalShortcuts, NewShortcut};
use ashpd::WindowIdentifier;
use futures_util::StreamExt;
use gtk4::gdk::prelude::*;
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

/// Wayland-safe HUD visibility policy:
/// - Never calls `minimize()` on Wayland floating bars (compositors ignore or disable it);
///   uses `hide()` (`set_visible(false)`) and `present()` to restore.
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
        // Wayland-safe: always hide rather than minimize.
        match self.session {
            DesktopSessionKind::Wayland | DesktopSessionKind::Headless => HudWindowCommand::Hide,
            DesktopSessionKind::X11 => HudWindowCommand::Hide,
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
    ShowAndPresent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    Activate,
    Open,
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
}

/// Build the canonical tray menu matching `openscreen_app::ui_spec::canonical_ui_spec()`.
/// - Recording: ONLY `Stop Recording`.
/// - Idle: `Open OpenScreen`, optional `Update to vX.Y.Z` (when ready & not managed),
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

    let mut items = vec![TrayMenuItem {
        id: MENU_ID_OPEN,
        kind: TrayMenuItemKind::Standard,
        label: "Open OpenScreen".to_string(),
        enabled: true,
        visible: true,
        action: Some(TrayAction::Open),
    }];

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

pub fn default_openscreen_shortcuts() -> Vec<ShortcutSpec> {
    vec![
        ShortcutSpec {
            id: "open-app".to_string(),
            description: "Open or focus OpenScreen".to_string(),
            preferred_trigger: "<Control><Shift>o".to_string(),
        },
        ShortcutSpec {
            id: "toggle-record".to_string(),
            description: "Start or stop screen recording".to_string(),
            preferred_trigger: "<Control><Shift>r".to_string(),
        },
    ]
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

    let steps: &[&[&str]] = &[
        &["set", GNOME_CUSTOM_KEY_SCHEMA, "name", "OpenScreen — Open or Focus"],
        &["set", GNOME_CUSTOM_KEY_SCHEMA, "binding", "<Control><Shift>o"],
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

/// X11 `XGrabKey` fallback via `dlopen("libX11.so.6")` when `org.freedesktop.portal.GlobalShortcuts`
/// is unavailable on X11 sessions (zero extra crate dependency).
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
        type XSelectInputFn = unsafe extern "C" fn(*mut libc::c_void, libc::c_ulong, libc::c_long) -> libc::c_int;
        type XPendingFn = unsafe extern "C" fn(*mut libc::c_void) -> libc::c_int;
        type XNextEventFn = unsafe extern "C" fn(*mut libc::c_void, *mut u8) -> libc::c_int;
        type XFlushFn = unsafe extern "C" fn(*mut libc::c_void) -> libc::c_int;
        type XErrorHandlerFn = unsafe extern "C" fn(*mut libc::c_void, *mut libc::c_void) -> libc::c_int;
        type XSetErrorHandlerFn = unsafe extern "C" fn(Option<XErrorHandlerFn>) -> Option<XErrorHandlerFn>;

        unsafe extern "C" fn ignore_x11_error(_dpy: *mut libc::c_void, _err: *mut libc::c_void) -> libc::c_int {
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
        let x_keysym_to_code: XKeysymToKeycodeFn = load_sym!(c"XKeysymToKeycode", XKeysymToKeycodeFn);
        let x_grab_key: XGrabKeyFn = load_sym!(c"XGrabKey", XGrabKeyFn);
        let x_select_input: XSelectInputFn = load_sym!(c"XSelectInput", XSelectInputFn);
        let x_pending: XPendingFn = load_sym!(c"XPending", XPendingFn);
        let x_next_event: XNextEventFn = load_sym!(c"XNextEvent", XNextEventFn);
        let x_flush: XFlushFn = load_sym!(c"XFlush", XFlushFn);
        let x_set_error_handler: XSetErrorHandlerFn = load_sym!(c"XSetErrorHandler", XSetErrorHandlerFn);

        x_set_error_handler(Some(ignore_x11_error));

        let dpy = x_open(std::ptr::null());
        if dpy.is_null() {
            libc::dlclose(lib);
            return false;
        }
        let root = x_root(dpy);
        let code_o = x_keysym_to_code(dpy, 0x006f); // XK_o
        let code_r = x_keysym_to_code(dpy, 0x0072); // XK_r
        if code_o == 0 && code_r == 0 {
            x_close(dpy);
            libc::dlclose(lib);
            return false;
        }
        const SHIFT_MASK: libc::c_uint = 1 << 0;
        const LOCK_MASK: libc::c_uint = 1 << 1;
        const CONTROL_MASK: libc::c_uint = 1 << 2;
        const MOD2_MASK: libc::c_uint = 1 << 4;
        const GRAB_MODE_ASYNC: libc::c_int = 1;
        const KEY_PRESS_MASK: libc::c_long = 1 << 0;
        const KEY_PRESS_EVENT: i32 = 2;

        let base_mod = CONTROL_MASK | SHIFT_MASK;
        for extra in [0, LOCK_MASK, MOD2_MASK, LOCK_MASK | MOD2_MASK] {
            if code_o != 0 {
                x_grab_key(dpy, code_o as libc::c_int, base_mod | extra, root, 0, GRAB_MODE_ASYNC, GRAB_MODE_ASYNC);
            }
            if code_r != 0 {
                x_grab_key(dpy, code_r as libc::c_int, base_mod | extra, root, 0, GRAB_MODE_ASYNC, GRAB_MODE_ASYNC);
            }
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

        X11_SHORTCUTS_SHUTDOWN.store(false, std::sync::atomic::Ordering::SeqCst);
        let mut ev_buf = [0u64; 24];
        while !X11_SHORTCUTS_SHUTDOWN.load(std::sync::atomic::Ordering::Relaxed) {
            if x_pending(dpy) == 0 {
                std::thread::sleep(std::time::Duration::from_millis(25));
                continue;
            }
            let _ = x_next_event(dpy, ev_buf.as_mut_ptr() as *mut u8);
            let kev = &*(ev_buf.as_ptr() as *const XKeyEventPrefix);
            if kev.kind == KEY_PRESS_EVENT && (kev.state & base_mod) == base_mod {
                if code_o != 0 && kev.keycode == code_o as libc::c_uint {
                    on_activate("open-app".to_string());
                } else if code_r != 0 && kev.keycode == code_r as libc::c_uint {
                    on_activate("toggle-record".to_string());
                }
            }
        }
        x_close(dpy);
        libc::dlclose(lib);
        true
    }
}

/// Bind global shortcuts via `org.freedesktop.portal.GlobalShortcuts`, falling back cleanly on
/// Ubuntu 24.04 / GNOME 46 Wayland (`gsettings` custom keybinding -> D-Bus `Application.Activate`)
/// and X11 (`XGrabKey` via `libX11.so.6`).
pub async fn bind_global_shortcuts_with_fallback<F>(
    specs: &[ShortcutSpec],
    on_activate: F,
) -> GlobalShortcutsStatus
where
    F: FnMut(String) + Send + 'static,
{
    let on_activate = std::sync::Arc::new(std::sync::Mutex::new(on_activate));
    let portal_cb = std::sync::Arc::clone(&on_activate);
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
        return GlobalShortcutsStatus::Bound(vec!["open-app".to_string()]);
    }

    let x11_cb = std::sync::Arc::clone(&on_activate);
    if run_x11_global_shortcuts_loop(move |id| {
        if let Ok(mut cb) = x11_cb.lock() {
            cb(id);
        }
    }) {
        return GlobalShortcutsStatus::Bound(vec!["open-app".to_string(), "toggle-record".to_string()]);
    }

    status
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

        assert_eq!(default_openscreen_shortcuts().len(), 2);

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
    fn dbusmenu_layout_and_actions_match_canonical_ui_spec_states() {
        // 1. Idle (unmanaged channel, no update ready)
        let mut st = TrayState::default();
        let idle = build_tray_menu_items(&st);
        let idle_ids: Vec<i32> = idle.iter().map(|i| i.id).collect();
        assert_eq!(
            idle_ids,
            vec![
                MENU_ID_OPEN,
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

        // 2. Idle + update ready
        assert!(st.set_update_version(Some("v3.1.0".to_string())));
        assert_eq!(st.menu_revision, 2);
        let upd = build_tray_menu_items(&st);
        let upd_ids: Vec<i32> = upd.iter().map(|i| i.id).collect();
        assert_eq!(
            upd_ids,
            vec![
                MENU_ID_OPEN,
                MENU_ID_UPDATE_NOW,
                MENU_ID_CHECK_UPDATES,
                MENU_ID_SEP_1,
                MENU_ID_ABOUT,
                MENU_ID_SAVE_DIAGNOSTICS,
                MENU_ID_SEP_2,
                MENU_ID_QUIT,
            ]
        );
        assert_eq!(upd[1].label, "Update to v3.1.0");
        assert_eq!(
            tray_menu_action_for_id(&st, MENU_ID_UPDATE_NOW),
            Some(TrayAction::UpdateNow)
        );
        // Verify child encoding produces a valid zvariant OwnedValue matching `(ia{sv}av)`
        let child_val = encode_dbusmenu_child(upd[1].id, item_menu_props(&upd[1], &[]));
        assert!(matches!(&*child_val, Value::Structure(_)));
        assert_eq!(child_val.value_signature().as_str(), "(ia{sv}av)");
        let label_only = item_menu_props(&upd[1], &["label".to_string()]);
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
        assert_eq!(st.menu_revision, 3);
        let rec_items = build_tray_menu_items(&st);
        assert_eq!(rec_items.len(), 1);
        assert_eq!(rec_items[0].id, MENU_ID_STOP_RECORDING);
        assert_eq!(rec_items[0].label, "Stop Recording");
        assert_eq!(
            tray_menu_action_for_id(&st, MENU_ID_STOP_RECORDING),
            Some(TrayAction::StopRecording)
        );
        assert_eq!(tray_menu_action_for_id(&st, MENU_ID_OPEN), None);
        assert_eq!(tray_menu_action_for_id(&st, MENU_ID_QUIT), None);
    }
}
