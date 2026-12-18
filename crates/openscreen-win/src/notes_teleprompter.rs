//! Speaker Notes toolbar layout & teleprompter scroll state machine.
//!
//! Pure-Rust, cross-platform testable core behind the Win32 floating Speaker Notes
//! window (`win_shell.rs`), matching the v2.5 Electron `notesTeleprompter.ts` &
//! `NotesToolbar.tsx` contracts (speed 10..=100 px/s, font size 14..=48 px,
//! mirror mode, fractional sub-pixel scroll accumulation, and auto-stop at end).

pub const MIN_TELEPROMPTER_SPEED: f32 = 10.0;
pub const MAX_TELEPROMPTER_SPEED: f32 = 100.0;
pub const TELEPROMPTER_SPEED_STEP: f32 = 10.0;
pub const DEFAULT_TELEPROMPTER_SPEED: f32 = 40.0;

pub const MIN_NOTES_FONT_SIZE: i32 = 14;
pub const MAX_NOTES_FONT_SIZE: i32 = 48;
pub const NOTES_FONT_SIZE_STEP: i32 = 2;
pub const DEFAULT_NOTES_FONT_SIZE: i32 = 16;

pub const MAX_TELEPROMPTER_FRAME_MS: f64 = 100.0;
pub const TELEPROMPTER_SCROLL_TOLERANCE_PX: f64 = 1.0;

pub const NOTES_WINDOW_DEFAULT_W: i32 = 440;
pub const NOTES_WINDOW_DEFAULT_H: i32 = 360;
pub const NOTES_WINDOW_MIN_W: i32 = 360;
pub const NOTES_WINDOW_MIN_H: i32 = 240;

// Win32 child control identifiers shared by `compute_notes_toolbar_layout` and `win_shell.rs`.
pub const ID_BTN_BOLD: u16 = 1001;
pub const ID_BTN_ITALIC: u16 = 1002;
pub const ID_BTN_BULLET: u16 = 1003;
pub const ID_BTN_FONT_DEC: u16 = 1004;
pub const ID_LBL_FONT: u16 = 1005;
pub const ID_BTN_FONT_INC: u16 = 1006;
pub const ID_BTN_CLEAR: u16 = 1007;
pub const ID_BTN_PLAY_PAUSE: u16 = 1008;
pub const ID_BTN_SPEED_DEC: u16 = 1009;
pub const ID_LBL_SPEED: u16 = 1010;
pub const ID_BTN_SPEED_INC: u16 = 1011;
pub const ID_BTN_MIRROR: u16 = 1012;
pub const ID_BTN_RESET: u16 = 1013;
pub const ID_NOTES_EDIT: u16 = 1020;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotesRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl NotesRect {
    pub const fn right(self) -> i32 {
        self.x + self.width
    }

    pub const fn bottom(self) -> i32 {
        self.y + self.height
    }

    pub const fn is_positive(self) -> bool {
        self.width > 0 && self.height > 0
    }

    pub const fn overlaps(self, other: Self) -> bool {
        self.x < other.right()
            && other.x < self.right()
            && self.y < other.bottom()
            && other.y < self.bottom()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotesToolbarLayout {
    pub toolbar_rect: NotesRect,
    pub bold_btn: NotesRect,
    pub italic_btn: NotesRect,
    pub bullet_btn: NotesRect,
    pub font_dec_btn: NotesRect,
    pub font_label: NotesRect,
    pub font_inc_btn: NotesRect,
    pub clear_btn: NotesRect,
    pub play_pause_btn: NotesRect,
    pub speed_dec_btn: NotesRect,
    pub speed_label: NotesRect,
    pub speed_inc_btn: NotesRect,
    pub mirror_btn: NotesRect,
    pub reset_btn: NotesRect,
    pub edit_rect: NotesRect,
}

impl NotesToolbarLayout {
    /// Returns every interactive toolbar button and readout paired with its Win32 control ID.
    pub fn toolbar_controls(&self) -> [(u16, NotesRect); 13] {
        [
            (ID_BTN_BOLD, self.bold_btn),
            (ID_BTN_ITALIC, self.italic_btn),
            (ID_BTN_BULLET, self.bullet_btn),
            (ID_BTN_FONT_DEC, self.font_dec_btn),
            (ID_LBL_FONT, self.font_label),
            (ID_BTN_FONT_INC, self.font_inc_btn),
            (ID_BTN_CLEAR, self.clear_btn),
            (ID_BTN_PLAY_PAUSE, self.play_pause_btn),
            (ID_BTN_SPEED_DEC, self.speed_dec_btn),
            (ID_LBL_SPEED, self.speed_label),
            (ID_BTN_SPEED_INC, self.speed_inc_btn),
            (ID_BTN_MIRROR, self.mirror_btn),
            (ID_BTN_RESET, self.reset_btn),
        ]
    }
}

/// Computes deterministic two-row toolbar + viewport geometry for the Win32 Notes window.
pub fn compute_notes_toolbar_layout(client_w: i32, client_h: i32) -> NotesToolbarLayout {
    let w = client_w.max(NOTES_WINDOW_MIN_W - 16);
    let h = client_h.max(160);
    let pad = 8;
    let row_h = 28;
    let row1_y = 8;
    let row2_y = 42;

    // Row 1: Formatting + Font Size + Clear
    let mut x = pad;
    let bold_btn = NotesRect { x, y: row1_y, width: 30, height: row_h };
    x += 34;
    let italic_btn = NotesRect { x, y: row1_y, width: 30, height: row_h };
    x += 34;
    let bullet_btn = NotesRect { x, y: row1_y, width: 30, height: row_h };
    x += 42; // 12px visual divider gap
    let font_dec_btn = NotesRect { x, y: row1_y, width: 32, height: row_h };
    x += 34;
    let font_label = NotesRect { x, y: row1_y, width: 42, height: row_h };
    x += 44;
    let font_inc_btn = NotesRect { x, y: row1_y, width: 32, height: row_h };
    let clear_w = 54;
    let clear_x = (w - pad - clear_w).max(font_inc_btn.right() + 6);
    let clear_btn = NotesRect { x: clear_x, y: row1_y, width: clear_w, height: row_h };

    // Row 2: Teleprompter Play/Pause + Speed -/+ + Mirror + Top
    let mut x2 = pad;
    let play_pause_btn = NotesRect { x: x2, y: row2_y, width: 74, height: row_h };
    x2 += 80;
    let speed_dec_btn = NotesRect { x: x2, y: row2_y, width: 28, height: row_h };
    x2 += 30;
    let speed_label = NotesRect { x: x2, y: row2_y, width: 60, height: row_h };
    x2 += 62;
    let speed_inc_btn = NotesRect { x: x2, y: row2_y, width: 28, height: row_h };
    x2 += 36;
    let mirror_btn = NotesRect { x: x2, y: row2_y, width: 64, height: row_h };
    x2 += 70;
    let reset_btn = NotesRect { x: x2, y: row2_y, width: 46, height: row_h };

    let toolbar_rect = NotesRect {
        x: 0,
        y: 0,
        width: w,
        height: 76,
    };
    let edit_y = 78;
    let edit_rect = NotesRect {
        x: pad,
        y: edit_y,
        width: (w - pad * 2).max(1),
        height: (h - edit_y - pad).max(1),
    };

    NotesToolbarLayout {
        toolbar_rect,
        bold_btn,
        italic_btn,
        bullet_btn,
        font_dec_btn,
        font_label,
        font_inc_btn,
        clear_btn,
        play_pause_btn,
        speed_dec_btn,
        speed_label,
        speed_inc_btn,
        mirror_btn,
        reset_btn,
        edit_rect,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TogglePlayOutcome {
    Started,
    StartedFromTop,
    Paused,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TeleprompterTickOutcome {
    Idle,
    Scrolled { target_scroll_px: f64 },
    ReachedEnd { target_scroll_px: f64 },
}

#[derive(Debug, Clone, PartialEq)]
pub struct NotesTeleprompterState {
    pub playing: bool,
    pub speed_px_per_sec: f32,
    pub font_size_px: i32,
    pub mirrored: bool,
    pub scroll_pos_px: f64,
    pub bold_active: bool,
    pub italic_active: bool,
    pub bullet_active: bool,
}

impl Default for NotesTeleprompterState {
    fn default() -> Self {
        Self::new()
    }
}

pub fn clamp_teleprompter_speed(speed: f32) -> f32 {
    if !speed.is_finite() {
        return DEFAULT_TELEPROMPTER_SPEED;
    }
    speed.clamp(MIN_TELEPROMPTER_SPEED, MAX_TELEPROMPTER_SPEED)
}

pub fn clamp_notes_font_size(size_px: i32) -> i32 {
    size_px.clamp(MIN_NOTES_FONT_SIZE, MAX_NOTES_FONT_SIZE)
}

pub fn is_at_teleprompter_end(scroll_px: f64, max_scroll_px: f64) -> bool {
    if !max_scroll_px.is_finite() || max_scroll_px <= 0.0 {
        return false;
    }
    let safe_scroll = if scroll_px.is_finite() { scroll_px } else { 0.0 };
    safe_scroll >= max_scroll_px - TELEPROMPTER_SCROLL_TOLERANCE_PX
}

pub fn resolve_teleprompter_position(tracked_px: f64, actual_px: f64) -> f64 {
    if !actual_px.is_finite() {
        return if tracked_px.is_finite() {
            tracked_px.max(0.0)
        } else {
            0.0
        };
    }
    if !tracked_px.is_finite() {
        return actual_px.max(0.0);
    }
    if (actual_px - tracked_px).abs() > TELEPROMPTER_SCROLL_TOLERANCE_PX {
        actual_px.max(0.0)
    } else {
        tracked_px.max(0.0)
    }
}

impl NotesTeleprompterState {
    pub fn new() -> Self {
        Self {
            playing: false,
            speed_px_per_sec: DEFAULT_TELEPROMPTER_SPEED,
            font_size_px: DEFAULT_NOTES_FONT_SIZE,
            mirrored: false,
            scroll_pos_px: 0.0,
            bold_active: false,
            italic_active: false,
            bullet_active: false,
        }
    }

    /// True while editing/formatting should be locked (auto-scroll or mirrored presentation).
    pub fn editing_locked(&self) -> bool {
        self.playing || self.mirrored
    }

    pub fn speed_label(&self) -> String {
        format!("{} px/s", self.speed_px_per_sec.round() as i32)
    }

    pub fn font_size_label(&self) -> String {
        format!("{}px", self.font_size_px)
    }

    pub fn toggle_play(&mut self, actual_scroll_px: f64, max_scroll_px: f64) -> TogglePlayOutcome {
        if self.playing {
            self.playing = false;
            return TogglePlayOutcome::Paused;
        }
        self.playing = true;
        if is_at_teleprompter_end(actual_scroll_px, max_scroll_px) {
            self.scroll_pos_px = 0.0;
            TogglePlayOutcome::StartedFromTop
        } else {
            self.scroll_pos_px = if actual_scroll_px.is_finite() {
                actual_scroll_px.max(0.0)
            } else {
                0.0
            };
            TogglePlayOutcome::Started
        }
    }

    pub fn pause(&mut self) {
        self.playing = false;
    }

    pub fn set_speed(&mut self, speed: f32) -> f32 {
        self.speed_px_per_sec = clamp_teleprompter_speed(speed);
        self.speed_px_per_sec
    }

    pub fn decrease_speed(&mut self) -> f32 {
        self.set_speed(self.speed_px_per_sec - TELEPROMPTER_SPEED_STEP)
    }

    pub fn increase_speed(&mut self) -> f32 {
        self.set_speed(self.speed_px_per_sec + TELEPROMPTER_SPEED_STEP)
    }

    pub fn set_font_size(&mut self, size_px: i32) -> i32 {
        self.font_size_px = clamp_notes_font_size(size_px);
        self.font_size_px
    }

    pub fn decrease_font_size(&mut self) -> i32 {
        self.set_font_size(self.font_size_px - NOTES_FONT_SIZE_STEP)
    }

    pub fn increase_font_size(&mut self) -> i32 {
        self.set_font_size(self.font_size_px + NOTES_FONT_SIZE_STEP)
    }

    pub fn toggle_mirror(&mut self) -> bool {
        self.mirrored = !self.mirrored;
        self.mirrored
    }

    pub fn reset_to_top(&mut self) {
        self.playing = false;
        self.scroll_pos_px = 0.0;
    }

    pub fn scroll_by_wheel(&mut self, delta_px: f64, max_scroll_px: f64) -> f64 {
        let max_s = if max_scroll_px.is_finite() {
            max_scroll_px.max(0.0)
        } else {
            0.0
        };
        let d = if delta_px.is_finite() { delta_px } else { 0.0 };
        self.scroll_pos_px = (self.scroll_pos_px + d).clamp(0.0, max_s);
        self.scroll_pos_px
    }

    /// Advance the fractional scroll accumulator by `elapsed_ms`.
    pub fn tick(
        &mut self,
        elapsed_ms: f64,
        actual_scroll_px: f64,
        max_scroll_px: f64,
    ) -> TeleprompterTickOutcome {
        if !self.playing {
            return TeleprompterTickOutcome::Idle;
        }
        let safe_max = if max_scroll_px.is_finite() {
            max_scroll_px.max(0.0)
        } else {
            0.0
        };
        let safe_elapsed = if elapsed_ms.is_finite() {
            elapsed_ms.clamp(0.0, MAX_TELEPROMPTER_FRAME_MS)
        } else {
            0.0
        };
        let base = resolve_teleprompter_position(self.scroll_pos_px, actual_scroll_px);
        let delta = f64::from(clamp_teleprompter_speed(self.speed_px_per_sec)) * safe_elapsed
            / 1000.0;
        let next = (base + delta).min(safe_max);
        self.scroll_pos_px = next;

        if is_at_teleprompter_end(next, safe_max) {
            self.scroll_pos_px = safe_max;
            self.playing = false;
            TeleprompterTickOutcome::ReachedEnd {
                target_scroll_px: safe_max,
            }
        } else {
            TeleprompterTickOutcome::Scrolled {
                target_scroll_px: next,
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlainFormatKind {
    Bold,
    Italic,
    Bullet,
}

/// Fallback plain-text formatting helper when `MSFTEDIT.DLL` RichEdit is unavailable.
/// Operates on UTF-16 code unit indices (`sel_start..sel_end`) matching Win32 `EM_GETSEL`.
pub fn apply_plain_text_format(
    text: &str,
    sel_start_u16: usize,
    sel_end_u16: usize,
    kind: PlainFormatKind,
) -> (String, usize, usize) {
    let units: Vec<u16> = text.encode_utf16().collect();
    let s = sel_start_u16.min(units.len());
    let e = sel_end_u16.min(units.len()).max(s);

    let prefix = String::from_utf16_lossy(&units[..s]);
    let selected = String::from_utf16_lossy(&units[s..e]);
    let suffix = String::from_utf16_lossy(&units[e..]);

    match kind {
        PlainFormatKind::Bold => {
            let wrapped = format!("**{selected}**");
            let out = format!("{prefix}{wrapped}{suffix}");
            let new_start = s + 2;
            let new_end = new_start + (e - s);
            (out, new_start, new_end)
        }
        PlainFormatKind::Italic => {
            let wrapped = format!("*{selected}*");
            let out = format!("{prefix}{wrapped}{suffix}");
            let new_start = s + 1;
            let new_end = new_start + (e - s);
            (out, new_start, new_end)
        }
        PlainFormatKind::Bullet => {
            let insert = if selected.is_empty() {
                "• ".to_string()
            } else {
                selected
                    .split('\n')
                    .map(|line| {
                        if line.trim_start().starts_with("• ") {
                            line.to_string()
                        } else {
                            format!("• {line}")
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            let insert_len = insert.encode_utf16().count();
            let out = format!("{prefix}{insert}{suffix}");
            let caret = s + insert_len;
            (out, caret, caret)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speed_and_font_size_clamp_cleanly() {
        let mut st = NotesTeleprompterState::new();
        assert_eq!(st.speed_px_per_sec, DEFAULT_TELEPROMPTER_SPEED);
        assert_eq!(st.font_size_px, DEFAULT_NOTES_FONT_SIZE);
        assert_eq!(st.speed_label(), "40 px/s");
        assert_eq!(st.font_size_label(), "16px");

        for _ in 0..20 {
            st.decrease_speed();
        }
        assert_eq!(st.speed_px_per_sec, MIN_TELEPROMPTER_SPEED);

        for _ in 0..20 {
            st.increase_speed();
        }
        assert_eq!(st.speed_px_per_sec, MAX_TELEPROMPTER_SPEED);
        assert_eq!(st.set_speed(f32::NAN), DEFAULT_TELEPROMPTER_SPEED);

        for _ in 0..30 {
            st.decrease_font_size();
        }
        assert_eq!(st.font_size_px, MIN_NOTES_FONT_SIZE);

        for _ in 0..30 {
            st.increase_font_size();
        }
        assert_eq!(st.font_size_px, MAX_NOTES_FONT_SIZE);
    }

    #[test]
    fn play_pause_mirror_and_reset_transitions() {
        let mut st = NotesTeleprompterState::new();
        assert!(!st.editing_locked());

        assert_eq!(st.toggle_play(0.0, 200.0), TogglePlayOutcome::Started);
        assert!(st.playing);
        assert!(st.editing_locked());

        assert_eq!(st.toggle_play(50.0, 200.0), TogglePlayOutcome::Paused);
        assert!(!st.playing);
        assert!(!st.editing_locked());

        // Starting while at the bottom replays from the top.
        assert_eq!(st.toggle_play(199.5, 200.0), TogglePlayOutcome::StartedFromTop);
        assert!(st.playing);
        assert_eq!(st.scroll_pos_px, 0.0);

        // Mirror locks editing independently of play state.
        st.pause();
        assert!(!st.editing_locked());
        assert!(st.toggle_mirror());
        assert!(st.editing_locked());
        assert!(!st.toggle_mirror());
        assert!(!st.editing_locked());

        // Reset stops playback and zeroes scroll position.
        st.toggle_play(40.0, 200.0);
        st.scroll_pos_px = 123.4;
        st.reset_to_top();
        assert!(!st.playing);
        assert_eq!(st.scroll_pos_px, 0.0);
    }

    #[test]
    fn tick_accumulates_subpixel_scroll_adopts_manual_drag_and_stops_at_end() {
        let mut st = NotesTeleprompterState::new();
        st.set_speed(MIN_TELEPROMPTER_SPEED); // 10 px/s -> 0.16 px per 16ms frame
        st.toggle_play(0.0, 50.0);

        // Simulate integer-snapped scroll control reporting `0` until accumulated >= 1px.
        let mut reported = 0.0;
        for _ in 0..10 {
            let outcome = st.tick(16.0, reported, 50.0);
            match outcome {
                TeleprompterTickOutcome::Scrolled { target_scroll_px } => {
                    reported = target_scroll_px.floor();
                }
                other => panic!("expected Scrolled, got {other:?}"),
            }
        }
        // 10 * 0.16 = 1.6 px -> must NOT stall at 0!
        assert!((st.scroll_pos_px - 1.6).abs() < 1e-6);
        assert_eq!(reported, 1.0);

        // User scrolls manually to 45.0 -> drift > 1px, so manual scroll wins.
        let outcome = st.tick(50.0, 45.0, 50.0);
        assert_eq!(
            outcome,
            TeleprompterTickOutcome::Scrolled {
                target_scroll_px: 45.5
            }
        );

        // Increase speed and hit the bottom cleanly.
        st.set_speed(100.0);
        let outcome = st.tick(100.0, 45.5, 50.0);
        assert_eq!(
            outcome,
            TeleprompterTickOutcome::ReachedEnd {
                target_scroll_px: 50.0
            }
        );
        assert!(!st.playing);

        // When content fits viewport (`max_scroll == 0`), playback remains armed.
        st.toggle_play(0.0, 0.0);
        let outcome = st.tick(33.0, 0.0, 0.0);
        assert_eq!(
            outcome,
            TeleprompterTickOutcome::Scrolled {
                target_scroll_px: 0.0
            }
        );
        assert!(st.playing);
    }

    #[test]
    fn toolbar_layout_has_positive_non_overlapping_controls_at_default_and_min_sizes() {
        for (cw, ch) in [
            (NOTES_WINDOW_DEFAULT_W - 16, NOTES_WINDOW_DEFAULT_H - 39),
            (NOTES_WINDOW_MIN_W - 16, NOTES_WINDOW_MIN_H - 39),
            (640, 480),
        ] {
            let lay = compute_notes_toolbar_layout(cw, ch);
            assert!(lay.edit_rect.is_positive());
            assert!(lay.edit_rect.y >= lay.toolbar_rect.bottom());
            assert!(lay.edit_rect.right() <= cw);
            assert!(lay.edit_rect.bottom() <= ch);

            let ctrls = lay.toolbar_controls();
            for (i, (id_a, a)) in ctrls.iter().enumerate() {
                assert!(a.is_positive(), "control {id_a} has zero rect");
                assert!(a.x >= 0 && a.y >= 0, "control {id_a} negative origin");
                assert!(a.right() <= cw, "control {id_a} overflows width {cw}: {a:?}");
                assert!(
                    a.bottom() <= lay.edit_rect.y,
                    "control {id_a} overlaps edit area: {a:?}"
                );
                for (id_b, b) in &ctrls[i + 1..] {
                    assert!(
                        !a.overlaps(*b),
                        "controls {id_a} ({a:?}) and {id_b} ({b:?}) overlap at {cw}x{ch}"
                    );
                }
            }
        }
    }

    #[test]
    fn plain_text_fallback_formats_bold_italic_and_bullets() {
        let (b, s, e) = apply_plain_text_format("hello world", 6, 11, PlainFormatKind::Bold);
        assert_eq!(b, "hello **world**");
        assert_eq!((s, e), (8, 13));

        let (it, s, e) = apply_plain_text_format("hello world", 0, 5, PlainFormatKind::Italic);
        assert_eq!(it, "*hello* world");
        assert_eq!((s, e), (1, 6));

        let (bul, _, _) = apply_plain_text_format("one\ntwo", 0, 7, PlainFormatKind::Bullet);
        assert_eq!(bul, "• one\n• two");
    }
}
