//! Hyprland IPC window placement and decoration rules for GTK4 floating windows.
//!
//! Strictly gated on `HYPRLAND_INSTANCE_SIGNATURE` so GNOME, KDE, Sway, and X11
//! sessions execute zero IPC calls and keep their existing behavior untouched.
//!
//! Why this exists:
//! - On Wayland a client cannot position its own toplevel, and Hyprland centres
//!   every new floating window on its monitor. Setting a named Lua window rule
//!   (`hl.window_rule`) before mapping places the HUD bar at the bottom centre
//!   and its Device Settings panel next to the bar from frame 0, with post-map
//!   `move` + `pin` keeping both above maximized/fullscreen windows.
//! - Transparent overlays (the 3..2..1 countdown circle) get Hyprland's border,
//!   corner rounding, blur, and drop shadow around their entire rectangle unless
//!   an undecorated rule (`decorate = false, no_blur = true, no_shadow = true`)
//!   is installed before they map.
//! - Placements are serialized behind a single process-wide lock because
//!   Hyprland's `pin` dispatcher toggles: two overlapping placements reading
//!   `pinned: false` from their own `j/clients` snapshots would double-toggle
//!   and leave the window unpinned under fullscreen windows.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use serde::Deserialize;

const IPC_TIMEOUT: Duration = Duration::from_millis(250);

/// Gap between the HUD window and the bottom of the monitor work area (logical px).
pub const HUD_BOTTOM_MARGIN: i32 = 5;
/// Gap between the HUD bar and its Device Settings panel window (logical px).
pub const HUD_PANEL_GAP: i32 = 8;

/// Named Hyprland window rules (replaced in place as geometry updates).
pub const BAR_RULE: &str = "openscreen-hud-bar";
pub const PANEL_RULE: &str = "openscreen-hud-panel";
pub const COUNTDOWN_RULE: &str = "openscreen-countdown";

/// Fixed window titles matched by Hyprland rules (used ONLY under Hyprland).
pub const HUD_BAR_TITLE: &str = "OpenScreen recording bar";
pub const HUD_PANEL_TITLE: &str = "OpenScreen panel";
pub const COUNTDOWN_TITLE: &str = "OpenScreen countdown";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct HyprlandClient {
    pub address: String,
    pub pid: u32,
    pub title: String,
    pub at: [i32; 2],
    pub size: [i32; 2],
    pub monitor: i64,
    #[serde(default)]
    pub pinned: bool,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct HyprlandMonitor {
    pub id: i64,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub scale: f64,
    #[serde(default)]
    pub transform: i32,
    /// Logical px reserved by bars and docks: `[left, top, right, bottom]`.
    #[serde(default)]
    pub reserved: [i32; 4],
    /// The monitor a new window maps onto.
    #[serde(default)]
    pub focused: bool,
}

fn placement_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

/// Pure gating helper: true only on Linux when `HYPRLAND_INSTANCE_SIGNATURE` is non-empty.
pub fn runs_under_hyprland_in_env(signature: Option<&str>, is_linux: bool) -> bool {
    is_linux && signature.is_some_and(|s| !s.trim().is_empty())
}

/// Whether this process runs inside a Hyprland session.
pub fn runs_under_hyprland() -> bool {
    let sig = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").ok();
    runs_under_hyprland_in_env(sig.as_deref(), cfg!(target_os = "linux"))
}

/// Compute the Hyprland request socket path from explicit env values (no filesystem probe).
pub fn hyprland_socket_path_from(
    xdg_runtime_dir: Option<&str>,
    signature: Option<&str>,
) -> Option<PathBuf> {
    let sig = signature.map(str::trim).filter(|s| !s.is_empty())?;
    let runtime = xdg_runtime_dir.map(str::trim).filter(|s| !s.is_empty())?;
    Some(PathBuf::from(runtime).join("hypr").join(sig).join(".socket.sock"))
}

/// Resolve the live Hyprland request socket for this process, or `None` outside Hyprland.
/// Checks `$XDG_RUNTIME_DIR/hypr/<sig>/.socket.sock` first and `/tmp/hypr/<sig>/.socket.sock`
/// as fallback (Hyprland < 0.40).
pub fn hyprland_socket_path() -> Option<PathBuf> {
    if !runs_under_hyprland() {
        return None;
    }
    let sig = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").ok()?;
    let sig = sig.trim();
    if sig.is_empty() {
        return None;
    }
    let runtime = std::env::var("XDG_RUNTIME_DIR").ok();
    let candidates = [
        runtime
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|r| PathBuf::from(r).join("hypr").join(sig).join(".socket.sock")),
        Some(PathBuf::from("/tmp").join("hypr").join(sig).join(".socket.sock")),
    ];
    candidates.into_iter().flatten().find(|p| p.exists())
}

/// A monitor's usable area in logical px: logical output size less reserved bar/dock insets.
pub fn monitor_work_area(monitor: &HyprlandMonitor) -> Rect {
    let [left, top, right, bottom] = monitor.reserved;
    let scale = if monitor.scale.is_finite() && monitor.scale > 0.0 {
        monitor.scale
    } else {
        1.0
    };
    let (phys_w, phys_h) = if monitor.transform % 2 == 1 {
        (monitor.height, monitor.width)
    } else {
        (monitor.width, monitor.height)
    };
    let logical_w = (f64::from(phys_w) / scale).round() as i32;
    let logical_h = (f64::from(phys_h) / scale).round() as i32;
    Rect {
        x: monitor.x + left,
        y: monitor.y + top,
        width: (logical_w - left - right).max(1),
        height: (logical_h - top - bottom).max(1),
    }
}

/// Centred at the bottom of `work_area`, `margin` logical px above its bottom edge.
pub fn bar_position_at_bottom(bar: Size, work_area: Rect, margin: i32) -> (i32, i32) {
    let x = f64::from(work_area.x) + f64::from(work_area.width - bar.width) / 2.0;
    let y = f64::from(work_area.y + work_area.height - bar.height - margin);
    (x.round() as i32, y.round() as i32)
}

/// Centred horizontally on `bar`, above it by `gap`, or below it when there is not enough
/// room above and below either fits or offers more room, clamped inside `work_area`.
pub fn panel_position_near_bar(bar: Rect, panel: Size, work_area: Rect, gap: i32) -> (i32, i32) {
    let above = bar.y - gap - panel.height;
    let below = bar.y + bar.height + gap;
    let room_above = bar.y - gap - work_area.y;
    let room_below = work_area.y + work_area.height - below;
    let y = if panel.height > room_above {
        if panel.height <= room_below || room_below > room_above {
            below
        } else {
            above
        }
    } else {
        above
    };
    let x = f64::from(bar.x) + f64::from(bar.width - panel.width) / 2.0;
    let clamp = |value: f64, min: i32, max: i32| -> i32 {
        let hi = max.max(min);
        value.clamp(f64::from(min), f64::from(hi)).round() as i32
    };
    (
        clamp(x, work_area.x, work_area.x + work_area.width - panel.width),
        clamp(
            f64::from(y),
            work_area.y,
            work_area.y + work_area.height - panel.height,
        ),
    )
}

fn is_safe_rule_ident(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b' ')
}

fn is_safe_title(title: &str) -> bool {
    !title.is_empty()
        && title
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b' ')
}

/// Lua snippet that (re)defines a Hyprland window rule floating `title` at `size` and
/// monitor-relative `(x, y)`. Returns `None` if `title` or `rule_name` would require escaping.
pub fn window_placement_rule(
    rule_name: &str,
    title: &str,
    size: Size,
    x: i32,
    y: i32,
) -> Option<String> {
    if !is_safe_rule_ident(rule_name) || !is_safe_title(title) {
        return None;
    }
    Some(format!(
        "hl.window_rule({{ name = \"{rule_name}\", match = {{ title = \"^({title})$\" }}, \
         float = true, size = \"{} {}\", move = \"{x} {y}\" }})",
        size.width.max(1),
        size.height.max(1),
    ))
}

/// Lua snippet that (re)defines a Hyprland rule leaving `title` undecorated:
/// no border, no blur behind it, and no shadow (for transparent overlays such as Countdown).
pub fn undecorated_window_rule(rule_name: &str, title: &str) -> Option<String> {
    if !is_safe_rule_ident(rule_name) || !is_safe_title(title) {
        return None;
    }
    Some(format!(
        "hl.window_rule({{ name = \"{rule_name}\", match = {{ title = \"^({title})$\" }}, \
         decorate = false, no_blur = true, no_shadow = true }})"
    ))
}

fn request(socket_path: &Path, command: &str) -> Option<String> {
    let mut stream = UnixStream::connect(socket_path).ok()?;
    let _ = stream.set_read_timeout(Some(IPC_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IPC_TIMEOUT));
    stream.write_all(command.as_bytes()).ok()?;
    let mut reply = String::new();
    stream.read_to_string(&mut reply).ok()?;
    Some(reply)
}

fn request_json<T: for<'de> Deserialize<'de>>(socket_path: &Path, command: &str) -> Option<T> {
    let reply = request(socket_path, &format!("j/{command}"))?;
    serde_json::from_str(&reply).ok()
}

fn find_bar<'a>(
    clients: &'a [HyprlandClient],
    pid: u32,
    bar_title: &str,
    panel_title: &str,
    bar_size: Size,
) -> Option<&'a HyprlandClient> {
    clients
        .iter()
        .find(|c| c.pid == pid && c.title == bar_title)
        .or_else(|| {
            clients.iter().find(|c| {
                c.pid == pid
                    && c.title != panel_title
                    && c.size[0] == bar_size.width
                    && c.size[1] == bar_size.height
            })
        })
}

fn pin_client(socket_path: &Path, client: &HyprlandClient) {
    if client.pinned {
        return;
    }
    let target = format!("address:{}", client.address);
    for command in [
        format!("dispatch hl.dsp.window.pin({{ window = \"{target}\" }})"),
        format!("dispatch pin {target}"),
    ] {
        if request(socket_path, &command).is_some_and(|r| r.trim() == "ok") {
            return;
        }
    }
}

fn move_client(socket_path: &Path, address: &str, x: i32, y: i32) -> bool {
    let target = format!("address:{address}");
    for command in [
        format!("dispatch hl.dsp.window.move({{ x = {x}, y = {y}, window = \"{target}\" }})"),
        format!("dispatch movewindowpixel exact {x} {y},{target}"),
    ] {
        if request(socket_path, &command).is_some_and(|r| r.trim() == "ok") {
            return true;
        }
    }
    false
}

/// Set an undecorated window rule (`decorate = false, no_blur = true, no_shadow = true`) before show.
pub fn preset_undecorated_window(socket_path: &Path, rule_name: &str, title: &str) -> bool {
    let Some(rule) = undecorated_window_rule(rule_name, title) else {
        return false;
    };
    request(socket_path, &format!("eval {rule}")).is_some_and(|r| r.trim() == "ok")
}

/// Set a window rule mapping the HUD bar at bottom-centre of its monitor (or the focused monitor
/// before first map), at `bar_size`.
pub fn preset_hud_bar_placement(
    socket_path: &Path,
    pid: u32,
    bar_title: &str,
    panel_title: &str,
    bar_size: Size,
    margin: i32,
) -> bool {
    let Some(clients) = request_json::<Vec<HyprlandClient>>(socket_path, "clients") else {
        return false;
    };
    let Some(monitors) = request_json::<Vec<HyprlandMonitor>>(socket_path, "monitors") else {
        return false;
    };
    let bar = find_bar(&clients, pid, bar_title, panel_title, bar_size);
    let monitor = bar
        .and_then(|b| monitors.iter().find(|m| m.id == b.monitor))
        .or_else(|| monitors.iter().find(|m| m.focused))
        .or_else(|| monitors.first());
    let Some(monitor) = monitor else {
        return false;
    };
    let (x, y) = bar_position_at_bottom(bar_size, monitor_work_area(monitor), margin);
    let Some(rule) =
        window_placement_rule(BAR_RULE, bar_title, bar_size, x - monitor.x, y - monitor.y)
    else {
        return false;
    };
    request(socket_path, &format!("eval {rule}")).is_some_and(|r| r.trim() == "ok")
}

/// Move and pin the mapped HUD bar at the bottom centre of its monitor (serialized so `pin`
/// never double-toggles under concurrent calls).
pub fn place_hud_bar_at_bottom(
    socket_path: &Path,
    pid: u32,
    bar_title: &str,
    panel_title: &str,
    bar_size: Size,
    margin: i32,
) -> bool {
    let _guard = placement_lock().lock().unwrap_or_else(|e| e.into_inner());
    let Some(clients) = request_json::<Vec<HyprlandClient>>(socket_path, "clients") else {
        return false;
    };
    let Some(monitors) = request_json::<Vec<HyprlandMonitor>>(socket_path, "monitors") else {
        return false;
    };
    let Some(bar) = find_bar(&clients, pid, bar_title, panel_title, bar_size) else {
        return false;
    };
    let Some(monitor) = monitors.iter().find(|m| m.id == bar.monitor) else {
        return false;
    };
    let actual_size = Size {
        width: bar.size[0],
        height: bar.size[1],
    };
    let (x, y) = bar_position_at_bottom(actual_size, monitor_work_area(monitor), margin);
    pin_client(socket_path, bar);
    if x == bar.at[0] && y == bar.at[1] {
        return true;
    }
    move_client(socket_path, &bar.address, x, y)
}

/// Set a window rule mapping the HUD settings panel next to the bar before it is shown.
pub fn preset_hud_panel_placement(
    socket_path: &Path,
    pid: u32,
    bar_title: &str,
    panel_title: &str,
    panel_size: Size,
    bar_size: Size,
    gap: i32,
) -> bool {
    let Some(clients) = request_json::<Vec<HyprlandClient>>(socket_path, "clients") else {
        return false;
    };
    let Some(monitors) = request_json::<Vec<HyprlandMonitor>>(socket_path, "monitors") else {
        return false;
    };
    let Some(bar) = find_bar(&clients, pid, bar_title, panel_title, bar_size) else {
        return false;
    };
    let Some(monitor) = monitors.iter().find(|m| m.id == bar.monitor) else {
        return false;
    };
    let bar_rect = Rect {
        x: bar.at[0],
        y: bar.at[1],
        width: bar.size[0],
        height: bar.size[1],
    };
    let (x, y) = panel_position_near_bar(bar_rect, panel_size, monitor_work_area(monitor), gap);
    let Some(rule) =
        window_placement_rule(PANEL_RULE, panel_title, panel_size, x - monitor.x, y - monitor.y)
    else {
        return false;
    };
    request(socket_path, &format!("eval {rule}")).is_some_and(|r| r.trim() == "ok")
}

/// Move and pin the mapped HUD settings panel next to the bar (serialized with bar placements).
pub fn place_hud_panel_near_bar(
    socket_path: &Path,
    pid: u32,
    bar_title: &str,
    panel_title: &str,
    bar_size: Size,
    gap: i32,
) -> bool {
    let _guard = placement_lock().lock().unwrap_or_else(|e| e.into_inner());
    let Some(clients) = request_json::<Vec<HyprlandClient>>(socket_path, "clients") else {
        return false;
    };
    let Some(monitors) = request_json::<Vec<HyprlandMonitor>>(socket_path, "monitors") else {
        return false;
    };
    let Some(panel) = clients
        .iter()
        .find(|c| c.pid == pid && c.title == panel_title)
    else {
        return false;
    };
    let Some(bar) = find_bar(&clients, pid, bar_title, panel_title, bar_size) else {
        return false;
    };
    let Some(monitor) = monitors.iter().find(|m| m.id == bar.monitor) else {
        return false;
    };
    let bar_rect = Rect {
        x: bar.at[0],
        y: bar.at[1],
        width: bar.size[0],
        height: bar.size[1],
    };
    let panel_size = Size {
        width: panel.size[0],
        height: panel.size[1],
    };
    let (x, y) = panel_position_near_bar(bar_rect, panel_size, monitor_work_area(monitor), gap);
    pin_client(socket_path, panel);
    if x == panel.at[0] && y == panel.at[1] {
        return true;
    }
    move_client(socket_path, &panel.address, x, y)
}

/// Convenience env-gated wrappers (immediate no-ops outside Hyprland).
pub fn preset_undecorated_window_env(rule_name: &str, title: &str) -> bool {
    let Some(socket) = hyprland_socket_path() else {
        return false;
    };
    preset_undecorated_window(&socket, rule_name, title)
}

pub fn preset_hud_bar_env(bar_size: Size) -> bool {
    let Some(socket) = hyprland_socket_path() else {
        return false;
    };
    preset_hud_bar_placement(
        &socket,
        std::process::id(),
        HUD_BAR_TITLE,
        HUD_PANEL_TITLE,
        bar_size,
        HUD_BOTTOM_MARGIN,
    )
}

pub fn place_hud_bar_env(bar_size: Size) -> bool {
    let Some(socket) = hyprland_socket_path() else {
        return false;
    };
    place_hud_bar_at_bottom(
        &socket,
        std::process::id(),
        HUD_BAR_TITLE,
        HUD_PANEL_TITLE,
        bar_size,
        HUD_BOTTOM_MARGIN,
    )
}

pub fn preset_hud_panel_env(panel_size: Size, bar_size: Size) -> bool {
    let Some(socket) = hyprland_socket_path() else {
        return false;
    };
    preset_hud_panel_placement(
        &socket,
        std::process::id(),
        HUD_BAR_TITLE,
        HUD_PANEL_TITLE,
        panel_size,
        bar_size,
        HUD_PANEL_GAP,
    )
}

pub fn place_hud_panel_env(bar_size: Size) -> bool {
    let Some(socket) = hyprland_socket_path() else {
        return false;
    };
    place_hud_panel_near_bar(
        &socket,
        std::process::id(),
        HUD_BAR_TITLE,
        HUD_PANEL_TITLE,
        bar_size,
        HUD_PANEL_GAP,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::thread;

    const WORK_AREA: Rect = Rect {
        x: 0,
        y: 22,
        width: 1920,
        height: 1058,
    };

    #[test]
    fn gating_requires_linux_and_non_empty_hyprland_signature() {
        assert!(runs_under_hyprland_in_env(Some("abc123"), true));
        assert!(!runs_under_hyprland_in_env(None, true));
        assert!(!runs_under_hyprland_in_env(Some(""), true));
        assert!(!runs_under_hyprland_in_env(Some("   "), true));
        assert!(!runs_under_hyprland_in_env(Some("abc123"), false));

        assert_eq!(
            hyprland_socket_path_from(Some("/run/user/1000"), None),
            None
        );
        assert_eq!(
            hyprland_socket_path_from(Some("/run/user/1000"), Some("sig")),
            Some(PathBuf::from("/run/user/1000/hypr/sig/.socket.sock"))
        );
    }

    #[test]
    fn monitor_work_area_applies_scale_rotation_and_reserved_bars() {
        let mon = HyprlandMonitor {
            id: 0,
            x: 1920,
            y: 0,
            width: 3072,
            height: 1920,
            scale: 2.0,
            transform: 0,
            reserved: [0, 22, 0, 0],
            focused: true,
        };
        assert_eq!(
            monitor_work_area(&mon),
            Rect {
                x: 1920,
                y: 22,
                width: 1536,
                height: 938,
            }
        );

        let rotated = HyprlandMonitor {
            id: 1,
            x: 0,
            y: 0,
            width: 2560,
            height: 1440,
            scale: 1.0,
            transform: 1,
            reserved: [0, 24, 0, 0],
            focused: false,
        };
        assert_eq!(
            monitor_work_area(&rotated),
            Rect {
                x: 0,
                y: 24,
                width: 1440,
                height: 2536,
            }
        );
    }

    #[test]
    fn bar_and_panel_geometry_matches_hyprland_work_area_rules() {
        assert_eq!(
            bar_position_at_bottom(
                Size {
                    width: 576,
                    height: 150
                },
                WORK_AREA,
                5
            ),
            (672, 22 + 1058 - 150 - 5)
        );

        // Above the bar when room exists
        let bar = Rect {
            x: 672,
            y: 476,
            width: 576,
            height: 150,
        };
        assert_eq!(
            panel_position_near_bar(
                bar,
                Size {
                    width: 382,
                    height: 300
                },
                WORK_AREA,
                8
            ),
            (769, 168)
        );

        // Flips below the bar when tight above
        let bar_top = Rect {
            x: 672,
            y: 40,
            width: 576,
            height: 150,
        };
        assert_eq!(
            panel_position_near_bar(
                bar_top,
                Size {
                    width: 382,
                    height: 300
                },
                WORK_AREA,
                8
            ),
            (769, 198)
        );

        // Clamps horizontally inside the work area near right edge
        let bar_edge = Rect {
            x: 1700,
            y: 900,
            width: 200,
            height: 150,
        };
        assert_eq!(
            panel_position_near_bar(
                bar_edge,
                Size {
                    width: 382,
                    height: 300
                },
                WORK_AREA,
                8
            ),
            (1920 - 382, 592)
        );
    }

    #[test]
    fn lua_window_rules_format_cleanly_and_refuse_unescaped_titles() {
        assert_eq!(
            window_placement_rule(
                PANEL_RULE,
                HUD_PANEL_TITLE,
                Size {
                    width: 382,
                    height: 300
                },
                769,
                168,
            )
            .as_deref(),
            Some(
                "hl.window_rule({ name = \"openscreen-hud-panel\", \
                 match = { title = \"^(OpenScreen panel)$\" }, \
                 float = true, size = \"382 300\", move = \"769 168\" })"
            )
        );
        assert_eq!(
            window_placement_rule(
                PANEL_RULE,
                "a \"quoted\" (title)",
                Size {
                    width: 10,
                    height: 10
                },
                0,
                0
            ),
            None
        );

        assert_eq!(
            undecorated_window_rule(COUNTDOWN_RULE, COUNTDOWN_TITLE).as_deref(),
            Some(
                "hl.window_rule({ name = \"openscreen-countdown\", \
                 match = { title = \"^(OpenScreen countdown)$\" }, \
                 decorate = false, no_blur = true, no_shadow = true })"
            )
        );
        assert_eq!(undecorated_window_rule(COUNTDOWN_RULE, "a (title)"), None);
    }

    struct FakeHyprland {
        socket_path: PathBuf,
        dir: PathBuf,
        stop: Arc<AtomicBool>,
        received: Arc<Mutex<Vec<String>>>,
        handle: Option<thread::JoinHandle<()>>,
    }

    impl FakeHyprland {
        fn start<F>(name: &str, handler: F) -> Self
        where
            F: Fn(&str) -> String + Send + 'static,
        {
            let dir = std::env::temp_dir().join(format!(
                "os-hypr-test-{name}-{}-{:?}",
                std::process::id(),
                thread::current().id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("temp dir");
            let socket_path = dir.join(".socket.sock");
            let listener = UnixListener::bind(&socket_path).expect("bind unix socket");
            listener.set_nonblocking(true).expect("nonblocking");
            let stop = Arc::new(AtomicBool::new(false));
            let received = Arc::new(Mutex::new(Vec::new()));
            let stop_c = Arc::clone(&stop);
            let rec_c = Arc::clone(&received);
            let handle = thread::spawn(move || {
                while !stop_c.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
                            let mut buf = [0u8; 4096];
                            if let Ok(n) = stream.read(&mut buf) {
                                let cmd = String::from_utf8_lossy(&buf[..n]).into_owned();
                                rec_c.lock().unwrap().push(cmd.clone());
                                let reply = handler(&cmd);
                                let _ = stream.write_all(reply.as_bytes());
                            }
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => break,
                    }
                }
            });
            Self {
                socket_path,
                dir,
                stop,
                received,
                handle: Some(handle),
            }
        }

        fn commands(&self) -> Vec<String> {
            self.received.lock().unwrap().clone()
        }
    }

    impl Drop for FakeHyprland {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(h) = self.handle.take() {
                let _ = h.join();
            }
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn fake_socket_places_pins_once_falls_back_to_classic_and_sets_rules() {
        let pinned = Arc::new(AtomicBool::new(false));
        let pinned_c = Arc::clone(&pinned);
        let monitors_json = r#"[{"id":2,"x":0,"y":0,"width":3840,"height":2160,"scale":2,"reserved":[0,22,0,0],"focused":true}]"#;
        let fake = FakeHyprland::start("full", move |cmd| {
            if cmd == "j/clients" {
                let is_pinned = pinned_c.load(Ordering::SeqCst);
                format!(
                    r#"[
                        {{"address":"0xbar","pid":42,"title":"OpenScreen recording bar","at":[672,476],"size":[576,56],"monitor":2,"pinned":{is_pinned}}},
                        {{"address":"0xpanel","pid":42,"title":"OpenScreen panel","at":[769,306],"size":[382,300],"monitor":2,"pinned":false}}
                    ]"#
                )
            } else if cmd == "j/monitors" {
                monitors_json.to_string()
            } else if cmd.contains("hl.dsp.window.pin") {
                thread::sleep(Duration::from_millis(25));
                pinned_c.fetch_xor(true, Ordering::SeqCst);
                "ok".to_string()
            } else if cmd.starts_with("dispatch hl.dsp.window.move") {
                // Force fallback to classic dispatcher
                "error: lua".to_string()
            } else if cmd.starts_with("dispatch movewindowpixel") || cmd.starts_with("eval ") {
                "ok".to_string()
            } else {
                "unknown".to_string()
            }
        });

        // Concurrent bar placements serialize so pin toggles ONCE and stays true!
        let sock1 = fake.socket_path.clone();
        let sock2 = fake.socket_path.clone();
        let bar_size = Size {
            width: 576,
            height: 56,
        };
        let t1 = thread::spawn(move || {
            place_hud_bar_at_bottom(&sock1, 42, HUD_BAR_TITLE, HUD_PANEL_TITLE, bar_size, 5)
        });
        let t2 = thread::spawn(move || {
            place_hud_bar_at_bottom(&sock2, 42, HUD_BAR_TITLE, HUD_PANEL_TITLE, bar_size, 5)
        });
        assert!(t1.join().unwrap());
        assert!(t2.join().unwrap());
        assert!(pinned.load(Ordering::SeqCst));

        // Panel rule + undecorated countdown rule succeed
        assert!(preset_hud_bar_placement(
            &fake.socket_path,
            42,
            HUD_BAR_TITLE,
            HUD_PANEL_TITLE,
            bar_size,
            5,
        ));
        assert!(preset_hud_panel_placement(
            &fake.socket_path,
            42,
            HUD_BAR_TITLE,
            HUD_PANEL_TITLE,
            Size {
                width: 382,
                height: 300
            },
            bar_size,
            8,
        ));
        assert!(place_hud_panel_near_bar(
            &fake.socket_path,
            42,
            HUD_BAR_TITLE,
            HUD_PANEL_TITLE,
            bar_size,
            8,
        ));
        assert!(preset_undecorated_window(
            &fake.socket_path,
            COUNTDOWN_RULE,
            COUNTDOWN_TITLE,
        ));

        let cmds = fake.commands();
        assert_eq!(
            cmds.iter().filter(|c| c.contains("0xbar") && c.contains("pin")).count(),
            1,
            "bar must only be pinned once across concurrent placements"
        );
        assert!(
            cmds.iter()
                .any(|c| c == "dispatch movewindowpixel exact 672 1019,address:0xbar"),
            "classic movewindowpixel fallback must run when Lua dispatcher fails: {cmds:?}"
        );
        assert!(
            cmds.iter()
                .any(|c| c.contains("openscreen-countdown") && c.contains("decorate = false")),
            "countdown undecorated rule must be installed"
        );
    }
}
