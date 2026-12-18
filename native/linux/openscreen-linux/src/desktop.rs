//! Linux desktop & Wayland shell integration:
//! - Wayland-safe HUD window behavior (`hide()` instead of `minimize()`, camera `1x1` reduction)
//! - `org.kde.StatusNotifierItem` D-Bus tray icon via pure-Rust `zbus`
//! - `org.freedesktop.portal.GlobalShortcuts` portal via `ashpd`

use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, OnceLock};

use anyhow::Result;
use ashpd::desktop::global_shortcuts::{GlobalShortcuts, NewShortcut};
use ashpd::WindowIdentifier;
use futures_util::StreamExt;
use gtk4::gdk::prelude::*;
use zbus::interface;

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
    if session_type.eq_ignore_ascii_case("wayland")
        || std::env::var_os("WAYLAND_DISPLAY").is_some()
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
        (240, 180)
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
    StopRecording,
    ContextMenu(i32, i32),
}

#[derive(Debug, Clone)]
pub struct TrayState {
    pub title: String,
    pub recording: bool,
    pub icon_name: String,
}

impl Default for TrayState {
    fn default() -> Self {
        Self {
            title: "OpenScreen".to_string(),
            recording: false,
            icon_name: "camera-video-symbolic".to_string(),
        }
    }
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
}

/// Start the `org.kde.StatusNotifierItem` D-Bus service on the session bus and register it
/// with `org.kde.StatusNotifierWatcher` when available.
pub async fn start_status_notifier_item(
    state: Arc<Mutex<TrayState>>,
    tx: Sender<TrayAction>,
) -> Result<zbus::Connection> {
    let service = StatusNotifierItemService::new(state, tx);
    let bus_name = format!("org.kde.StatusNotifierItem-{}-1", std::process::id());
    let conn = zbus::connection::Builder::session()?
        .name(bus_name.as_str())?
        .serve_at("/StatusNotifierItem", service)?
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hud_wayland_policy_hides_instead_of_minimizing_and_shrinks_camera_1x1() {
        let mut policy = HudWaylandPolicy::new(DesktopSessionKind::Wayland);
        policy.camera_active = true;
        assert_eq!(policy.camera_preview_dimensions(), (240, 180));

        let cmd = policy.hide_bar();
        assert_eq!(cmd, HudWindowCommand::Hide);
        assert!(!policy.hud_visible);
        assert_eq!(policy.camera_preview_dimensions(), (1, 1));

        let show = policy.show_bar();
        assert_eq!(show, HudWindowCommand::ShowAndPresent);
        assert!(policy.hud_visible);
        assert_eq!(policy.camera_preview_dimensions(), (240, 180));

        assert_eq!(default_openscreen_shortcuts().len(), 2);

        let idle = decode_sni_pixmap(OFFICIAL_TRAY_PNG).expect("idle tray PNG decodes");
        assert_eq!((idle.0, idle.1), (32, 32));
        assert_eq!(idle.2.len(), 32 * 32 * 4);

        let rec = decode_sni_pixmap(OFFICIAL_REC_TRAY_PNG).expect("recording tray PNG decodes");
        assert_eq!((rec.0, rec.1), (32, 32));
        assert_eq!(rec.2.len(), 32 * 32 * 4);
    }
}
