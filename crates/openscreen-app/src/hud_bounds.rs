//! Shared cross-platform HUD placement, target-display countdown + marquee ring,
//! live recording marker session, live keystroke session, and global hotkey notice SSOT.
//!
//! Covers PRs `#1820`, `#1632`, `#1575`, `#1809`, and `#1633` so Windows (`openscreen-win`),
//! macOS (`OpenScreenAppKit` via `openscreen_app` FFI), and Linux (`openscreen-linux`)
//! share identical coordinates, timing, sanitization, and state-machine invariants.

use std::path::Path;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use openscreen_core::keystrokes::{
    sanitize_keystroke_event, write_keystrokes_sidecar, KeystrokeEvent, KeystrokeRepeatFilter,
    KeystrokeTrack, KEYSTROKES_SIDECAR_VERSION,
};
use openscreen_core::markers::{
    normalize_marker_ms, write_markers_sidecar, SidecarMarkerEntry,
};

// ---------------------------------------------------------------------------
// #1820 — HUD placement on active cursor display
// ---------------------------------------------------------------------------

/// Default bottom margin between the HUD bar and the work area's bottom edge (PR #1820).
pub const HUD_DEFAULT_BOTTOM_MARGIN: f32 = 5.0;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DisplayWorkArea {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HudWindowRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Compute bottom-centered HUD bounds inside `work_area`, clamped to `work_area` so negative
/// multi-monitor coordinates and short displays never clip the bar (PR #1820).
///
/// Uses top-down desktop coordinates (`x` right, `y` down — Win32 / X11 / logical DIP).
/// Pass `bottom_margin = None` for the canonical `HUD_DEFAULT_BOTTOM_MARGIN` (`5.0`).
pub fn hud_default_bounds_for_work_area(
    window_width: f32,
    window_height: f32,
    work_area: DisplayWorkArea,
    bottom_margin: Option<f32>,
) -> HudWindowRect {
    let margin = bottom_margin.unwrap_or(HUD_DEFAULT_BOTTOM_MARGIN).max(0.0);
    let clamped_w = window_width.max(1.0).min(work_area.width.max(1.0));
    let clamped_h = window_height.max(1.0).min(work_area.height.max(1.0));

    let raw_x = work_area.x + (work_area.width - clamped_w) * 0.5;
    let raw_y = work_area.y + work_area.height - clamped_h - margin;

    let max_x = work_area.x + (work_area.width - clamped_w).max(0.0);
    let max_y = work_area.y + (work_area.height - clamped_h).max(0.0);

    HudWindowRect {
        x: raw_x.clamp(work_area.x, max_x).floor(),
        y: raw_y.clamp(work_area.y, max_y).floor(),
        width: clamped_w,
        height: clamped_h,
    }
}

/// Compute bottom-centered HUD bounds in bottom-up macOS AppKit `NSScreen.visibleFrame` coordinates.
pub fn hud_default_bounds_for_macos_visible_frame(
    window_width: f32,
    window_height: f32,
    visible_frame: DisplayWorkArea,
    bottom_margin: Option<f32>,
) -> HudWindowRect {
    let margin = bottom_margin.unwrap_or(16.0).max(0.0);
    let clamped_w = window_width.max(1.0).min(visible_frame.width.max(1.0));
    let clamped_h = window_height.max(1.0).min(visible_frame.height.max(1.0));

    let raw_x = visible_frame.x + (visible_frame.width - clamped_w) * 0.5;
    let raw_y = visible_frame.y + margin;

    let max_x = visible_frame.x + (visible_frame.width - clamped_w).max(0.0);
    let max_y = visible_frame.y + (visible_frame.height - clamped_h).max(0.0);

    HudWindowRect {
        x: raw_x.clamp(visible_frame.x, max_x).round(),
        y: raw_y.clamp(visible_frame.y, max_y).round(),
        width: clamped_w,
        height: clamped_h,
    }
}

/// Decision guard matching PR #1820 `moveHudToCursorDisplay()`:
/// returns `true` ONLY when the HUD sits on a different display from the cursor,
/// is not minimized, is not mid-drag, and the session supports global cursor placement
/// (returns `false` on Wayland where global cursor coordinates are unavailable).
pub const fn should_move_hud_to_cursor_display(
    current_display_id: i64,
    cursor_display_id: i64,
    is_dragging: bool,
    is_minimized: bool,
    is_wayland: bool,
) -> bool {
    !is_wayland && !is_dragging && !is_minimized && current_display_id != cursor_display_id
}

// ---------------------------------------------------------------------------
// #1632 — Target-display countdown + ~1.3s animated marquee ring
// ---------------------------------------------------------------------------

/// Marquee ring animation duration in ms (PR #1632: ~1.3s visual animation).
pub const RECORDING_MARQUEE_DURATION_MS: u64 = 1_300;
/// Total marquee wait gate including fade-out settle margin before capture arms (PR #1632).
pub const RECORDING_MARQUEE_TOTAL_MS: u64 = 1_400;
/// Sweep rotation duration in ms (PR #1632: `1.2s` for `1.5` turns).
pub const RECORDING_MARQUEE_SWEEP_MS: u64 = 1_200;
/// Ring stroke thickness in DIP (PR #1632: `padding: 6px`).
pub const RECORDING_MARQUEE_BORDER_PX: f32 = 6.0;
/// Outer corner radius in DIP (PR #1632: `border-radius: 24px`).
pub const RECORDING_MARQUEE_CORNER_RADIUS_PX: f32 = 24.0;
/// Primary sky-cyan marquee accent color (`#38bdf8`).
pub const RECORDING_MARQUEE_COLOR_PRIMARY: u32 = 0x38bdf8;
/// Highlight cyan marquee peak color (`#a5f3fc`).
pub const RECORDING_MARQUEE_COLOR_HIGHLIGHT: u32 = 0xa5f3fc;

/// Exact phase of the pre-capture countdown + marquee overlay (PR #1632).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "phase", rename_all = "camelCase")]
pub enum CountdownOverlayPhase {
    Hidden,
    Counting { run_id: u64, value: u8 },
    Marquee { run_id: u64, elapsed_ms: u64 },
}

/// Deterministic per-frame sample of the post-countdown marquee border sweep.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarqueeRingSample {
    /// Rotation angle in turns (`0.0..=1.5`, cubic-bezier eased).
    pub sweep_turns: f32,
    /// Rotation angle in radians (`0.0..=3*PI`).
    pub sweep_radians: f32,
    /// Opacity (`1.0` for `0..75%` of `1300ms`, easing smoothly to `0.0` at `100%`).
    pub opacity: f32,
    /// Stroke thickness in logical px (`6.0`).
    pub border_px: f32,
    /// Corner radius in logical px (`24.0`).
    pub corner_radius_px: f32,
    /// True once `elapsed_ms >= RECORDING_MARQUEE_TOTAL_MS` and capture may clear & arm.
    pub finished: bool,
}

/// Evaluate cubic-bezier(0.4, 0.0, 0.2, 1.0) (Material/CSS standard easing) for `t` in `0..=1`.
fn cubic_bezier_standard(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    // Approximate inverse x(u) = t with 6 Newton-Raphson iterations for P1=(0.4,0), P2=(0.2,1).
    let mut u = t;
    for _ in 0..6 {
        let inv = 1.0 - u;
        let x = 3.0 * inv * inv * u * 0.4 + 3.0 * inv * u * u * 0.2 + u * u * u;
        let dx = 3.0 * inv * inv * 0.4 + 6.0 * inv * u * (0.2 - 0.4) + 3.0 * u * u * (1.0 - 0.2);
        if dx.abs() < 1e-6 {
            break;
        }
        u = (u - (x - t) / dx).clamp(0.0, 1.0);
    }
    let inv = 1.0 - u;
    // y(u) for P1.y = 0.0, P2.y = 1.0:
    3.0 * inv * u * u + u * u * u
}

/// Pure SSOT animation evaluator for the ~1.3s recording marquee ring (PR #1632).
pub fn marquee_ring_sweep_state(elapsed_ms: u64) -> MarqueeRingSample {
    let sweep_t = (elapsed_ms as f32 / RECORDING_MARQUEE_SWEEP_MS as f32).clamp(0.0, 1.0);
    let eased = cubic_bezier_standard(sweep_t);
    let sweep_turns = 1.5 * eased;
    let sweep_radians = sweep_turns * std::f32::consts::TAU;

    let fade_t = (elapsed_ms as f32 / RECORDING_MARQUEE_DURATION_MS as f32).clamp(0.0, 1.0);
    let opacity = if fade_t <= 0.75 {
        1.0
    } else {
        let tail = ((fade_t - 0.75) / 0.25).clamp(0.0, 1.0);
        // ease-out fade to 0.0
        let eased_tail = 1.0 - (1.0 - tail) * (1.0 - tail);
        (1.0 - eased_tail).clamp(0.0, 1.0)
    };

    MarqueeRingSample {
        sweep_turns,
        sweep_radians,
        opacity,
        border_px: RECORDING_MARQUEE_BORDER_PX,
        corner_radius_px: RECORDING_MARQUEE_CORNER_RADIUS_PX,
        finished: elapsed_ms >= RECORDING_MARQUEE_TOTAL_MS,
    }
}

/// Deterministic controller state for pre-capture countdown -> marquee -> atomic clear before frame 1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CountdownOverlayStateMachine {
    pub phase: CountdownOverlayPhase,
    pub next_run_id: u64,
    pub cleared_before_capture: bool,
}

impl Default for CountdownOverlayStateMachine {
    fn default() -> Self {
        Self {
            phase: CountdownOverlayPhase::Hidden,
            next_run_id: 1,
            cleared_before_capture: true,
        }
    }
}

impl CountdownOverlayStateMachine {
    /// Start a new countdown (`seconds > 0`) or jump straight to marquee (`seconds == 0`).
    /// Returns the new monotonic `run_id`.
    pub fn begin(&mut self, seconds: u8) -> u64 {
        let run_id = self.next_run_id;
        self.next_run_id = self.next_run_id.saturating_add(1);
        self.cleared_before_capture = false;
        self.phase = if seconds > 0 {
            CountdownOverlayPhase::Counting {
                run_id,
                value: seconds,
            }
        } else {
            CountdownOverlayPhase::Marquee {
                run_id,
                elapsed_ms: 0,
            }
        };
        run_id
    }

    /// Advance 1 countdown second; transitions from `1` into `Marquee { elapsed_ms: 0 }`.
    pub fn tick_countdown_second(&mut self, run_id: u64) -> CountdownOverlayPhase {
        if let CountdownOverlayPhase::Counting {
            run_id: cur,
            value,
        } = self.phase
        {
            if cur == run_id {
                self.phase = if value > 1 {
                    CountdownOverlayPhase::Counting {
                        run_id,
                        value: value - 1,
                    }
                } else {
                    CountdownOverlayPhase::Marquee {
                        run_id,
                        elapsed_ms: 0,
                    }
                };
            }
        }
        self.phase
    }

    /// Update marquee elapsed time. When `elapsed_ms >= RECORDING_MARQUEE_TOTAL_MS`, returns `true`
    /// signaling that the shell MUST clear & hide the overlay before arming capture.
    pub fn tick_marquee(&mut self, run_id: u64, elapsed_ms: u64) -> bool {
        if let CountdownOverlayPhase::Marquee { run_id: cur, .. } = self.phase {
            if cur == run_id {
                if elapsed_ms >= RECORDING_MARQUEE_TOTAL_MS {
                    self.clear_for_capture(run_id);
                    return true;
                }
                self.phase = CountdownOverlayPhase::Marquee { run_id, elapsed_ms };
            }
        }
        false
    }

    /// Atomically clear both digit and marquee ring in one commit before frame 1 arms (PR #1632).
    pub fn clear_for_capture(&mut self, run_id: u64) -> bool {
        let active_id = match self.phase {
            CountdownOverlayPhase::Counting { run_id: id, .. }
            | CountdownOverlayPhase::Marquee { run_id: id, .. } => Some(id),
            CountdownOverlayPhase::Hidden => None,
        };
        if active_id == Some(run_id) || active_id.is_none() {
            self.phase = CountdownOverlayPhase::Hidden;
            self.cleared_before_capture = true;
            return true;
        }
        false
    }

    /// Cancel any active countdown or marquee immediately (e.g. `Esc` pressed).
    pub fn cancel(&mut self) {
        self.next_run_id = self.next_run_id.saturating_add(1);
        self.phase = CountdownOverlayPhase::Hidden;
        self.cleared_before_capture = true;
    }

    pub fn is_active(&self) -> bool {
        !matches!(self.phase, CountdownOverlayPhase::Hidden)
    }

    pub fn active_run_id(&self) -> Option<u64> {
        match self.phase {
            CountdownOverlayPhase::Counting { run_id, .. }
            | CountdownOverlayPhase::Marquee { run_id, .. } => Some(run_id),
            CountdownOverlayPhase::Hidden => None,
        }
    }
}

// ---------------------------------------------------------------------------
// #1575 — Live mid-recording marker session tracker
// ---------------------------------------------------------------------------

/// Tracks mid-take recording markers (pause-excluded recording clock) and flushes `<video>.markers.json`.
#[derive(Debug, Default, Clone)]
pub struct RecordingMarkerSession {
    take_generation: u64,
    pending: Vec<SidecarMarkerEntry>,
}

impl RecordingMarkerSession {
    pub fn new() -> Self {
        Self::default()
    }

    /// Reset pending markers at the start of a new take (or after cancellation).
    pub fn reset_for_new_take(&mut self) -> u64 {
        self.take_generation = self.take_generation.saturating_add(1);
        self.pending.clear();
        self.take_generation
    }

    /// Stamp a marker at `recording_elapsed_ms` (pause-excluded clock).
    ///
    /// Rejects stamps when not actively recording, paused, saving, or a pause toggle is in flight
    /// (PR #1575 review guards). Returns the new marker count when accepted.
    pub fn stamp(
        &mut self,
        recording_elapsed_ms: f64,
        recording: bool,
        paused: bool,
        saving: bool,
        pause_in_flight: bool,
        label: Option<String>,
    ) -> Option<usize> {
        if !recording || paused || saving || pause_in_flight {
            return None;
        }
        let t_ms = normalize_marker_ms(recording_elapsed_ms)?;
        self.pending.push(SidecarMarkerEntry {
            id: None,
            t_ms,
            label: label
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            color: None,
        });
        Some(self.pending.len())
    }

    pub fn count(&self) -> usize {
        self.pending.len()
    }

    pub fn take_generation(&self) -> u64 {
        self.take_generation
    }

    pub fn entries(&self) -> &[SidecarMarkerEntry] {
        &self.pending
    }

    /// Format compact HUD badge text (`""`, `"1"`, ..., `"99"`, `"99+"`).
    pub fn badge_text(&self) -> Option<String> {
        let n = self.pending.len();
        if n == 0 {
            None
        } else if n > 99 {
            Some("99+".to_owned())
        } else {
            Some(n.to_string())
        }
    }

    /// Flush all pending markers to `<video_path>.markers.json` and drain the list.
    pub fn flush_to_sidecar(&mut self, video_path: &Path) -> Result<usize> {
        let count = self.pending.len();
        if count > 0 {
            write_markers_sidecar(video_path, &self.pending)?;
        }
        self.pending.clear();
        Ok(count)
    }
}

// ---------------------------------------------------------------------------
// #1633 — Live mid-recording sanitized keystroke session tracker
// ---------------------------------------------------------------------------

/// Tracks sanitized modifier+shortcut keystrokes during a take and writes `<video>.keys.json`.
#[derive(Debug, Default, Clone)]
pub struct RecordingKeystrokeSession {
    take_generation: u64,
    repeat_filter: KeystrokeRepeatFilter,
    events: Vec<KeystrokeEvent>,
    resumed_at_mono_ms: u64,
}

impl RecordingKeystrokeSession {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset_for_new_take(&mut self) -> u64 {
        self.take_generation = self.take_generation.saturating_add(1);
        self.repeat_filter.clear();
        self.events.clear();
        self.resumed_at_mono_ms = 0;
        self.take_generation
    }

    pub fn on_paused(&mut self) {
        self.repeat_filter.clear();
    }

    pub fn on_resumed(&mut self, mono_ms: u64) {
        self.repeat_filter.clear();
        self.resumed_at_mono_ms = mono_ms;
    }

    pub fn on_key_up(&mut self, physical_vk: u16, extended: bool) {
        self.repeat_filter.on_key_up(physical_vk, extended);
    }

    /// Record a keydown event if it passes auto-repeat, monotonic pause-boundary, secure-input,
    /// and shortcut-sanitization checks. Returns the accepted `KeystrokeEvent` for optional live
    /// non-focusable pill display while recording.
    #[allow(clippy::too_many_arguments)]
    pub fn on_key_down(
        &mut self,
        recording_elapsed_ms: u64,
        pressed_at_mono_ms: Option<u64>,
        raw_vk: u16,
        modifiers: u8,
        extended: bool,
        is_secure_input: bool,
        is_paused: bool,
        is_macos: bool,
    ) -> Option<KeystrokeEvent> {
        // Never log or mutate repeat state while paused or in OS secure-input / password fields.
        if is_secure_input || is_paused {
            return None;
        }
        // Reject events queued at or before the last Resume boundary (PR #1633 `cd0936d5`).
        if let Some(mono) = pressed_at_mono_ms {
            if self.resumed_at_mono_ms > 0 && mono <= self.resumed_at_mono_ms {
                return None;
            }
        }
        if !self.repeat_filter.on_key_down(raw_vk, extended) {
            return None;
        }
        let ev = sanitize_keystroke_event(
            recording_elapsed_ms,
            raw_vk,
            modifiers,
            is_secure_input,
            is_paused,
            is_macos,
        )?;
        self.events.push(ev.clone());
        Some(ev)
    }

    pub fn events(&self) -> &[KeystrokeEvent] {
        &self.events
    }

    pub fn take_generation(&self) -> u64 {
        self.take_generation
    }

    /// Flush recorded sanitized keystrokes to `<video_path>.keys.json` and drain the buffer.
    pub fn flush_to_sidecar(&mut self, video_path: &Path, platform: &str) -> Result<usize> {
        let count = self.events.len();
        if count > 0 {
            let track = KeystrokeTrack {
                version: KEYSTROKES_SIDECAR_VERSION,
                platform: platform.to_owned(),
                events: std::mem::take(&mut self.events),
            };
            write_keystrokes_sidecar(video_path, &track)?;
        }
        self.repeat_filter.clear();
        Ok(count)
    }
}

// ---------------------------------------------------------------------------
// #1809 — Global hotkey non-focusable status toast payload
// ---------------------------------------------------------------------------

/// Duration of the brief non-focusable hotkey status toast pill (PR #1809: `1800ms`).
pub const HOTKEY_TOAST_DURATION_MS: u64 = 1_800;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum HotkeyNoticeKind {
    Started,
    Paused,
    Resumed,
    Stopped,
    MarkerAdded { count: usize },
    SelectSource,
    ToggleHud,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HotkeyNoticePayload {
    pub kind: HotkeyNoticeKind,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shortcut_label: Option<String>,
    pub duration_ms: u64,
    /// Accent token hint: `"mint"` | `"amber"` | `"red"` | `"neutral"`.
    pub accent: String,
}

/// Build the localized non-focusable status toast payload triggered by a global hotkey (PR #1809).
pub fn build_hotkey_notice(
    kind: HotkeyNoticeKind,
    shortcut_label: Option<&str>,
    locale: &str,
) -> HotkeyNoticePayload {
    let fr = locale.to_ascii_lowercase().starts_with("fr");
    let (message, accent) = match kind {
        HotkeyNoticeKind::Started => (
            if fr {
                "Enregistrement démarré".to_owned()
            } else {
                "Recording started".to_owned()
            },
            "red",
        ),
        HotkeyNoticeKind::Paused => (
            if fr {
                "Enregistrement en pause".to_owned()
            } else {
                "Recording paused".to_owned()
            },
            "amber",
        ),
        HotkeyNoticeKind::Resumed => (
            if fr {
                "Enregistrement repris".to_owned()
            } else {
                "Recording resumed".to_owned()
            },
            "mint",
        ),
        HotkeyNoticeKind::Stopped => (
            if fr {
                "Enregistrement arrêté".to_owned()
            } else {
                "Recording stopped".to_owned()
            },
            "neutral",
        ),
        HotkeyNoticeKind::MarkerAdded { count } => (
            if fr {
                format!("Repère ajouté (#{count})")
            } else {
                format!("Marker added (#{count})")
            },
            "mint",
        ),
        HotkeyNoticeKind::SelectSource => (
            if fr {
                "Sélectionnez un écran ou une fenêtre".to_owned()
            } else {
                "Choose a screen or window to record".to_owned()
            },
            "amber",
        ),
        HotkeyNoticeKind::ToggleHud => (
            if fr {
                "Barre d'enregistrement affichée".to_owned()
            } else {
                "OpenScreen HUD ready".to_owned()
            },
            "mint",
        ),
    };
    HotkeyNoticePayload {
        kind,
        message,
        shortcut_label: shortcut_label
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        duration_ms: HOTKEY_TOAST_DURATION_MS,
        accent: accent.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openscreen_core::keystrokes::{read_keystrokes_sidecar, KEY_MOD_CTRL};
    use openscreen_core::markers::read_markers_sidecar;
    use openscreen_core::store::next_unique_id;

    #[test]
    fn hud_bounds_centers_on_secondary_negative_display_and_clamps_short_work_area() {
        let left_monitor = DisplayWorkArea {
            x: -1512.0,
            y: 25.0,
            width: 1512.0,
            height: 957.0,
        };
        let b = hud_default_bounds_for_work_area(668.0, 54.0, left_monitor, None);
        assert!((b.x + b.width * 0.5 - (-1512.0 + 756.0)).abs() <= 1.0);
        assert!((b.y + b.height - (25.0 + 957.0 - HUD_DEFAULT_BOTTOM_MARGIN)).abs() <= 1.0);

        let short = DisplayWorkArea {
            x: 0.0,
            y: 25.0,
            width: 1280.0,
            height: 120.0,
        };
        let clamped = hud_default_bounds_for_work_area(600.0, 190.0, short, None);
        assert_eq!(clamped.height, 120.0);
        assert_eq!(clamped.y, 25.0);

        assert!(should_move_hud_to_cursor_display(1, 2, false, false, false));
        assert!(!should_move_hud_to_cursor_display(2, 2, false, false, false));
        assert!(!should_move_hud_to_cursor_display(1, 2, true, false, false));
        assert!(!should_move_hud_to_cursor_display(1, 2, false, true, false));
        assert!(!should_move_hud_to_cursor_display(1, 2, false, false, true));
    }

    #[test]
    fn countdown_to_marquee_state_machine_clears_atomically_before_capture() {
        let mut sm = CountdownOverlayStateMachine::default();
        let run = sm.begin(3);
        assert_eq!(sm.phase, CountdownOverlayPhase::Counting { run_id: run, value: 3 });
        assert!(!sm.cleared_before_capture);

        assert_eq!(
            sm.tick_countdown_second(run),
            CountdownOverlayPhase::Counting { run_id: run, value: 2 }
        );
        assert_eq!(
            sm.tick_countdown_second(run),
            CountdownOverlayPhase::Counting { run_id: run, value: 1 }
        );
        assert_eq!(
            sm.tick_countdown_second(run),
            CountdownOverlayPhase::Marquee { run_id: run, elapsed_ms: 0 }
        );

        let mid = marquee_ring_sweep_state(600);
        assert!(mid.sweep_turns > 0.5 && mid.sweep_turns < 1.5);
        assert!((mid.opacity - 1.0).abs() < 1e-4);
        assert!(!mid.finished);

        let fade = marquee_ring_sweep_state(1_300);
        assert!((fade.opacity).abs() < 1e-4);

        assert!(!sm.tick_marquee(run, 900));
        assert!(sm.tick_marquee(run, RECORDING_MARQUEE_TOTAL_MS));
        assert_eq!(sm.phase, CountdownOverlayPhase::Hidden);
        assert!(sm.cleared_before_capture);
    }

    #[test]
    fn marker_and_keystroke_sessions_enforce_guards_and_flush_sidecars() {
        let dir = std::env::temp_dir().join(format!("os_sess_test_{}", next_unique_id("s")));
        std::fs::create_dir_all(&dir).unwrap();
        let video = dir.join("clip.mp4");
        std::fs::write(&video, b"mp4").unwrap();

        let mut ms = RecordingMarkerSession::new();
        ms.reset_for_new_take();
        // Ignored while paused, saving, or pause_in_flight
        assert_eq!(ms.stamp(1000.0, true, true, false, false, None), None);
        assert_eq!(ms.stamp(1000.0, true, false, true, false, None), None);
        assert_eq!(ms.stamp(1000.0, true, false, false, true, None), None);
        assert_eq!(ms.stamp(1500.0, true, false, false, false, Some("Flag 1".into())), Some(1));
        assert_eq!(ms.badge_text().as_deref(), Some("1"));
        assert_eq!(ms.flush_to_sidecar(&video).unwrap(), 1);
        assert_eq!(read_markers_sidecar(&video).len(), 1);

        let mut ks = RecordingKeystrokeSession::new();
        ks.reset_for_new_take();
        ks.on_resumed(100);
        // Dropped at/before resume boundary
        assert!(ks.on_key_down(500, Some(100), b'C' as u16, KEY_MOD_CTRL, false, false, false, false).is_none());
        // Dropped during secure input
        assert!(ks.on_key_down(600, Some(200), b'C' as u16, KEY_MOD_CTRL, false, true, false, false).is_none());
        // Accepted shortcut
        let ev = ks
            .on_key_down(700, Some(250), b'C' as u16, KEY_MOD_CTRL, false, false, false, false)
            .unwrap();
        assert_eq!(ev.label, "Ctrl + C");
        // Repeat suppressed
        assert!(ks.on_key_down(750, Some(300), b'C' as u16, KEY_MOD_CTRL, false, false, false, false).is_none());
        assert_eq!(ks.flush_to_sidecar(&video, "windows").unwrap(), 1);
        assert_eq!(read_keystrokes_sidecar(&video).unwrap().events.len(), 1);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
