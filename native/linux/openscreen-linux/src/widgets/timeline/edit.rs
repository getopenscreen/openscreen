//! Hit-test the displayed pill, then commit a single edit in raw timeline
//! coordinates. Fragmentation and clip-link updates belong to the core.
use crate::ui_state::{TimelinePill, TimelineTrackLane as Lane, V4TimelineModel};
use anyhow::{ensure, Result};
use openscreen_core::{
    commands::{CommandHistory, DocumentCommand},
    document::{AxcutAsset, AxcutClip, AxcutDocument, LayoutPreset},
    layout_regions::LayoutTile,
    timeline::{
        clamp_span_against_neighbours,
        pills::{self, EditableRegion},
        SpanBounds,
    },
};

pub enum TimelineEdit {
    ImportAudio(f64, Box<AxcutAsset>),
    Speed(f64),
    Layout(f64, LayoutPreset),
    LayoutTile(f64, LayoutTile),
    AutoZoom,
    SmartCuts,
    AutoFocus,
    ClearTimeline,
    Reorder(String, usize),
    Duplicate(String),
    Delete(String),
    Resize(Lane, String, SpanBounds),
    Command(Box<DocumentCommand>),
}

fn replace_region<T: EditableRegion>(
    clips: &[AxcutClip],
    regions: &mut Vec<T>,
    id: &str,
    span: SpanBounds,
) -> Result<()> {
    let member = regions
        .iter()
        .find(|r| r.region_id() == id)
        .ok_or_else(|| anyhow::anyhow!("Region was deleted"))?;
    let parts = pills::region_fragments(clips, member, span);
    ensure!(!parts.is_empty(), "No footage at this position");
    pills::remove_region_pill(regions, id);
    regions.extend(parts);
    Ok(())
}

impl TimelineEdit {
    pub fn apply(self, doc: &mut AxcutDocument, history: &mut CommandHistory) -> Result<()> {
        match self {
            Self::Layout(sec, preset) => {
                let next = super::tools::change_layout(doc, sec, preset)?;
                history.push_snapshot("Change layout", std::mem::replace(doc, next));
            }
            Self::LayoutTile(sec, tile) => {
                let next = super::tools::change_layout_tile(doc, sec, tile)?;
                history.push_snapshot("Change layout", std::mem::replace(doc, next));
            }
            Self::ImportAudio(sec, asset) => {
                let mut next = doc.clone();
                super::tools::import_audio(&mut next, sec, *asset)?;
                history.push_snapshot("Import audio", std::mem::replace(doc, next));
            }
            Self::Speed(sec) => {
                let mut next = doc.clone();
                super::tools::speed(&mut next, sec)?;
                history.push_snapshot("Add speed", std::mem::replace(doc, next));
            }
            Self::AutoZoom => {
                let mut next = doc.clone();
                super::tools::auto_zoom(&mut next)?;
                history.push_snapshot("Auto-zoom", std::mem::replace(doc, next));
            }
            Self::SmartCuts => {
                let mut next = doc.clone();
                super::tools::smart_cuts(&mut next)?;
                history.push_snapshot("Smart cuts", std::mem::replace(doc, next));
            }
            Self::AutoFocus => {
                let mut next = doc.clone();
                super::tools::auto_focus(&mut next)?;
                history.push_snapshot("Auto-focus", std::mem::replace(doc, next));
            }
            Self::ClearTimeline => {
                let mut next = doc.clone();
                super::tools::clear_timeline(&mut next)?;
                history.push_snapshot("Clear timeline", std::mem::replace(doc, next));
            }
            Self::Reorder(clip_id, to_index) => {
                if doc
                    .timeline
                    .clips
                    .get(to_index)
                    .is_some_and(|c| c.id == clip_id)
                {
                    return Ok(());
                }
                history.apply(doc, DocumentCommand::ReorderClip { clip_id, to_index })?;
            }
            Self::Command(command) => {
                history.apply(doc, *command)?;
            }
            Self::Delete(clip_id) => {
                history.apply(doc, DocumentCommand::DeleteClip { clip_id })?;
            }
            Self::Duplicate(id) => {
                let mut next = doc.clone();
                openscreen_core::narration_clips::duplicate_clip(&mut next, &id)?;
                history.push_snapshot("Duplicate clip", std::mem::replace(doc, next));
            }
            Self::Resize(lane, id, span) => {
                let mut next = doc.clone();
                let clips = &next.timeline.clips;
                match lane {
                    Lane::Trim => {
                        let trim = next
                            .timeline
                            .trim_ranges
                            .iter()
                            .find(|t| t.id == id)
                            .ok_or_else(|| anyhow::anyhow!("Cut was deleted"))?;
                        let parts = pills::trim_fragments(clips, trim, span);
                        ensure!(!parts.is_empty(), "No footage at this position");
                        pills::remove_trim_pill(&mut next, &id);
                        next.timeline.trim_ranges.extend(parts);
                    }
                    Lane::Annotation => replace_region(clips, &mut next.annotations, &id, span)?,
                    Lane::Zoom => replace_region(clips, &mut next.zoom_ranges, &id, span)?,
                    Lane::Layout => {
                        let runs = openscreen_core::layout_regions::layout_runs(&next);
                        let Some(index) = runs
                            .iter()
                            .position(|r| r.ids.iter().any(|x| x == &id))
                        else {
                            return Ok(());
                        };
                        let cur = &runs[index];
                        let updated = if (span.start - cur.start).abs() > 1e-4 && index > 0 {
                            openscreen_core::layout_regions::move_layout_boundary(
                                &next,
                                &runs[index].member.id,
                                span.start,
                            )
                        } else if (span.end - cur.end).abs() > 1e-4 && index + 1 < runs.len() {
                            openscreen_core::layout_regions::move_layout_boundary(
                                &next,
                                &runs[index + 1].member.id,
                                span.end,
                            )
                        } else {
                            return Ok(());
                        };
                        if updated.layout_regions == doc.layout_regions {
                            return Ok(());
                        }
                        next = updated;
                    }
                    Lane::Speed => {
                        let group = pills::speed_pills(&next.timeline.speed_ranges)
                            .into_iter()
                            .find(|g| g.ids.contains(&id))
                            .ok_or_else(|| anyhow::anyhow!("Speed range was deleted"))?;
                        let i: usize = id.trim_start_matches("speed_").parse()?;
                        let mut range = next.timeline.speed_ranges[i].clone();
                        range.start_sec = span.start;
                        range.end_sec = span.end;
                        next.timeline.speed_ranges = next
                            .timeline
                            .speed_ranges
                            .into_iter()
                            .enumerate()
                            .filter(|(i, _)| !group.ids.contains(&format!("speed_{i}")))
                            .map(|(_, r)| r)
                            .collect();
                        next.timeline.speed_ranges.push(range);
                        pills::sync_speed_cache(&mut next);
                    }
                    Lane::AudioTrack => {
                        let asset_dur_ms = next
                            .audio_tracks
                            .iter()
                            .find(|t| t.id == id)
                            .and_then(|t| {
                                next.assets
                                    .iter()
                                    .find(|a| a.id == t.asset_id)
                                    .and_then(|a| a.duration_sec)
                                    .filter(|d| *d > 0.0)
                                    .or_else(|| (t.duration_sec > 0.0).then_some(t.duration_sec))
                            })
                            .map(|d| d * 1000.0)
                            .unwrap_or(0.0);
                        let film_end = next.timeline.clips.last().map(|c| c.timeline_end_sec * 1000.0);
                        let track = next
                            .audio_tracks
                            .iter_mut()
                            .find(|t| t.id == id && !openscreen_core::audio_live::is_narration(t))
                            .ok_or_else(|| anyhow::anyhow!("Audio track unavailable"))?;
                        let old_start = track.start_ms;
                        let old_end = track.end_ms;
                        let old_dur = (old_end - old_start).max(50.0);
                        let old_off = track.offset_ms as f64;
                        let new_start = (span.start * 1000.0).max(0.0);
                        let new_end = (span.end * 1000.0).max(new_start + 50.0);
                        let new_dur = new_end - new_start;

                        if (new_dur - old_dur).abs() < 1.0 {
                            // Body translation preserves media in-point offset and duration.
                            // What the end of the film hid comes back when there is room for it.
                            let sound_end = new_start + old_dur
                                + track.end_overflow_ms.unwrap_or(0) as f64;
                            let end = film_end.map_or(sound_end, |film| {
                                sound_end.min(film.max(new_start + old_dur))
                            });
                            track.start_ms = new_start;
                            track.end_ms = end;
                            track.end_overflow_ms = super::tools::overflow_ms(sound_end - end);
                        } else if (new_end - old_end).abs() < 1.0 {
                            // Left-edge trim shifts in-point offset while anchoring `end_ms`.
                            let delta_ms = new_start - old_start;
                            let applied_delta = if track.loop_enabled {
                                delta_ms
                            } else {
                                (old_off + delta_ms).max(0.0) - old_off
                            };
                            let clamped_start =
                                (old_start + applied_delta).clamp(0.0, (old_end - 50.0).max(0.0));
                            let final_delta = clamped_start - old_start;
                            track.start_ms = clamped_start;
                            track.end_ms = old_end;
                            track.offset_ms = (old_off + final_delta).max(0.0).round() as u64;
                            if track.clip_id.is_none() {
                                track.source_start_sec = None;
                            }
                        } else {
                            // Right-edge trim adjusts duration without moving `start_ms` or `offset_ms`.
                            let mut clamped_end = new_end.max(old_start + 50.0);
                            if !track.loop_enabled && asset_dur_ms > 0.0 {
                                let max_end = old_start + (asset_dur_ms - old_off).max(50.0);
                                clamped_end = clamped_end.min(max_end);
                            }
                            track.start_ms = old_start;
                            track.end_ms = clamped_end;
                            track.end_overflow_ms = None;
                            if track.clip_id.is_none() {
                                track.source_end_sec = None;
                            }
                        }
                    }
                    Lane::ShaderEffect => {
                        if let Some(ranges) = &mut next.shader_effect_ranges {
                            if let Some(r) = ranges.iter_mut().find(|r| r.id == id) {
                                r.start_ms = (span.start * 1000.0).max(0.0);
                                r.end_ms = (span.end * 1000.0).max(r.start_ms + 50.0);
                            } else {
                                return Ok(());
                            }
                        } else {
                            return Ok(());
                        }
                    }
                    Lane::Clip => return Ok(()),
                }
                history.push_snapshot("Adjust timeline", std::mem::replace(doc, next));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Handle {
    Left,
    Right,
    Body,
}

fn handle_for(pill: &TimelinePill, pointer: f64) -> Handle {
    let edge = 6_f64.min(0.45 * pill.width);
    if pill.lane == Lane::Clip {
        Handle::Body
    } else if pointer < pill.x + edge {
        Handle::Left
    } else if pointer > pill.x + pill.width - edge {
        Handle::Right
    } else {
        Handle::Body
    }
}

pub(super) fn is_resizable_edge_in_model(
    model: &V4TimelineModel,
    pill: &TimelinePill,
    pointer: f64,
) -> bool {
    let handle = handle_for(pill, pointer);
    if handle == Handle::Body {
        return false;
    }
    if pill.lane != Lane::Layout {
        return true;
    }
    let mut peers: Vec<&TimelinePill> = model
        .pills
        .iter()
        .filter(|q| q.lane == Lane::Layout)
        .collect();
    peers.sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));
    let Some(idx) = peers.iter().position(|q| q.id == pill.id) else {
        return false;
    };
    if (handle == Handle::Left) != model.rtl {
        idx > 0
    } else {
        idx + 1 < peers.len()
    }
}

pub(super) struct Drag {
    pill: TimelinePill,
    handle: Handle,
    pointer: f64,
    pub delta: f64,
}

impl Drag {
    pub fn new(pill: &TimelinePill, pointer: f64) -> Option<Self> {
        Some(Self {
            pill: pill.clone(),
            handle: handle_for(pill, pointer),
            pointer,
            delta: 0.,
        })
    }

    pub fn is_resize(&self) -> bool {
        self.handle != Handle::Body
    }

    fn destination(&self, model: &V4TimelineModel, width: f64) -> usize {
        let t = model.sec_from_x(self.pointer + self.delta, width);
        model
            .pills
            .iter()
            .filter(|p| {
                p.lane == Lane::Clip && p.id != self.pill.id && t >= (p.start_sec + p.end_sec) * 0.5
            })
            .count()
    }

    fn span(&self, model: &V4TimelineModel, width: f64) -> SpanBounds {
        let p = &self.pill;
        let delta = self.delta * model.duration_sec / (width - 40.).max(120.)
            * if model.rtl { -1. } else { 1. };
        let from = SpanBounds {
            start: p.start_sec,
            end: p.end_sec,
        };
        let mut target = from;
        if p.lane == Lane::Layout {
            let mut peers: Vec<&TimelinePill> = model
                .pills
                .iter()
                .filter(|q| q.lane == Lane::Layout)
                .collect();
            peers.sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));
            let Some(idx) = peers.iter().position(|q| q.id == p.id) else {
                return from;
            };
            let eps = 0.05;
            if self.handle == Handle::Body {
                return from;
            } else if (self.handle == Handle::Left) != model.rtl {
                if idx == 0 {
                    return from;
                }
                let prev = peers[idx - 1];
                let min_b = prev.start_sec + eps;
                let max_b = (p.end_sec - eps).max(min_b);
                target.start = (p.start_sec + delta).clamp(min_b, max_b);
            } else {
                if idx + 1 >= peers.len() {
                    return from;
                }
                let next = peers[idx + 1];
                let min_b = p.start_sec + eps;
                let max_b = (next.end_sec - eps).max(min_b);
                target.end = (p.end_sec + delta).clamp(min_b, max_b);
            }
            return target;
        }
        let min = 0.02_f64.min(p.end_sec - p.start_sec);
        if self.handle == Handle::Body {
            let shift = delta.clamp(-p.start_sec, (model.duration_sec - p.end_sec).max(0.));
            target.start += shift;
            target.end += shift;
        } else if (self.handle == Handle::Left) != model.rtl {
            target.start = (p.start_sec + delta).clamp(0., (p.end_sec - min).max(0.));
        } else {
            target.end = (p.end_sec + delta)
                .clamp(p.start_sec + min, model.duration_sec.max(p.start_sec + min));
        }
        let walls: Vec<_> = model
            .pills
            .iter()
            .filter(|q| q.lane == p.lane && q.id != p.id)
            .map(|q| SpanBounds {
                start: q.start_sec,
                end: q.end_sec,
            })
            .collect();
        clamp_span_against_neighbours(target, &walls, from)
    }

    pub fn apply(self, model: &V4TimelineModel, width: f64) -> Option<TimelineEdit> {
        if self.delta.abs() < 3. {
            return None;
        }
        if self.pill.lane == Lane::Layout && self.handle == Handle::Body {
            return None;
        }
        if self.pill.lane == Lane::Clip {
            let index = self.destination(model, width);
            Some(TimelineEdit::Reorder(self.pill.id, index))
        } else {
            let span = self.span(model, width);
            Some(TimelineEdit::Resize(self.pill.lane, self.pill.id, span))
        }
    }

    pub fn draw(
        &self,
        model: &V4TimelineModel,
        cr: &gtk4::cairo::Context,
        width: f64,
        is_light: bool,
    ) {
        if self.delta.abs() < 3. {
            return;
        }
        if self.pill.lane == Lane::Layout && self.handle == Handle::Body {
            return;
        }
        let p = &self.pill;
        let _ = cr.save();
        let src_radius = super::pill_corner_radius(p.lane, p.width, p.height);
        cr.set_source_rgba(0.04, 0.06, 0.10, 0.45);
        super::rounded_rect_path(cr, p.x, p.y, p.width, p.height, src_radius);
        let _ = cr.fill();
        let (x, w) = if p.lane == Lane::Clip {
            let i = self.destination(model, width);
            let others: Vec<_> = model
                .pills
                .iter()
                .filter(|q| q.lane == Lane::Clip && q.id != p.id)
                .collect();
            let marker = others
                .get(i)
                .map(|q| if model.rtl { q.x + q.width } else { q.x })
                .unwrap_or(if model.rtl { 20. } else { width - 20. });
            cr.set_source_rgb(0.82, 0.96, 1.);
            super::rounded_rect_path(cr, marker - 2., p.y - 6., 4., p.height + 12., 2.0);
            let _ = cr.fill();
            (p.x + self.delta, p.width)
        } else {
            let span = self.span(model, width);
            let scale = (width - 40.).max(120.) / model.duration_sec;
            let x = if model.rtl {
                width - 20. - span.end * scale
            } else {
                20. + span.start * scale
            };
            (x, (span.end - span.start) * scale)
        };
        let y = if p.lane == Lane::Clip { p.y - 5. } else { p.y };
        let radius = super::pill_corner_radius(p.lane, w, p.height);
        let (c_top, c_bot) = super::pill_lane_colors(p.lane, is_light);
        let g = gtk4::cairo::LinearGradient::new(x, y, x, y + p.height);
        g.add_color_stop_rgba(0.0, c_top.0, c_top.1, c_top.2, 0.96);
        g.add_color_stop_rgba(1.0, c_bot.0, c_bot.1, c_bot.2, 0.96);
        super::rounded_rect_path(cr, x, y, w, p.height, radius);
        let _ = cr.set_source(&g);
        let _ = cr.fill_preserve();
        if p.lane == Lane::Layout {
            crate::theme::set_brand_source(cr, if is_light { 0.65 } else { 0.55 });
        } else {
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.72);
        }
        cr.set_line_width(1.5);
        let _ = cr.stroke();
        if w > 60. {
            let _ = cr.save();
            super::rounded_rect_path(cr, x, y, w, p.height, radius);
            cr.clip();
            if p.lane == Lane::Layout && !is_light {
                cr.set_source_rgba(0.86, 0.96, 0.92, 0.96);
            } else {
                cr.set_source_rgb(0.05, 0.06, 0.1);
            }
            super::draw_pango_text_vcenter(
                cr,
                "Sans",
                11.0,
                true,
                (x + 8., y + p.height * 0.5),
                &p.label,
            );
            let _ = cr.restore();
        }
        let _ = cr.restore();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui_state::add_trim_with_history;
    use openscreen_core::document::{create_empty_document, RegionOrigin};

    fn three_clips() -> AxcutDocument {
        let mut doc = create_empty_document("test", "Timeline", "2026-01-01T00:00:00Z");
        for (i, id) in ["a", "b", "c"].into_iter().enumerate() {
            doc.timeline.clips.push(AxcutClip {
                id: id.into(),
                asset_id: "shared".into(),
                source_start_sec: 2.,
                source_end_sec: Some(6.),
                timeline_start_sec: i as f64 * 4.,
                timeline_end_sec: (i + 1) as f64 * 4.,
                word_refs: Vec::new(),
                origin: RegionOrigin::User,
                reason: "test".into(),
                crop_region: None,
                rotation: None,
                inserted_speech: None,
                sound: None,
            });
        }
        doc
    }

    #[test]
    fn transport_ends_at_last_kept_frame_after_a_terminal_cut() {
        let mut doc = three_clips();
        let mut history = CommandHistory::new(10);
        let label = super::super::playback_label;
        TimelineEdit::Speed(1.).apply(&mut doc, &mut history).unwrap();
        add_trim_with_history(&mut history, &mut doc, 7., 12.).unwrap();
        // 12 raw seconds, 5 cut at the end, 0.5 saved by a 1.5x region.
        assert_eq!(label(&doc, 3.), "0:02.5 / 0:06.5");
        assert_eq!(label(&doc, 9.), "0:06.5 / 0:06.5");
        assert_eq!(label(&doc, 12.), "0:06.5 / 0:06.5");
        history.undo(&mut doc);
        assert_eq!(label(&doc, 12.), "0:11.5 / 0:11.5");
    }

    #[test]
    fn speed_splits_cache_at_clip_boundary_and_refuses_overlap() {
        let mut doc = three_clips();
        let mut history = CommandHistory::new(10);
        TimelineEdit::Speed(3.)
            .apply(&mut doc, &mut history)
            .unwrap();
        let regions = doc.legacy_editor.as_ref().unwrap()["speedRegions"]
            .as_array()
            .unwrap();
        assert_eq!(regions.len(), 2);
        assert_eq!(regions[0]["clipId"], "a");
        assert_eq!(regions[1]["clipId"], "b");
        assert_eq!(regions[1]["speed"], 1.5);
        assert!(TimelineEdit::Speed(4.)
            .apply(&mut doc, &mut history)
            .is_err());
        history.undo(&mut doc);
        assert_eq!(doc, three_clips());
    }

    #[test]
    fn audio_import_is_undoable_clamped_and_independent_of_narration() {
        let mut doc = three_clips();
        let mut history = CommandHistory::new(10);
        let asset = AxcutAsset {
            id: "sound".into(),
            kind: openscreen_core::document::AssetKind::Audio,
            label: "effect".into(),
            original_path: "effect.wav".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(5.),
            size_bytes: None,
            video: None,
            audio: None,
            transcription_failure: None,
            camera_track: None,
        };
        assert!(TimelineEdit::ImportAudio(12., Box::new(asset.clone()))
            .apply(&mut doc, &mut history)
            .is_err());
        assert_eq!(doc, three_clips());
        TimelineEdit::ImportAudio(9., Box::new(asset))
            .apply(&mut doc, &mut history)
            .unwrap();
        let track = &doc.audio_tracks[0];
        assert!(!openscreen_core::audio_live::is_narration(track));
        assert_eq!((track.start_ms, track.end_ms), (9000., 12000.));
        // The film hides the last 2 s, which come back when the sound moves left.
        assert_eq!((track.source_end_sec, track.end_overflow_ms), (Some(5.), Some(2000)));
        let mut moved = doc.clone();
        let left = SpanBounds { start: 8., end: 11. };
        TimelineEdit::Resize(Lane::AudioTrack, track.id.clone(), left)
            .apply(&mut moved, &mut CommandHistory::new(10))
            .unwrap();
        let sound = &moved.audio_tracks[0];
        assert_eq!((sound.start_ms, sound.end_ms, sound.end_overflow_ms), (8000., 12000., Some(1000)));
        // A trim of the right edge is the new end of the sound.
        let trim = SpanBounds { start: 8., end: 11. };
        TimelineEdit::Resize(Lane::AudioTrack, track.id.clone(), trim)
            .apply(&mut moved, &mut CommandHistory::new(10))
            .unwrap();
        let sound = &moved.audio_tracks[0];
        assert_eq!((sound.end_ms, sound.end_overflow_ms), (11000., None));
        let span = SpanBounds { start: 5., end: 8. };
        TimelineEdit::Resize(Lane::AudioTrack, track.id.clone(), span)
            .apply(&mut doc, &mut history)
            .unwrap();
        assert_eq!(doc.audio_tracks[0].end_ms, 10000.);
        assert_eq!(doc.audio_tracks[0].end_overflow_ms, None);
        history.undo(&mut doc);
        assert_eq!(doc.audio_tracks[0].end_ms, 12000.);
        history.undo(&mut doc);
        assert_eq!(doc, three_clips());
    }

    #[test]
    fn layout_and_focus_share_timeline_undo() {
        let mut doc = three_clips();
        let mut history = CommandHistory::new(10);
        assert!(TimelineEdit::AutoZoom
            .apply(&mut doc, &mut history)
            .is_err());
        assert!(TimelineEdit::AutoFocus
            .apply(&mut doc, &mut history)
            .is_err());
        TimelineEdit::Layout(2., LayoutPreset::DualFrame)
            .apply(&mut doc, &mut history)
            .unwrap();
        assert!(doc
            .layout_regions
            .as_ref()
            .unwrap()
            .iter()
            .any(|r| r.preset == LayoutPreset::DualFrame));
        history.undo(&mut doc);
        assert_eq!(doc, three_clips());
        crate::ui_state::add_zoom_with_history(&mut history, &mut doc, 2., 3., 2, 0.3, 0.7)
            .unwrap();
        doc.zoom_ranges[0].focus_mode = Some(openscreen_core::document::ZoomFocusMode::Manual);
        let before = doc.clone();
        TimelineEdit::AutoFocus
            .apply(&mut doc, &mut history)
            .unwrap();
        assert_eq!(
            doc.zoom_ranges[0].focus_mode,
            Some(openscreen_core::document::ZoomFocusMode::Auto)
        );
        TimelineEdit::AutoFocus
            .apply(&mut doc, &mut history)
            .unwrap();
        assert_eq!(doc, before, "a second click turns it off");
        history.undo(&mut doc);
        history.undo(&mut doc);
        assert_eq!(doc, before);
    }

    #[test]
    fn resize_across_clips_reorder_and_recover_with_undo() {
        let mut doc = three_clips();
        let mut history = CommandHistory::new(10);
        add_trim_with_history(&mut history, &mut doc, 3., 4.5).unwrap();
        let id = doc.timeline.trim_ranges[0].id.clone();
        assert_eq!(doc.timeline.trim_ranges.len(), 2);
        let span = SpanBounds { start: 3., end: 6. };
        TimelineEdit::Resize(Lane::Trim, id, span)
            .apply(&mut doc, &mut history)
            .unwrap();
        assert_eq!(pills::trim_pills(&doc).len(), 1);
        assert_eq!(doc.timeline.trim_ranges[1].clip_id.as_deref(), Some("b"));
        assert_eq!(doc.timeline.trim_ranges[1].end_sec, 4.);
        TimelineEdit::Reorder("c".into(), 1)
            .apply(&mut doc, &mut history)
            .unwrap();
        let groups = pills::trim_pills(&doc);
        assert_eq!(groups.len(), 2);
        assert_eq!((groups[0].start, groups[1].start), (3., 8.));
        history.undo(&mut doc);
        assert_eq!(pills::trim_pills(&doc).len(), 1);
    }

    #[test]
    fn smart_cuts_and_clear_timeline_preserve_clips_and_audio_with_undo() {
        use openscreen_core::document::{
            AssetKind, AudioTrackKind, AxcutTranscript, AxcutTranscriptSegment, AxcutWord,
            TranscriptSegmentKind, WordSource,
        };

        let mut doc = three_clips();
        doc.transcripts.push(AxcutTranscript {
            asset_id: "shared".into(),
            language: "en".into(),
            source_dsl_path: None,
            source_json_path: None,
            segments: vec![AxcutTranscriptSegment {
                id: "seg1".into(),
                kind: TranscriptSegmentKind::Speech,
                start_sec: 2.2,
                end_sec: 5.5,
                text: "Hello um world".into(),
                word_ids: vec!["w1".into(), "w2".into(), "w3".into()],
            }],
            words: vec![
                AxcutWord {
                    fragment_of: None,
                    id: "w1".into(),
                    segment_id: "seg1".into(),
                    start_sec: 2.2,
                    end_sec: 2.6,
                    text: "Hello".into(),
                    original_text: None,
                    source: Some(WordSource::Asr),
                    camera_requested: None,
                    keep_voice: false,
                },
                AxcutWord {
                    fragment_of: None,
                    id: "w2".into(),
                    segment_id: "seg1".into(),
                    start_sec: 2.7,
                    end_sec: 3.0,
                    text: "um".into(),
                    original_text: None,
                    source: Some(WordSource::Asr),
                    camera_requested: None,
                    keep_voice: false,
                },
                AxcutWord {
                    fragment_of: None,
                    id: "w3".into(),
                    segment_id: "seg1".into(),
                    start_sec: 4.5,
                    end_sec: 5.2,
                    text: "world".into(),
                    original_text: None,
                    source: Some(WordSource::Asr),
                    camera_requested: None,
                    keep_voice: false,
                },
            ],
        });

        let mut history = CommandHistory::new(20);
        let before_smart = doc.clone();
        TimelineEdit::SmartCuts
            .apply(&mut doc, &mut history)
            .unwrap();
        assert!(
            doc.timeline.trim_ranges.len() >= 2,
            "SmartCuts should trim both the silence gap and filler word"
        );
        history.undo(&mut doc);
        assert_eq!(doc, before_smart);

        // Add zoom, speed, audio, and trim; ClearTimeline removes edits while preserving clips & audio.
        crate::ui_state::add_zoom_with_history(&mut history, &mut doc, 1., 3., 2, 0.5, 0.5)
            .unwrap();
        TimelineEdit::Speed(4.)
            .apply(&mut doc, &mut history)
            .unwrap();
        let vo_asset = AxcutAsset {
            id: "sfx_1".into(),
            kind: AssetKind::Audio,
            label: "Sound (0:03)".into(),
            original_path: "sound.wav".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(3.),
            size_bytes: Some(288_044),
            video: None,
            audio: None,
            transcription_failure: None,
            camera_track: None,
        };
        TimelineEdit::ImportAudio(1., Box::new(vo_asset))
            .apply(&mut doc, &mut history)
            .unwrap();
        assert_eq!(doc.audio_tracks.len(), 1);
        assert_eq!(doc.audio_tracks[0].kind, AudioTrackKind::Music);

        let before_clear = doc.clone();
        TimelineEdit::ClearTimeline
            .apply(&mut doc, &mut history)
            .unwrap();
        assert!(doc.zoom_ranges.is_empty());
        assert!(doc.timeline.speed_ranges.is_empty());
        assert!(doc.timeline.trim_ranges.is_empty());
        assert_eq!(doc.timeline.clips.len(), 3, "clips must be preserved");
        assert_eq!(doc.audio_tracks.len(), 1, "audio tracks must be preserved");

        history.undo(&mut doc);
        assert_eq!(doc, before_clear);
    }

    #[test]
    fn layout_edge_resize_slides_shared_boundary_without_gap_and_audio_pill_trims_both_edges() {
        let mut doc = three_clips();
        let mut history = CommandHistory::new(20);

        // 1. Contiguous layout split at 6s -> [0..6] PiP, [6..12] DualFrame.
        TimelineEdit::Layout(6.0, LayoutPreset::DualFrame)
            .apply(&mut doc, &mut history)
            .unwrap();
        let runs = openscreen_core::layout_regions::layout_runs(&doc);
        assert_eq!(runs.len(), 2);
        let pip_id = runs[0].member.id.clone();

        // Drag right edge of PiP left to 4s -> DualFrame MUST slide left to 4s (zero gap!).
        TimelineEdit::Resize(Lane::Layout, pip_id.clone(), SpanBounds { start: 0.0, end: 4.0 })
            .apply(&mut doc, &mut history)
            .unwrap();
        let runs_shrunk = openscreen_core::layout_regions::layout_runs(&doc);
        assert_eq!(runs_shrunk.len(), 2);
        assert!((runs_shrunk[0].end - 4.0).abs() < 1e-3);
        assert!(
            (runs_shrunk[1].start - runs_shrunk[0].end).abs() < 1e-3,
            "adjacent layout segments must share seam with zero gap"
        );

        // Drag right edge of PiP right to 8s -> expands into DualFrame with zero gap!
        TimelineEdit::Resize(Lane::Layout, pip_id, SpanBounds { start: 0.0, end: 8.0 })
            .apply(&mut doc, &mut history)
            .unwrap();
        let runs_expanded = openscreen_core::layout_regions::layout_runs(&doc);
        assert_eq!(runs_expanded.len(), 2);
        assert!((runs_expanded[0].end - 8.0).abs() < 1e-3);
        assert!((runs_expanded[1].start - 8.0).abs() < 1e-3);

        // 2. Audio pill supports both left & right edge trim + body move.
        let asset = AxcutAsset {
            id: "bgm".into(),
            kind: openscreen_core::document::AssetKind::Audio,
            label: "music.wav".into(),
            original_path: "music.wav".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(6.0),
            size_bytes: None,
            video: None,
            audio: None,
            transcription_failure: None,
            camera_track: None,
        };
        TimelineEdit::ImportAudio(2.0, Box::new(asset))
            .apply(&mut doc, &mut history)
            .unwrap();
        let track_id = doc.audio_tracks[0].id.clone();
        assert_eq!((doc.audio_tracks[0].start_ms, doc.audio_tracks[0].end_ms), (2000.0, 8000.0));

        // Right-edge trim: 2..8s -> 2..6s (preserves start_ms & offset_ms = 0).
        TimelineEdit::Resize(
            Lane::AudioTrack,
            track_id.clone(),
            SpanBounds { start: 2.0, end: 6.0 },
        )
        .apply(&mut doc, &mut history)
        .unwrap();
        assert_eq!(
            (
                doc.audio_tracks[0].start_ms,
                doc.audio_tracks[0].end_ms,
                doc.audio_tracks[0].offset_ms
            ),
            (2000.0, 6000.0, 0)
        );

        // Left-edge trim: 2..6s -> 3.5..6s (shifts start_ms AND offset_ms by +1500ms, anchors end_ms).
        TimelineEdit::Resize(
            Lane::AudioTrack,
            track_id,
            SpanBounds { start: 3.5, end: 6.0 },
        )
        .apply(&mut doc, &mut history)
        .unwrap();
        assert_eq!(
            (
                doc.audio_tracks[0].start_ms,
                doc.audio_tracks[0].end_ms,
                doc.audio_tracks[0].offset_ms
            ),
            (3500.0, 6000.0, 1500)
        );
    }
}
