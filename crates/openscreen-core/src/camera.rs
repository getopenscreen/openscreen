//! Source-time replacements on one camera track. The document owns the
//! intervals. Text wrapping, captions and the current playhead never do.
use crate::document::{AxcutCameraTrack, CameraTrackSource};
use serde::{Deserialize, Serialize};
use std::ops::Range;

const EPS: f64 = 1e-6;

/// A composite is in camera time, even when only a few words use it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CameraPassage {
    pub span: Range<f64>,
    pub path: String,
    pub offset_ms: i64,
    /// Asset of the take these lips follow, empty for the recording's own sound.
    /// Older projects never saved it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NarrationCamera {
    // The path already lives on recorded_source_path. Keep its positioning
    // and visibility even if generation has a different resolution or offset.
    pub original_visible: bool,
    pub original_offset_ms: i64,
    pub original_width: Option<u32>,
    pub original_height: Option<u32>,
    pub passages: Vec<CameraPassage>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct CameraView<'a> {
    pub path: &'a str,
    pub offset_ms: i64,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

/// What is left of these spans without this one.
fn without(spans: &[Range<f64>], cut: &Range<f64>) -> Vec<Range<f64>> {
    spans
        .iter()
        .flat_map(|r| [r.start..r.end.min(cut.start), r.start.max(cut.end)..r.end])
        .filter(|r| r.start < r.end)
        .collect()
}

impl AxcutCameraTrack {
    /// Remove the camera from a blank until a lip-sync gives it a face at rest.
    pub fn rest_camera(&mut self, span: Range<f64>) {
        self.exclude_camera(span.clone());
        self.resting_camera.push(span);
    }

    pub fn exclude_camera(&mut self, mut span: Range<f64>) {
        self.resting_camera = without(&self.resting_camera, &span);
        self.excluded_camera.retain(|r| {
            if r.end < span.start || span.end < r.start { return true; }
            span.start = span.start.min(r.start);
            span.end = span.end.max(r.end);
            false
        });
        self.excluded_camera.push(span);
        self.excluded_camera.sort_by(|a,b| a.start.total_cmp(&b.start));
    }

    /// The camera seen at this time. None in a passage that removes it.
    pub fn camera_at(&self, source_sec: f64) -> Option<CameraView<'_>> {
        self.picture_at(source_sec).filter(|_| !self.excluded_camera.iter().any(|r| r.contains(&source_sec)))
    }

    /// The camera file at this time. It goes on under a passage that removes it: there the
    /// layout hides it, with its usual transition.
    pub fn picture_at(&self, source_sec: f64) -> Option<CameraView<'_>> {
        if !self.visible {
            return None;
        }
        let current = CameraView {
            path: &self.source_path,
            offset_ms: self.offset_ms,
            width: self.width,
            height: self.height,
        };
        if self.active_source == CameraTrackSource::Avatar {
            if let Some(layer) = &self.narration_camera {
                if let Some(p) = layer.passages.iter().find(|p| p.span.contains(&source_sec)) {
                    return Some(CameraView {
                        path: &p.path,
                        offset_ms: p.offset_ms,
                        ..current
                    });
                }
                if !layer.original_visible {
                    return None;
                }
                return Some(CameraView {
                    path: self.recorded_path()?,
                    offset_ms: layer.original_offset_ms,
                    width: layer.original_width,
                    height: layer.original_height,
                });
            }
        }
        (!self.source_path.is_empty()).then_some(current)
    }

    /// Older projects have a single generated clip and no individual cues.
    pub fn generated_passages(&self, bounds: Range<f64>) -> Vec<Range<f64>> {
        if self.active_source != CameraTrackSource::Avatar {
            return Vec::new();
        }
        match &self.narration_camera {
            None => vec![bounds],
            Some(layer) => layer
                .passages
                .iter()
                .filter_map(|p| {
                    let r = p.span.start.max(bounds.start)..p.span.end.min(bounds.end);
                    (r.end > r.start + EPS).then_some(r)
                })
                .collect(),
        }
    }

    fn camera_layer(&mut self, bounds: Range<f64>) -> NarrationCamera {
        if self.active_source == CameraTrackSource::Avatar {
            if let Some(layer) = self.narration_camera.take() {
                return layer;
            }
        }
        NarrationCamera {
            original_visible: self.visible && self.recorded_path().is_some(),
            original_offset_ms: self.offset_ms,
            original_width: self.width,
            original_height: self.height,
            passages: self
                .generated_passages(bounds)
                .into_iter()
                .map(|span| CameraPassage {
                    span,
                    path: self.source_path.clone(),
                    offset_ms: self.offset_ms,
                    voice: None,
                })
                .collect(),
        }
    }

    /// Whether the visible face was filmed or synced with this playing take.
    /// None is the sound of the recording itself.
    pub fn follows(&self, source_sec: f64, take: Option<&str>) -> bool {
        if self.active_source == CameraTrackSource::Avatar {
            let Some(layer) = &self.narration_camera else {
                return true;
            };
            if let Some(p) = layer.passages.iter().find(|p| p.span.contains(&source_sec)) {
                return p.voice.is_none() || p.voice.as_deref() == Some(take.unwrap_or_default());
            }
        }
        take.is_none()
    }

    pub fn apply_camera_passages(
        &mut self,
        bounds: Range<f64>,
        replacements: Vec<CameraPassage>,
        width: u32,
        height: u32,
    ) {
        let Some(last) = replacements.last() else {
            return;
        };
        let mut layer = self.camera_layer(bounds);
        let audio = self.active_override_audio_path().map(str::to_owned);
        self.set_avatar_source(last.path.clone(), audio, Some(width), Some(height));
        self.offset_ms = last.offset_ms;
        for p in replacements {
            self.excluded_camera = without(&self.excluded_camera, &p.span);
            self.resting_camera = without(&self.resting_camera, &p.span);
            layer.remove(&p.span);
            layer.passages.push(p);
        }
        layer
            .passages
            .sort_by(|a, b| a.span.start.total_cmp(&b.span.start));
        self.narration_camera = Some(layer);
        self.join_camera();
    }

    /// Move what comes after `at` by `delta`. The picture before it goes on in the new room.
    pub fn stretch(&mut self, at: f64, delta: f64) {
        let after = |t: f64| t >= at - EPS;
        for span in self.excluded_camera.iter_mut().chain(&mut self.resting_camera) {
            span.end += if span.end > at + EPS { delta } else { 0. };
            span.start += if after(span.start) { delta } else { 0. };
        }
        self.excluded_camera.retain(|r| r.end > r.start + EPS);
        self.resting_camera.retain(|r| r.end > r.start + EPS);
        let Some(layer) = &mut self.narration_camera else { return };
        let mut moved = Vec::new();
        for mut p in layer.passages.drain(..) {
            if !after(p.span.start) && p.span.end > at + EPS {
                moved.push(CameraPassage { span: p.span.start..at + delta.max(0.), ..p.clone() });
                p.span.start = at;
            }
            if after(p.span.start) {
                p.span = p.span.start + delta..p.span.end + delta;
                p.offset_ms += (delta * 1000.).round() as i64;
            }
            moved.push(p);
        }
        layer.passages = moved;
        if let Some(last) = layer.passages.last() {
            self.offset_ms = last.offset_ms;
        }
    }

    /// Between a generated passage and the next picture, a hole shorter than a pause is only the
    /// rest of the text it replaced. Return whether there was one.
    pub fn join_camera(&mut self) -> bool {
        let Some(layer) = &self.narration_camera else { return false };
        let before = self.excluded_camera.len();
        self.excluded_camera.retain(|r| {
            r.end - r.start >= crate::narration::PAUSE_SEC - EPS
                || !layer.passages.iter().any(|p| (p.span.end - r.start).abs() < EPS || (r.end - p.span.start).abs() < EPS)
        });
        self.excluded_camera.len() < before
    }

    /// Return false when no camera track remains. Legacy avatar WAVs may
    /// still supply the independent audio even after removing their video.
    pub fn restore_camera_passage(&mut self, bounds: Range<f64>, span: &Range<f64>) -> bool {
        if self.active_source != CameraTrackSource::Avatar {
            return true;
        }
        let mut layer = self.camera_layer(bounds);
        layer.remove(span);
        if let Some(p) = layer.passages.last() {
            self.source_path = p.path.clone();
            self.avatar_source_path = Some(p.path.clone());
            self.offset_ms = p.offset_ms;
        } else if self.active_override_audio_path().is_none() {
            if !self.switch_source(CameraTrackSource::Recorded) {
                return false;
            }
            self.offset_ms = layer.original_offset_ms;
            self.visible = layer.original_visible;
            self.width = layer.original_width;
            self.height = layer.original_height;
            return true;
        }
        self.narration_camera = Some(layer);
        true
    }
}

impl NarrationCamera {
    fn remove(&mut self, window: &Range<f64>) {
        let mut kept = Vec::new();
        for mut p in self.passages.drain(..) {
            if p.span.end <= window.start + EPS || p.span.start >= window.end - EPS {
                kept.push(p);
                continue;
            }
            if p.span.start < window.start - EPS {
                kept.push(CameraPassage {
                    span: p.span.start..window.start,
                    ..p.clone()
                });
            }
            if p.span.end > window.end + EPS {
                p.span.start = window.end;
                kept.push(p);
            }
        }
        self.passages = kept;
    }

    pub fn valid(&self) -> bool {
        let mut end = 0.;
        self.passages.iter().all(|p| {
            let valid = !p.path.trim().is_empty()
                && p.span.start.is_finite()
                && p.span.end.is_finite()
                && p.span.start >= end - EPS
                && p.span.end > p.span.start;
            end = p.span.end;
            valid
        })
    }
}
