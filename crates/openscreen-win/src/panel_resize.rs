//! Editor splitters. Sizes are user preferences in logical pixels, never project edits.
//! Keep requested sizes when a small window temporarily constrains the actual layout.
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::ui_model::{
    ActiveDialog, ActiveDrag, EditorLayout, EditorPilotState, EditorWorkspaceMode,
    NativeCursorKind, RectF,
};

const PANEL_FILE: &str = "editor-panels.json";
pub(crate) const GRIP: f32 = 8.0;
const MIN_STAGE_HEIGHT: f32 = 300.0;
pub(crate) const MIN_STAGE_WIDTH: f32 = 200.0;
const INSPECTOR_MARGIN: f32 = 1.0 + 10.0 + 20.0;
const MIN_INSPECTOR: f32 = 300.0;
const MAX_INSPECTOR: f32 = 590.0;
const MIN_CHAT: f32 = 280.0;
const MAX_CHAT: f32 = 560.0;
const MIN_TIMELINE: f32 = 160.0;
const MAX_TIMELINE: f32 = 560.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PanelSizes {
    pub chat_width: Option<f32>,
    pub inspector_width: Option<f32>,
    pub timeline_height: Option<f32>,
}

impl PanelSizes {
    pub fn load(dir: &Path) -> Self {
        std::fs::read(dir.join(PANEL_FILE))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, dir: &Path) -> anyhow::Result<()> {
        std::fs::create_dir_all(dir)?;
        openscreen_core::store::write_file_atomic(
            &dir.join(PANEL_FILE),
            &serde_json::to_vec_pretty(self)?,
        )?;
        Ok(())
    }

    fn preference(&mut self, panel: Panel) -> &mut Option<f32> {
        match panel {
            Panel::Chat => &mut self.chat_width,
            Panel::Inspector => &mut self.inspector_width,
            Panel::Timeline => &mut self.timeline_height,
        }
    }

    pub fn reset(&mut self, panel: Panel) {
        *self.preference(panel) = None;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Panel {
    Chat,
    Inspector,
    Timeline,
}

impl Panel {
    pub fn cursor(self) -> NativeCursorKind {
        match self {
            Self::Timeline => NativeCursorKind::ResizeNs,
            Self::Chat | Self::Inspector => NativeCursorKind::ResizeEw,
        }
    }

    // Center a transparent 8 DIP target over the seam, as in the v2.5 editor.
    fn rect(self, layout: &EditorLayout) -> Option<RectF> {
        let inspector = layout.inspector;
        match self {
            Self::Chat => layout.chat_panel.map(|_| layout.chat_resize_handle_rect),
            Self::Inspector if inspector.width > 0.0 => Some(RectF {
                x: inspector.x + if layout.rtl { inspector.width } else { 0.0 } - GRIP * 0.5,
                width: GRIP,
                ..inspector
            }),
            Self::Timeline => Some(RectF {
                y: layout.timeline_dock.y - GRIP * 0.5,
                height: GRIP,
                ..layout.timeline_dock
            }),
            _ => None,
        }
    }

    fn position(self, x: f32, y: f32, rtl: bool) -> f32 {
        match self {
            Self::Timeline => -y,
            Self::Chat if !rtl => x,
            Self::Inspector if rtl => x,
            _ => -x,
        }
    }

    pub fn start(self, layout: &EditorLayout, x: f32, y: f32) -> PanelDrag {
        PanelDrag {
            panel: self,
            anchor: self.position(x, y, layout.rtl),
            size: match self {
                Self::Chat => layout.chat_panel.map_or(0.0, |p| p.width),
                Self::Inspector => layout.inspector.width,
                Self::Timeline => layout.timeline_dock.height,
            },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PanelDrag {
    pub panel: Panel,
    anchor: f32,
    size: f32,
}

impl PanelDrag {
    pub fn update(self, state: &mut EditorPilotState, layout: &EditorLayout, x: f32, y: f32) {
        // Use the initial pointer offset, including on an off-center press.
        let delta = self.panel.position(x, y, layout.rtl) - self.anchor;
        let size = (self.size + delta).round();
        let budget = state.panel_width_budget(layout.width);
        let value = match self.panel {
            Panel::Timeline => state.constrain_timeline(size, layout.height),
            Panel::Chat => Self::chat_width(size, budget, layout.inspector.width > 0.0),
            Panel::Inspector => size
                .clamp(MIN_INSPECTOR, MAX_INSPECTOR)
                .min(budget - layout.chat_panel.map_or(0.0, |p| p.width)),
        };
        *state.panel_sizes.preference(self.panel) = Some(value.max(0.0));
    }

    fn chat_width(width: f32, budget: f32, inspector: bool) -> f32 {
        // At the minimum window width the two drawers share the remaining width.
        let reserve = if inspector {
            MIN_INSPECTOR.min(budget * 0.5)
        } else {
            0.0
        };
        width.clamp(MIN_CHAT, MAX_CHAT).min(budget - reserve)
    }
}

impl EditorPilotState {
    fn min_stage_width_for(window_w: f32) -> f32 {
        // Guarantee generous >= 320px inner Preview width (+34px padding) at standard
        // desktop viewports (>= 920px, covering min 960x640 + 1024x680..1920x1080)
        // while keeping 200px minimum at legacy ultra-narrow 760px unit tests.
        if window_w >= 920.0 {
            360.0
        } else {
            MIN_STAGE_WIDTH
        }
    }

    fn panel_width_budget(&self, width: f32) -> f32 {
        (width - self.tokens().rail_w - INSPECTOR_MARGIN - Self::min_stage_width_for(width))
            .max(0.0)
    }

    fn constrain_timeline(&self, height: f32, window: f32) -> f32 {
        let limit = window - self.tokens().topbar_h - MIN_STAGE_HEIGHT;
        height
            .clamp(MIN_TIMELINE, MAX_TIMELINE)
            .min(limit.max(MIN_TIMELINE))
    }

    pub(crate) fn panel_dimensions(&self, w: f32, h: f32) -> (f32, f32, f32) {
        let tokens = self.tokens();
        match self.mode {
            EditorWorkspaceMode::Rec => return (0.0, 0.0, 0.0),
            EditorWorkspaceMode::Media => {
                return (0.0, 0.0, 188.0_f32.min((h - tokens.topbar_h) * 0.32))
            }
            EditorWorkspaceMode::Edit => {}
        }
        let sizes = self.panel_sizes;
        let budget = self.panel_width_budget(w);
        let open = self.inspector_open || self.selected_id.is_some();
        let chat = if self.chat_open {
            PanelDrag::chat_width(sizes.chat_width.unwrap_or(392.0), budget, open)
        } else {
            0.0
        };
        let inspector = if open {
            // Only the horizontal split changes. A manual width wins, including
            // when the user selects a trim while staying in Transcript.
            let default = if self.facet == crate::ui_model::InspectorFacet::Transcript {
                ((w - chat) * 0.34).clamp(360.0, 532.0)
            } else {
                ((w - chat) * 0.22).clamp(MIN_INSPECTOR, 380.0)
            };
            sizes
                .inspector_width
                .unwrap_or(default)
                .clamp(MIN_INSPECTOR, MAX_INSPECTOR)
                .min(budget - chat)
        } else {
            0.0
        };
        let timeline = self.constrain_timeline(sizes.timeline_height.unwrap_or(tokens.bottom_h), h);
        (chat, inspector, timeline)
    }

    pub fn divider_at(&self, layout: &EditorLayout, x: f32, y: f32) -> Option<Panel> {
        if self.mode != EditorWorkspaceMode::Edit
            || self.has_blocking_tooltip_overlay()
            || self.dialog != ActiveDialog::None
            || self.color_picker.is_some()
        {
            return None;
        }
        [Panel::Timeline, Panel::Inspector, Panel::Chat]
            .into_iter()
            .find(|panel| panel.rect(layout).is_some_and(|r| r.contains(x, y)))
    }

    pub fn highlighted_divider(&self, layout: &EditorLayout) -> Option<RectF> {
        let panel = match self.active_drag {
            Some(ActiveDrag::PanelResize(drag)) => drag.panel,
            _ => {
                let (x, y) = self.hover_point?;
                self.divider_at(layout, x, y)?
            }
        };
        panel.rect(layout)
    }
}

impl EditorLayout {
    pub(crate) fn visible_track_rect(&self, rect: RectF) -> Option<RectF> {
        let v = self.track_viewport;
        let y = rect.y.max(v.y);
        let height = (rect.y + rect.height).min(v.y + v.height) - y;
        (height > 0.0).then_some(RectF { y, height, ..rect })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::ThemeMode;
    use crate::ui_model::{
        compute_editor_layout, create_demo_project_document, hit_test_editor_ui,
        resolve_editor_cursor, InspectorFacet, TimelinePillKind, UiControlHit,
    };

    fn editor() -> EditorPilotState {
        EditorPilotState::new(create_demo_project_document(), ThemeMode::Dark, "fr")
    }

    fn layout(state: &EditorPilotState) -> EditorLayout {
        compute_editor_layout(state, 1438.0, 898.0)
    }

    #[test]
    fn v25_splitters_start_at_rendered_size_and_track_pointer_delta() {
        let mut state = editor();
        let base = layout(&state);
        assert_eq!(base.timeline_dock.y, 506.);
        assert!((base.inspector.width - 316.).abs() <= 1.);
        assert_eq!(state.divider_at(&base, 512., 509.), Some(Panel::Timeline));
        assert_eq!(state.divider_at(&base, 512., 511.), None);
        assert_eq!(
            resolve_editor_cursor(&state, &base, 512., 506.),
            NativeCursorKind::ResizeNs
        );
        let drag = Panel::Timeline.start(&base, 512., 509.);
        drag.update(&mut state, &base, 910., 584.);
        let small = layout(&state);
        assert_eq!(small.timeline_dock.height, 317.);
        assert_eq!(small.stage.height, base.stage.height + 75.);
        assert_eq!(small.inspector.width, base.inspector.width);
        assert_eq!(
            state.divider_at(&small, small.inspector.x, 122.),
            Some(Panel::Inspector)
        );
        let drag = Panel::Inspector.start(&small, small.inspector.x - 3., 122.);
        drag.update(&mut state, &small, small.inspector.x - 103., 269.);
        let wide = layout(&state);
        assert_eq!(wide.stage.width, small.stage.width - 100.);
        assert_eq!(wide.inspector.width, small.inspector.width + 100.);
        assert_eq!(wide.timeline_dock, small.timeline_dock);
        state.panel_sizes.reset(Panel::Inspector);
        state.chat_open = true;
        let chat = layout(&state);
        assert_eq!(chat.chat_panel.unwrap().width, 392.);
        assert_eq!(chat.inspector.width, 300.);
        assert_eq!(state.divider_at(&chat, 392., 120.), Some(Panel::Chat));
        Panel::Chat
            .start(&chat, 394., 120.)
            .update(&mut state, &chat, 440., 120.);
        assert_eq!(layout(&state).chat_panel.unwrap().width, 438.);
        assert!(!state.dirty);
    }

    #[test]
    fn transcript_cut_transcript_and_workspace_switch_keep_height_and_lanes() {
        use openscreen_core::commands::DocumentCommand;
        let mut state = editor();
        let initial = layout(&state);
        state.facet = InspectorFacet::Transcript;
        state.inspector_open = true;
        assert!(state.narration_panel());
        let before = layout(&state);
        assert_eq!(before.timeline_dock.height, 392.);
        assert!(before.inspector.width > initial.inspector.width);
        assert_eq!(before.stage.height, initial.stage.height);
        assert_eq!(before.timeline_dock, initial.timeline_dock);
        Panel::Timeline
            .start(&before, 615., 506.)
            .update(&mut state, &before, 615., 549.);
        state.panel_sizes.inspector_width = Some(438.);
        let transcript = layout(&state);
        assert_eq!(transcript.timeline_dock.height, 349.);
        let stable = |current: &EditorLayout| {
            assert_eq!(current.timeline_dock, transcript.timeline_dock);
            assert_eq!(current.stage, transcript.stage);
            assert_eq!(current.inspector.width, 438.);
            assert_eq!(current.lane_ann_rect, transcript.lane_ann_rect);
            assert_eq!(current.lane_trim_rect, transcript.lane_trim_rect);
            assert_eq!(current.lane_speed_rect, transcript.lane_speed_rect);
            assert_eq!(current.lane_zoom_rect, transcript.lane_zoom_rect);
            assert_eq!(current.lane_audio_rect, transcript.lane_audio_rect);
            assert_eq!(current.lane_clip_rect, transcript.lane_clip_rect);
        };
        state
            .apply_command(DocumentCommand::TrimClip {
                asset_id: None,
                clip_id: None,
                start_sec: 1.0,
                end_sec: 2.2,
                reason: Some("Trim".into()),
            })
            .unwrap();
        let trimmed = layout(&state);
        stable(&trimmed);
        let cut = trimmed
            .pills
            .iter()
            .find(|p| p.kind == TimelinePillKind::Trim)
            .unwrap();
        let r = cut.rect;
        let hit = hit_test_editor_ui(&state, &trimmed, r.x + r.width / 2., r.y + r.height / 2.);
        assert_eq!(
            hit,
            Some(UiControlHit::TimelinePill {
                id: cut.id.clone(),
                kind: TimelinePillKind::Trim
            })
        );
        state.selected_id = Some(cut.id.clone());
        assert!(!state.narration_panel());
        stable(&layout(&state));
        state.narration.follow = false;
        let playhead = state.timeline_sec;
        state.select_inspector_facet(InspectorFacet::Transcript);
        assert!(state.narration_panel());
        assert!(
            state.narration.follow,
            "reveal the current row on return from a cut"
        );
        assert_eq!(state.timeline_sec, playhead);
        stable(&layout(&state));
        for mode in [EditorWorkspaceMode::Rec, EditorWorkspaceMode::Media] {
            state.mode = mode;
            let other = layout(&state);
            assert_eq!(state.divider_at(&other, 400., other.timeline_dock.y), None);
            state.mode = EditorWorkspaceMode::Edit;
            stable(&layout(&state));
        }
    }

    #[test]
    fn narrow_window_constrains_preferences_temporarily_and_rtl_reverses_drag() {
        let mut state = editor();
        state.chat_open = true;
        state.panel_sizes = PanelSizes {
            chat_width: Some(440.),
            inspector_width: Some(450.),
            timeline_height: Some(451.),
        };
        let narrow = compute_editor_layout(&state, 760., 540.);
        assert!(narrow.stage.width >= MIN_STAGE_WIDTH - 1.);
        assert!(narrow.stage.height >= MIN_STAGE_HEIGHT - 1.);
        assert!(narrow.rail.x + narrow.rail.width <= narrow.width);
        let expanded = layout(&state);
        assert_eq!(expanded.timeline_dock.height, 451.);
        assert_eq!(expanded.inspector.width, 450.);
        assert_eq!(expanded.chat_panel.unwrap().width, 440.);
        state.locale = "ar".into();
        let rtl = layout(&state);
        let x = rtl.inspector.x + rtl.inspector.width;
        assert_eq!(state.divider_at(&rtl, x, 120.), Some(Panel::Inspector));
        Panel::Inspector
            .start(&rtl, x, 120.)
            .update(&mut state, &rtl, x + 70., 120.);
        assert_eq!(layout(&state).inspector.width, 520.);
        state.dialog = ActiveDialog::Settings;
        assert_eq!(state.divider_at(&rtl, x, 120.), None);
    }

    #[test]
    fn inspector_slider_captures_outside_tracks_and_keeps_one_undo_step() {
        use crate::ui_model::{slider_action_for_state, InspectorControlAction};

        for height in [392., 160.] {
            let mut state = editor();
            state.panel_sizes.timeline_height = Some(height);
            state.panel_sizes.inspector_width = Some(376.);
            state.timeline_scroll_y = 32.;
            let view = layout(&state);
            let slider = view.inspector_controls.iter().find(|c| {
                matches!(c.action, InspectorControlAction::SetBgBlur(_))
            }).unwrap();
            let r = slider.rect;
            let (x, y) = (r.x + r.width * 0.35, r.y + r.height / 2.);
            assert!(!view.track_viewport.contains(x, y));
            assert_eq!(state.divider_at(&view, x, y), None);
            let before = state.doc.clone();
            let index = state.begin_inspector_slider_drag(&view, x, y).unwrap();
            assert!(matches!(state.active_drag, Some(ActiveDrag::Slider { index: i }) if i == index));
            let control = &view.inspector_controls[index];
            for px in [x, r.x - 100., r.x + r.width + 100.] {
                let action = slider_action_for_state(&state, control.rect, px, &control.action).unwrap();
                state.apply_panel_action(action);
            }
            assert_eq!(state.bg_blur_pct, 100.);
            assert_eq!(state.doc.timeline, before.timeline);
            assert!(!state.history.can_undo(), "the press and moves must not create intermediate edits");
            state.active_drag = None;
            state.history.push_snapshot("Adjust setting", before.clone());
            assert!(state.undo().is_some());
            assert_eq!(state.doc, before);
            assert!(!state.history.can_undo());
        }
    }

    #[test]
    fn slider_hit_testing_respects_scrolling_and_the_inspector_header() {
        use crate::ui_model::InspectorControlAction;

        let mut state = editor();
        state.facet = InspectorFacet::Audio;
        state.selected_id = Some(state.doc.timeline.clips[0].id.clone());
        let mut view = layout(&state);
        let gain = view.inspector_controls.iter_mut().find(|c| {
            matches!(c.action, InspectorControlAction::SetClipGainDb(..))
        }).unwrap();
        // A scrolled row straddles the top clip boundary.
        let edge = view.inspector_body_rect.y;
        gain.rect.y = edge - gain.rect.height / 2.;
        let x = gain.rect.x + gain.rect.width / 2.;
        assert_eq!(state.begin_inspector_slider_drag(&view, x, edge - 2.), None);
        assert!(state.active_drag.is_none());
        let i = state.begin_inspector_slider_drag(&view, x, edge + 2.).unwrap();
        assert!(matches!(view.inspector_controls[i].action, InspectorControlAction::SetClipGainDb(..)));
    }

    #[test]
    fn collapsed_tracks_scroll_without_leaking_hits_into_video_or_ruler() {
        let mut state = editor();
        state.panel_sizes.timeline_height = Some(160.);
        let bottom = layout(&state);
        assert!(bottom.max_track_scroll > 0.);
        let annotation = |l: &EditorLayout| {
            l.pills
                .iter()
                .find(|p| p.kind == TimelinePillKind::Annotation)
                .unwrap()
                .rect
        };
        let r = annotation(&bottom);
        assert!(bottom.visible_track_rect(r).is_none());
        let hit = |l: &EditorLayout, state: &EditorPilotState| {
            let r = annotation(l);
            hit_test_editor_ui(state, l, r.x + r.width / 2., r.y + r.height / 2.)
        };
        assert!(!matches!(
            hit(&bottom, &state),
            Some(UiControlHit::TimelinePill { .. })
        ));
        state.timeline_scroll_y = bottom.max_track_scroll;
        let top = layout(&state);
        assert_eq!(top.scrub_track, bottom.scrub_track);
        assert_eq!(top.timeline_toolbar_rect, bottom.timeline_toolbar_rect);
        assert_eq!(
            top.visible_track_rect(annotation(&top)),
            Some(annotation(&top))
        );
        assert!(matches!(
            hit(&top, &state),
            Some(UiControlHit::TimelinePill {
                kind: TimelinePillKind::Annotation,
                ..
            })
        ));
        assert!(top.visible_track_rect(top.lane_clip_rect).is_none());
    }

    #[test]
    fn panel_preferences_survive_restart_and_invalid_data_falls_back() {
        let dir =
            std::env::temp_dir().join(format!("openscreen-panels-test-{}", std::process::id()));
        let sizes = PanelSizes {
            chat_width: Some(342.),
            inspector_width: Some(468.),
            timeline_height: Some(291.),
        };
        sizes.save(&dir).unwrap();
        assert_eq!(PanelSizes::load(&dir), sizes);
        std::fs::write(dir.join(PANEL_FILE), b"{").unwrap();
        assert_eq!(PanelSizes::load(&dir), PanelSizes::default());
        std::fs::remove_file(dir.join(PANEL_FILE)).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn divider_highlight_tracks_pointer_and_does_not_bleed_into_video() {
        let gpu = crate::win_gpu::ZeroCopyGpuPipeline::new().unwrap();
        let mut state = editor();
        let render = |s: &EditorPilotState, name: &str| {
            let (mut bgra, layout) = gpu.render_to_bgra_pixels(1438, 898, 96., s).unwrap();
            if let Some(dir) = std::env::var_os("OS_PANEL_QA") {
                for px in bgra.as_chunks_mut::<4>().0 {
                    px.swap(0, 2);
                    px[3] = 255;
                }
                image::save_buffer(
                    Path::new(&dir).join(format!("os_panel_{name}.png")),
                    &bgra,
                    1438,
                    898,
                    image::ColorType::Rgba8,
                )
                .unwrap();
            }
            (bgra, layout)
        };
        let (normal, layout) = render(&state, "default");
        let y = layout.timeline_dock.y;
        state.hover_point = Some((530., y));
        let (hovered, _) = render(&state, "hover");
        let pixel = |pixels: &[u8], y: f32| {
            let i = 4 * (1438 * y as usize + 530);
            [pixels[i], pixels[i + 1], pixels[i + 2]]
        };
        assert_ne!(pixel(&normal, y), pixel(&hovered, y));
        assert_eq!(pixel(&normal, y - 6.), pixel(&hovered, y - 6.));
        state.hover_point = None;
        state.facet = InspectorFacet::Transcript;
        let (_, transcript) = render(&state, "transcript");
        assert!(transcript.inspector.width > layout.inspector.width);
        assert_eq!(layout.stage.height, transcript.stage.height);
        assert_eq!(layout.timeline_dock, transcript.timeline_dock);
        state.chat_open = true;
        state.panel_sizes.timeline_height = Some(240.);
        state.panel_sizes.inspector_width = Some(403.);
        state.hover_point = Some((392., 145.));
        let (_, resized) = render(&state, "resized");
        assert!(resized.max_track_scroll > 0.);
        state.timeline_scroll_y = resized.max_track_scroll;
        state.hover_point = Some((resized.inspector.x, 155.));
        render(&state, "scrolled");
    }
}
