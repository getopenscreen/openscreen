//! Preview a clip reorder in paint space. The ruler, document and hit targets
//! stay in their original positions until the button is released.
use crate::ui_model::{
    raw_timeline_duration_sec, ActiveDrag, EditorLayout, EditorPilotState, LayoutSegmentRect,
    RectF, TimelinePillKind, TimelinePillRect,
};
use std::time::{Duration, Instant};

const THRESHOLD: f32 = 4.;
const SLIDE: Duration = Duration::from_millis(150);

#[derive(Clone, Debug, PartialEq)]
struct Slot {
    start: f32,
    end: f32,
    previous: f32,
    goal: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ClipReorder {
    pub(crate) clip_id: String,
    from: usize,
    target: usize,
    anchor: f32,
    dx: f32,
    moving: bool,
    rtl: bool,
    slots: Vec<Slot>,
    transition: Option<Instant>,
}

impl ClipReorder {
    pub(crate) fn new(
        state: &EditorPilotState,
        layout: &EditorLayout,
        from: usize,
        anchor: f32,
    ) -> Self {
        // Use the entire ruler, including off-screen clips. Visible card widths
        // exclude gutters and become truncated when the timeline is zoomed.
        let track = layout.scrub_track;
        let total = raw_timeline_duration_sec(&state.doc).max(1.);
        let span = (total / state.timeline_zoom.max(1.) as f64).max(0.25);
        let scroll = (state.timeline_scroll_x as f64).clamp(0., (total - span).max(0.));
        let position = |sec: f64| {
            let frac = ((sec - scroll) / span) as f32;
            // Timeline tracks stay strictly chronological LTR (`0:00 -> duration`) in all locales.
            track.x + track.width * frac
        };
        let clips = &state.doc.timeline.clips;
        let slots = clips
            .iter()
            .map(|clip| Slot {
                start: position(clip.timeline_start_sec),
                end: position(clip.timeline_end_sec),
                previous: 0.,
                goal: 0.,
            })
            .collect();
        Self {
            clip_id: clips[from].id.clone(),
            from,
            target: from,
            anchor,
            dx: 0.,
            moving: false,
            rtl: false,
            slots,
            transition: None,
        }
    }

    fn ease(&self, now: Instant) -> f32 {
        let Some(start) = self.transition else {
            return 1.;
        };
        let t = (now.saturating_duration_since(start).as_secs_f32() / SLIDE.as_secs_f32()).min(1.);
        1. - (1. - t).powi(3)
    }

    pub(crate) fn update(&mut self, x: f32, now: Instant) {
        self.dx = x - self.anchor;
        self.moving |= self.dx.abs() >= THRESHOLD;
        if !self.moving {
            return;
        }
        let full = self.slots.partition_point(|s| {
            let mid = (s.start + s.end) * 0.5;
            if self.rtl {
                x < mid
            } else {
                x > mid
            }
        });
        let target = full - usize::from(full > self.from);
        if target == self.target {
            return;
        }
        let ease = self.ease(now);
        let width = self.slots[self.from].end - self.slots[self.from].start;
        for (i, s) in self.slots.iter_mut().enumerate() {
            s.previous += (s.goal - s.previous) * ease;
            s.goal = if self.from < i && i <= target {
                -width
            } else if target <= i && i < self.from {
                width
            } else {
                0.
            };
        }
        self.transition = Some(now);
        self.target = target;
    }

    pub(crate) fn click(&self) -> bool {
        !self.moving
    }

    pub(crate) fn destination(&self) -> Option<usize> {
        (self.moving && self.from != self.target).then_some(self.target)
    }

    pub(crate) fn animating(&self) -> bool {
        self.transition.is_some_and(|start| start.elapsed() < SLIDE)
    }
}

pub(crate) struct Preview {
    pub pills: Vec<TimelinePillRect>,
    pub layouts: Vec<LayoutSegmentRect>,
    pub dragged_id: String,
}

impl Preview {
    pub fn render(state: &EditorPilotState, layout: &EditorLayout, now: Instant) -> Option<Self> {
        let Some(ActiveDrag::ClipReorder(drag)) = &state.active_drag else {
            return None;
        };
        if !drag.moving {
            return None;
        }
        let ease = drag.ease(now);
        let offset = |i: usize, s: &Slot| {
            if i == drag.from {
                drag.dx
            } else {
                s.previous + (s.goal - s.previous) * ease
            }
        };
        // Coalesce adjacent portions that still travel together. A range
        // crossing the dragged clip can split visually without editing it.
        let mut runs: Vec<(f32, f32, f32, bool)> = Vec::new();
        for (i, s) in drag.slots.iter().enumerate() {
            let dx = offset(i, s);
            let held = i == drag.from;
            if let Some(last) = runs.last_mut() {
                if last.2 == dx && last.3 == held && (last.1 - s.start).abs() < 0.01 {
                    last.1 = s.end;
                    continue;
                }
            }
            runs.push((s.start, s.end, dx, held));
        }
        let fragments = |rect: RectF| {
            runs.iter().filter_map(move |&(a, b, dx, held)| {
                let left = rect.x.max(a.min(b));
                let right = (rect.x + rect.width).min(a.max(b));
                (right > left + 0.001).then_some((
                    RectF {
                        x: left + dx,
                        width: right - left,
                        ..rect
                    },
                    held,
                ))
            })
        };
        let mut pills = Vec::with_capacity(layout.pills.len());
        let mut top = Vec::new();
        let mut layouts = Vec::new();
        for pill in &layout.pills {
            match pill.kind {
                TimelinePillKind::Audio => pills.push(pill.clone()),
                TimelinePillKind::Clip => {
                    let Some(i) = state
                        .doc
                        .timeline
                        .clips
                        .iter()
                        .position(|c| c.id == pill.id)
                    else {
                        continue;
                    };
                    let Some(slot) = drag.slots.get(i) else {
                        continue;
                    };
                    let mut card = pill.clone();
                    card.rect.x += offset(i, slot);
                    if i == drag.from {
                        top.push(card);
                    } else {
                        pills.push(card);
                    }
                }
                _ => {
                    for (rect, held) in fragments(pill.rect) {
                        let mut part = pill.clone();
                        part.rect = rect;
                        if held {
                            top.push(part);
                        } else {
                            pills.push(part);
                        }
                    }
                }
            }
        }
        pills.extend(top);
        for seg in &layout.layout_segments {
            for (rect, _) in fragments(seg.rect) {
                layouts.push(LayoutSegmentRect {
                    rect,
                    boundary_handle: None,
                    ..seg.clone()
                });
            }
        }
        Some(Self {
            pills,
            layouts,
            dragged_id: drag.clip_id.clone(),
        })
    }
}
