//! Inspector facet & Rec-mode control builders extracted from ui_model.rs.

use openscreen_core::document::{
    AnnotationType, ArrowDirection, AxcutAnnotationRegion, BlurShape, BlurType, Rotation3DPreset,
    TextAnimationKind, ZoomFocusMode,
};

use crate::ui_model::*;

/// How the annotation appears and disappears, from the choices its type offers. `row` is the first
/// row of buttons' slot; returns the `y` below the controls.
fn push_annotation_animation(
    controls: &mut Vec<PanelControl>,
    state: &EditorPilotState,
    ann: &AxcutAnnotationRegion,
    row: RectF,
) -> f32 {
    controls.push(PanelControl {
        id: "sel.ann.animHdr".into(),
        rect: RectF { height: 18.0, ..row },
        kind: PanelControlKind::SectionHeader,
        label: state.tr("settings.annotation.animation", "Animation").to_string(),
        value_label: String::new(),
        active: false,
        slider_frac: 0.0,
        swatch_colors: None,
        visual: ControlVisual::Default,
        action: InspectorControlAction::None,
    });
    let y = row.y + 22.0;
    let choices = TextAnimationKind::choices(ann.kind);
    let current = ann.style.animation_for(ann.kind);
    let width = (row.width - 12.0) / 4.0;
    for (idx, &anim) in choices.iter().enumerate() {
        let (key, label, fallback) = match anim {
            TextAnimationKind::None => ("none", "settings.textAnimation.none", "None"),
            TextAnimationKind::Fade => ("fade", "settings.textAnimation.fade", "Fade"),
            TextAnimationKind::Rise => ("rise", "settings.textAnimation.rise", "Rise"),
            TextAnimationKind::Pop => ("pop", "settings.textAnimation.pop", "Pop"),
            TextAnimationKind::SlideLeft => ("slide", "settings.textAnimation.slideLeft", "Slide"),
            TextAnimationKind::Typewriter => {
                ("typewriter", "settings.textAnimation.typewriter", "Typewriter")
            }
            TextAnimationKind::Pulse => ("pulse", "settings.textAnimation.pulse", "Pulse"),
        };
        controls.push(PanelControl {
            id: format!("sel.ann.anim.{key}"),
            rect: RectF {
                x: row.x + (idx % 4) as f32 * (width + 4.0),
                y: y + (idx / 4) as f32 * (row.height + 4.0),
                width,
                height: row.height,
            },
            kind: PanelControlKind::PillButton,
            label: state.tr(label, fallback).to_string(),
            value_label: String::new(),
            active: current == anim,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::Default,
            action: InspectorControlAction::SetAnnotationTextAnimation(anim),
        });
    }
    y + choices.len().div_ceil(4) as f32 * (row.height + 4.0) + 8.0
}

/// A "Custom color" row for the selected annotation: its label, and a swatch that opens the colour
/// picker. Returns the `y` under it.
fn push_custom_color(
    controls: &mut Vec<PanelControl>,
    state: &EditorPilotState,
    id: &str,
    target: ColorPickerTarget,
    is_preset: bool,
    row: RectF,
) -> f32 {
    const SWATCH_W: f32 = 44.0;
    let label = state.tr("settings.background.customColor", "Custom color").to_string();
    let color = state
        .annotation_color(target)
        .and_then(|hex| parse_hex_u32(&hex))
        .unwrap_or(0x10b981);
    let picker_open = state.color_picker.as_ref().is_some_and(|cp| cp.target == target);
    controls.push(PanelControl {
        id: format!("{id}.lbl"),
        rect: RectF {
            x: row.x,
            y: row.y + 5.0,
            width: (row.width - SWATCH_W - 10.0).max(60.0),
            height: 18.0,
        },
        kind: PanelControlKind::SectionHeader,
        label: label.clone(),
        value_label: String::new(),
        active: false,
        slider_frac: 0.0,
        swatch_colors: None,
        visual: ControlVisual::Default,
        action: InspectorControlAction::None,
    });
    controls.push(PanelControl {
        id: id.into(),
        rect: RectF {
            x: row.x + row.width - SWATCH_W,
            y: row.y,
            width: SWATCH_W,
            height: row.height,
        },
        kind: PanelControlKind::Swatch,
        label,
        value_label: String::new(),
        active: picker_open || !is_preset,
        slider_frac: 0.0,
        swatch_colors: Some([color, color]),
        visual: ControlVisual::SolidSwatch(color),
        action: InspectorControlAction::OpenColorPicker(target),
    });
    row.y + row.height + 10.0
}

/// Proportional glyph width estimator for 13px UI prose typography (`#230` Fix 3.10).
pub(crate) fn estimate_prose_word_width(text: &str, editing: bool, max_w: f32) -> f32 {
    let sum: f32 = text.chars().map(crate::ui_model::prose_char_advance).sum();
    if editing {
        crate::ui_model::safe_clamp_size(sum + 18.0, 34.0, max_w)
    } else {
        crate::ui_model::safe_clamp_size(sum + 5.0, 12.0, max_w)
    }
}

/// Proportional width estimator for airy flowing `InlineInsertDraft` segments (Round 19).
pub(crate) fn estimate_inline_draft_width(text: &str, max_w: f32) -> f32 {
    let sum: f32 = text.chars().map(crate::ui_model::prose_char_advance).sum();
    crate::ui_model::safe_clamp_size(sum + 10.0, 16.0, max_w)
}

pub(crate) fn estimate_wrapped_notice_height(text: &str, width_px: f32, font_px: f32) -> f32 {
    let inner_w = (width_px - 22.0).max(80.0);
    let max_cols = (inner_w / (font_px * 0.54)).max(16.0);
    let mut lines = 0.0_f32;
    for para in text.split('\n') {
        let mut cur = 0.0_f32;
        let mut para_lines = 1.0_f32;
        for word in para.split_whitespace() {
            let wlen = word.chars().count() as f32;
            if cur > 0.0 && cur + 1.0 + wlen > max_cols {
                para_lines += 1.0;
                cur = wlen;
            } else if cur > 0.0 {
                cur += 1.0 + wlen;
            } else {
                cur = wlen;
            }
            while cur > max_cols {
                para_lines += 1.0;
                cur -= max_cols;
            }
        }
        lines += para_lines;
    }
    let lines = lines.clamp(1.0, 6.0);
    // Snug vertical padding (~12–14 px total margin, zero clipping & zero empty void — `#314`)
    (lines * (font_px * 1.40) + 16.0).clamp(34.0, 126.0)
}

/// Compute multi-line wrapped height (`>= 28.0` so `win_gpu.rs` renders muted wrapped 11.5px text
/// instead of clipped single-line header text) for Inspector helper hints across EN/FR/FA widths.
fn estimate_wrapped_hint_height(text: &str, width: f32, font_px: f32) -> f32 {
    let usable_w = width.max(80.0);
    let avg_char_w = (font_px * 0.58).max(5.5);
    let max_cols = (usable_w / avg_char_w).max(12.0);
    let mut lines = 0.0_f32;
    for para in text.split('\n') {
        let mut cur = 0.0_f32;
        let mut para_lines = 1.0_f32;
        for word in para.split_whitespace() {
            let wlen = word.chars().count() as f32;
            if cur > 0.0 && cur + 1.0 + wlen > max_cols {
                para_lines += 1.0;
                cur = wlen;
            } else if cur > 0.0 {
                cur += 1.0 + wlen;
            } else {
                cur = wlen;
            }
            while cur > max_cols {
                para_lines += 1.0;
                cur -= max_cols;
            }
        }
        lines += para_lines;
    }
    let lines = lines.clamp(1.0, 5.0);
    // Keep >= 30.0 so `win_gpu.rs` enters the wrapped muted-hint branch (`height >= 28.0`).
    (lines * (font_px * 1.48) + 6.0).clamp(32.0, 96.0)
}

/// Clean, human-readable, never-clipped error / actionable warning banner above the transcript prose (`#295`).
/// Routine success messages are NEVER shown here (transient status bar + inline purple text suffice).
fn push_inline_transcript_banner(
    msg: &str,
    is_error: bool,
    ix: f32,
    iw: f32,
    y: &mut f32,
    controls: &mut Vec<PanelControl>,
) {
    let show_settings_actions = is_error
        || msg.contains("AI Settings")
        || msg.contains("fal.ai key")
        || msg.contains("billing")
        || msg.contains("HTTP ")
        || msg.contains("skipped")
        || msg.contains("fallback");
    if !show_settings_actions {
        return;
    }
    let notice_h = estimate_wrapped_notice_height(msg, iw, 11.5);
    controls.push(PanelControl {
        id: "tr.inlineErr.box".into(),
        rect: RectF {
            x: ix,
            y: *y,
            width: iw,
            height: notice_h,
        },
        kind: PanelControlKind::SectionHeader,
        label: msg.to_owned(),
        value_label: String::new(),
        active: is_error,
        slider_frac: 0.0,
        swatch_colors: None,
        visual: ControlVisual::DashedNotice,
        action: InspectorControlAction::None,
    });
    *y += notice_h + 6.0;

    let dismiss_w = 28.0_f32;
    let gap = 5.0_f32;
    let avail = (iw - dismiss_w - gap * 2.0).max(160.0);
    let settings_w = (avail * 0.54).round().max(90.0);
    let guide_w = (avail - settings_w).max(70.0);
    controls.push(PanelControl {
        id: "tr.inlineErr.settings".into(),
        rect: RectF {
            x: ix,
            y: *y,
            width: settings_w,
            height: 24.0,
        },
        kind: PanelControlKind::PillButton,
        label: "AI Settings".into(),
        value_label: String::new(),
        active: false,
        slider_frac: 0.0,
        swatch_colors: None,
        visual: ControlVisual::Default,
        action: InspectorControlAction::OpenVoiceSettings,
    });
    controls.push(PanelControl {
        id: "tr.inlineErr.guide".into(),
        rect: RectF {
            x: ix + settings_w + gap,
            y: *y,
            width: guide_w,
            height: 24.0,
        },
        kind: PanelControlKind::PillButton,
        label: "fal.ai Docs ↗".into(),
        value_label: String::new(),
        active: false,
        slider_frac: 0.0,
        swatch_colors: None,
        visual: ControlVisual::Default,
        action: InspectorControlAction::OpenExternalUrl("https://fal.ai/dashboard/keys"),
    });
    controls.push(PanelControl {
        id: "tr.inlineErr.dismiss".into(),
        rect: RectF {
            x: ix + settings_w + gap + guide_w + gap,
            y: *y,
            width: dismiss_w,
            height: 24.0,
        },
        kind: PanelControlKind::PillButton,
        label: "×".into(),
        value_label: String::new(),
        active: false,
        slider_frac: 0.0,
        swatch_colors: None,
        visual: ControlVisual::Default,
        action: InspectorControlAction::DismissTranscriptInsertBanner,
    });
    *y += 30.0;
}

/// Split an inline Descript draft string into wrapped prose line segments starting at the
/// current flow `(cx, cy)` so subsequent transcript words reflow naturally right after it.
/// Returns `(segment_text, pill_width, starts_on_new_line, char_start, char_end)` mapping 1-to-1
/// to exact UTF-8 character offsets in `text`.
pub(crate) fn wrap_inline_draft_segments(
    text: &str,
    first_avail: f32,
    full_w: f32,
) -> Vec<(String, f32, bool, usize, usize)> {
    if text.is_empty() {
        let ph = "Type to insert…";
        let pw = estimate_inline_draft_width(ph, full_w).min(full_w);
        let new_line = first_avail < pw && first_avail < full_w - 2.0;
        return vec![(ph.to_owned(), pw, new_line, 0, 0)];
    }

    // Tokenize keeping trailing spaces attached to each word so spaces remain visible while typing.
    let mut tokens: Vec<String> = Vec::new();
    let mut cur = String::new();
    for ch in text.chars() {
        cur.push(ch);
        if ch == ' ' {
            tokens.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }

    let mut out: Vec<(String, f32, bool, usize, usize)> = Vec::new();
    let mut line = String::new();
    let mut cur_avail = first_avail.max(44.0);
    let mut need_nl = false;
    let mut char_cursor = 0usize;

    let push_seg = |out: &mut Vec<(String, f32, bool, usize, usize)>,
                    char_cursor: &mut usize,
                    seg: String,
                    nl: bool| {
        let seg_chars = seg.chars().count();
        let cs = *char_cursor;
        let ce = cs + seg_chars;
        let lw = estimate_inline_draft_width(&seg, full_w).min(full_w);
        out.push((seg, lw, nl, cs, ce));
        *char_cursor = ce;
    };

    for tok in tokens {
        let candidate = if line.is_empty() {
            tok.clone()
        } else {
            format!("{line}{tok}")
        };
        let cw = estimate_inline_draft_width(&candidate, full_w);
        if cw <= cur_avail {
            line = candidate;
            continue;
        }
        if !line.is_empty() {
            let finished = std::mem::take(&mut line);
            push_seg(&mut out, &mut char_cursor, finished, need_nl);
            need_nl = true;
            cur_avail = full_w;
        } else if cur_avail < full_w - 2.0 {
            need_nl = true;
            cur_avail = full_w;
        }
        if estimate_inline_draft_width(&tok, full_w) <= full_w - 2.0 {
            line = tok;
        } else {
            let mut chunk = String::new();
            for ch in tok.chars() {
                let mut next = chunk.clone();
                next.push(ch);
                if estimate_inline_draft_width(&next, full_w) > full_w - 2.0 && !chunk.is_empty() {
                    let finished = std::mem::take(&mut chunk);
                    push_seg(&mut out, &mut char_cursor, finished, need_nl);
                    need_nl = true;
                }
                chunk.push(ch);
            }
            line = chunk;
        }
    }
    if !line.is_empty() {
        push_seg(&mut out, &mut char_cursor, line, need_nl);
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn push_inline_draft_flow(
    state: &EditorPilotState,
    draft_text: &str,
    editing_existing: bool,
    existing_clip_id: Option<&str>,
    ix: f32,
    iw: f32,
    line_h: f32,
    cx: &mut f32,
    cy: &mut f32,
    controls: &mut Vec<PanelControl>,
) {
    if state.transcript_insert_busy {
        let lower = state.transcript_insert_status.to_ascii_lowercase();
        let busy_lbl = if lower.contains("clon") {
            "✨ Cloning voice…"
        } else if lower.contains("avatar")
            || lower.contains("lip-sync")
            || lower.contains("webcam")
        {
            "✨ Animating webcam…"
        } else {
            "✨ Generating…"
        };
        let max_bw = (iw - 28.0).max(80.0);
        // Reserve extra width for the wide `✨` emoji + SemiBold glyph advance so `…` never clips.
        let bw = (estimate_inline_draft_width(busy_lbl, max_bw) + 24.0).min(max_bw);
        if *cx > ix + 1.0 && *cx + bw + 26.0 > ix + iw {
            *cx = ix;
            *cy += line_h;
        }
        controls.push(PanelControl {
            id: "tr.inline.busy".into(),
            rect: RectF {
                x: *cx,
                y: *cy,
                width: bw,
                height: 24.0,
            },
            kind: PanelControlKind::WordChip,
            label: busy_lbl.into(),
            value_label: String::new(),
            active: true,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::InlineInsertDraft {
                is_first: true,
                is_last: true,
                is_placeholder: false,
                busy: true,
                editing_existing,
                char_start: 0,
                char_end: 0,
            },
            action: InspectorControlAction::None,
        });
        *cx += bw + 4.0;
        controls.push(PanelControl {
            id: "tr.inline.cancel".into(),
            rect: RectF {
                x: *cx,
                y: *cy + 1.0,
                width: 22.0,
                height: 22.0,
            },
            kind: PanelControlKind::PillButton,
            label: "×".into(),
            value_label: String::new(),
            active: false,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::Default,
            action: InspectorControlAction::CancelTranscriptInsert,
        });
        *cx += 22.0 + 5.5;
        return;
    }

    let is_placeholder = draft_text.is_empty();
    let is_focused = if editing_existing {
        state.focused_input == Some(InputFocusTarget::InsertedClipEditText)
    } else {
        state.focused_input == Some(InputFocusTarget::TranscriptInsertText)
    };
    let focus_target = if editing_existing {
        InputFocusTarget::InsertedClipEditText
    } else {
        InputFocusTarget::TranscriptInsertText
    };
    let first_avail = (ix + iw - *cx).max(40.0);
    let segs = wrap_inline_draft_segments(draft_text, first_avail, iw);
    let total_segs = segs.len();
    for (si, (seg_txt, seg_w, nl, char_start, char_end)) in segs.into_iter().enumerate() {
        if (nl && *cx > ix + 1.0) || si > 0 {
            *cx = ix;
            *cy += line_h;
        }
        let id = if si == 0 {
            if editing_existing {
                "tr.inline.editDraft".to_owned()
            } else {
                "tr.inline.draft".to_owned()
            }
        } else if editing_existing {
            format!("tr.inline.editDraft.{si}")
        } else {
            format!("tr.inline.draft.{si}")
        };
        controls.push(PanelControl {
            id,
            rect: RectF {
                x: *cx,
                y: *cy,
                width: seg_w,
                height: 24.0,
            },
            kind: PanelControlKind::WordChip,
            label: seg_txt,
            value_label: String::new(),
            active: is_focused,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::InlineInsertDraft {
                is_first: si == 0,
                is_last: si + 1 == total_segs,
                is_placeholder,
                busy: false,
                editing_existing,
                char_start,
                char_end,
            },
            action: InspectorControlAction::FocusSettingsField(focus_target),
        });
        *cx += seg_w + 4.0;
    }

    // Compact inline commit (`↵`), cancel (`×`), and (for existing insertions) delete (`🗑`) pills
    // right after the last segment inside the prose flow.
    let show_delete = editing_existing && existing_clip_id.is_some();
    let tail_w = if show_delete { 72.0 } else { 47.0 };
    if *cx > ix + 1.0 && *cx + tail_w > ix + iw {
        *cx = ix;
        *cy += line_h;
    }
    let commit_action = if editing_existing {
        existing_clip_id
            .map(|cid| InspectorControlAction::RegenerateInsertedSpeechClip(cid.to_owned()))
            .unwrap_or(InspectorControlAction::None)
    } else {
        InspectorControlAction::SubmitTranscriptInsert
    };
    let cancel_action = if editing_existing {
        InspectorControlAction::CloseInsertedSpeechInspector
    } else {
        InspectorControlAction::CloseTranscriptInsertCard
    };
    controls.push(PanelControl {
        id: "tr.inline.commit".into(),
        rect: RectF {
            x: *cx,
            y: *cy + 1.0,
            width: 22.0,
            height: 22.0,
        },
        kind: PanelControlKind::ActionButton,
        label: "↵".into(),
        value_label: String::new(),
        active: !draft_text.trim().is_empty(),
        slider_frac: 0.0,
        swatch_colors: None,
        visual: ControlVisual::Default,
        action: if draft_text.trim().is_empty() {
            InspectorControlAction::None
        } else {
            commit_action
        },
    });
    *cx += 25.0;
    controls.push(PanelControl {
        id: "tr.inline.cancel".into(),
        rect: RectF {
            x: *cx,
            y: *cy + 1.0,
            width: 22.0,
            height: 22.0,
        },
        kind: PanelControlKind::PillButton,
        label: "×".into(),
        value_label: String::new(),
        active: false,
        slider_frac: 0.0,
        swatch_colors: None,
        visual: ControlVisual::Default,
        action: cancel_action,
    });
    if let Some(cid) = existing_clip_id.filter(|_| editing_existing) {
        *cx += 25.0;
        controls.push(PanelControl {
            id: "tr.inline.delete".into(),
            rect: RectF {
                x: *cx,
                y: *cy + 1.0,
                width: 22.0,
                height: 22.0,
            },
            kind: PanelControlKind::ActionButton,
            label: String::new(),
            value_label: String::new(),
            active: false,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::DangerOutline,
            action: InspectorControlAction::DeleteInsertedSpeechClip(cid.to_owned()),
        });
    }
    *cx += 27.5;
}

pub(crate) fn push_transcript_status(
    state: &EditorPilotState,
    ix: f32,
    iw: f32,
    mut y: f32,
    controls: &mut Vec<PanelControl>,
) -> f32 {
    // Live STT progress & Cancel bar (`STT-7`)
    if state.stt_phase != SttPhase::Idle {
        let stt_lbl = if state.stt_progress_label.is_empty() {
            match state.stt_phase {
                SttPhase::Downloading => "Downloading Whisper model…".to_string(),
                SttPhase::Starting => "Starting Whisper…".to_string(),
                SttPhase::Transcribing => "Transcribing…".to_string(),
                SttPhase::Error => state.stt_status.clone(),
                SttPhase::Idle => String::new(),
            }
        } else {
            state.stt_progress_label.clone()
        };
        let pct_lbl = if state.stt_phase == SttPhase::Error {
            String::new()
        } else if !state.stt_backend_label.is_empty() {
            format!("{:.0}% · {}", state.stt_progress_pct.clamp(0.0, 100.0), state.stt_backend_label)
        } else {
            format!("{:.0}%", state.stt_progress_pct.clamp(0.0, 100.0))
        };
        controls.push(PanelControl {
            id: "tr.stt.progress".into(),
            rect: RectF { x: ix, y, width: iw, height: 20.0 },
            kind: PanelControlKind::SectionHeader,
            label: stt_lbl,
            value_label: pct_lbl,
            active: state.stt_phase != SttPhase::Error,
            slider_frac: (state.stt_progress_pct / 100.0).clamp(0.0, 1.0),
            swatch_colors: None,
            visual: ControlVisual::InlineSectionHeader,
            action: InspectorControlAction::None,
        });
        y += 24.0;
        if state.stt_phase != SttPhase::Error {
            controls.push(PanelControl {
                id: "tr.stt.cancel".into(),
                rect: RectF { x: ix, y, width: iw, height: 28.0 },
                kind: PanelControlKind::ActionButton,
                label: state.tr("common.actions.cancel", "Cancel").to_string(),
                value_label: String::new(),
                active: true,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::DangerOutline,
                action: InspectorControlAction::CancelSttTranscription,
            });
            y += 36.0;
        } else {
            y += 6.0;
        }
    }

    // Clean, human-readable, never-clipped error / actionable warning banner only.
    // All inserted-speech editing, progress badges, and deletion live directly in prose.
    if let Some(err) = state.transcript_insert_error.as_deref() {
        push_inline_transcript_banner(err, true, ix, iw, &mut y, controls);
    } else if let Some(notice) = state.transcript_insert_notice.as_deref() {
        push_inline_transcript_banner(notice, false, ix, iw, &mut y, controls);
    }

    y
}

/// The volumes of the selected clip, above those of the whole video.
fn push_clip_volumes(
    state: &EditorPilotState,
    ix: f32,
    iw: f32,
    mut y: f32,
    controls: &mut Vec<PanelControl>,
) -> f32 {
    use openscreen_core::{clip_sound::Curve, level_lane::{clip_volumes, MAX_DB, MIN_DB}};
    let volumes = state.selected_id.as_deref().filter(|_| state.clip_sound_panel())
        .map(|id| clip_volumes(&state.doc, id)).unwrap_or_default();
    if volumes.is_empty() {
        return y;
    }
    let mut row = |id: String, height: f32, kind, label: String, value_label: String, active, slider_frac, visual, action| {
        controls.push(PanelControl {
            id,
            rect: RectF { x: ix, y, width: iw, height },
            kind,
            label,
            value_label,
            active,
            slider_frac,
            swatch_colors: None,
            visual,
            action,
        });
        y += height + 6.0;
    };
    row(
        "aud.clip".into(), 18.0, PanelControlKind::SectionHeader,
        state.tr("settings.audio.selectedClip", "Selected clip").to_string(), String::new(),
        false, 0.0, ControlVisual::Default, InspectorControlAction::None,
    );
    for volume in volumes {
        let (id, name) = match (volume.curve, volume.apart) {
            (Curve::Others, _) => ("others", state.tr("settings.audio.systemSound", "System sound")),
            (Curve::Voice, true) => ("voice", state.tr("settings.audio.voice", "Voice")),
            (Curve::Voice, false) => ("voice", state.tr("settings.audio.clipSound", "Clip sound")),
        };
        let gain = volume.gain_db as f32;
        let value = if gain.abs() < 0.05 { "0.0 dB".to_string() } else { format!("{gain:+.1} dB") };
        let frac = ((volume.gain_db - MIN_DB) / (MAX_DB - MIN_DB)).clamp(0.0, 1.0) as f32;
        row(
            format!("aud.clip.{id}"), 38.0, PanelControlKind::Slider, name.to_string(), value,
            false, frac, ControlVisual::Default, InspectorControlAction::SetClipGainDb(volume.curve, gain),
        );
        row(
            format!("aud.clip.{id}.mute"), 28.0, PanelControlKind::ToggleRow,
            state.tr("settings.audioTrack.mute", "Mute").to_string(),
            if volume.muted { state.tr("editor.rec.on", "On") } else { state.tr("editor.rec.off", "Off") }.to_string(),
            volume.muted, 0.0, ControlVisual::Default, InspectorControlAction::ToggleClipMute(volume.curve),
        );
    }
    row(
        "aud.clip.div".into(), 1.0, PanelControlKind::SectionHeader, String::new(), String::new(),
        false, 0.0, ControlVisual::DividerLine, InspectorControlAction::None,
    );
    y + 8.0
}

pub(crate) fn build_inspector_controls(
    state: &EditorPilotState,
    panel: RectF,
    body_rect: RectF,
) -> (Vec<PanelControl>, f32) {
    if state.narration_panel() {
        return crate::narration_view::controls(state, body_rect);
    }
    let mut controls = Vec::new();
    let ix = panel.x + 14.0;
    let iw = (panel.width - 28.0).max(160.0);
    let start_y = body_rect.y + 4.0;
    let mut y = start_y;

    if let Some(sel_id) = state.selected_id.as_deref().filter(|_| !state.clip_sound_panel()) {
        // Contextual SelectionPane (`17_selection_zoom.png` — exact Legacy x=[1056..1306], y_top=155)
        let ix = panel.x + 20.0;
        let iw = (panel.width - 54.0).max(160.0);
        let layout_runs = openscreen_core::layout_regions::layout_runs(&state.doc);
        let sel_layout = layout_runs
            .iter()
            .enumerate()
            .find(|(_, r)| r.ids.iter().any(|x| x == sel_id));
        let sel_shader_range = state
            .doc
            .shader_effect_ranges
            .as_ref()
            .and_then(|rs| rs.iter().find(|r| r.id == sel_id));
        if let Some(range) = sel_shader_range {
            use openscreen_core::document::{
                ShaderEffectParam, ShaderEffectTarget, ShaderEffectValue,
            };
            y = body_rect.y + 18.0;
            let fx_def = state
                .doc
                .shader_effects
                .as_ref()
                .and_then(|defs| defs.iter().find(|d| d.id == range.effect_id));
            let fx_name = fx_def
                .map(|d| d.name.as_str())
                .unwrap_or(range.effect_id.as_str());
            controls.push(PanelControl {
                id: "sel.shader.name".into(),
                rect: RectF { x: ix, y, width: iw, height: 22.0 },
                kind: PanelControlKind::SectionHeader,
                label: fx_name.to_string(),
                value_label: format!(
                    "{} – {}",
                    format_timecode(range.start_ms / 1000.0),
                    format_timecode(range.end_ms / 1000.0),
                ),
                active: true,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::InlineSectionHeader,
                action: InspectorControlAction::None,
            });
            y += 28.0;
            if let Some(def) = fx_def {
                for (pi, param) in def.params.iter().enumerate() {
                    match param {
                        ShaderEffectParam::Number {
                            name,
                            label,
                            default,
                            min,
                            max,
                        } => {
                            let cur = match range.values.get(name) {
                                Some(ShaderEffectValue::Number(v)) => *v,
                                _ => *default,
                            };
                            let span = (max - min).max(1e-6);
                            let frac = ((cur - min) / span).clamp(0.0, 1.0) as f32;
                            let disp_lbl = if label.is_empty() { name } else { label };
                            controls.push(PanelControl {
                                id: format!("sel.shader.param.{pi}"),
                                rect: RectF { x: ix, y, width: iw, height: 42.0 },
                                kind: PanelControlKind::Slider,
                                label: disp_lbl.to_string(),
                                value_label: format!("{cur:.2}"),
                                active: false,
                                slider_frac: frac,
                                swatch_colors: None,
                                visual: ControlVisual::Default,
                                action: InspectorControlAction::SetShaderEffectParamNumber {
                                    range_id: range.id.clone(),
                                    name: name.clone(),
                                    value: cur,
                                },
                            });
                            y += 50.0;
                        }
                        ShaderEffectParam::Toggle {
                            name,
                            label,
                            default,
                        } => {
                            let cur = match range.values.get(name) {
                                Some(ShaderEffectValue::Toggle(b)) => *b,
                                _ => *default,
                            };
                            let disp_lbl = if label.is_empty() { name } else { label };
                            controls.push(PanelControl {
                                id: format!("sel.shader.param.{pi}"),
                                rect: RectF { x: ix, y, width: iw, height: 32.0 },
                                kind: PanelControlKind::ToggleRow,
                                label: disp_lbl.to_string(),
                                value_label: if cur { "On" } else { "Off" }.into(),
                                active: cur,
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::Default,
                                action: InspectorControlAction::ToggleShaderEffectParamBool {
                                    range_id: range.id.clone(),
                                    name: name.clone(),
                                },
                            });
                            y += 38.0;
                        }
                        ShaderEffectParam::Color {
                            name,
                            label,
                            default,
                        } => {
                            let cur = match range.values.get(name) {
                                Some(ShaderEffectValue::Color(hex)) => hex.as_str(),
                                _ => default.as_str(),
                            };
                            let disp_lbl = if label.is_empty() { name } else { label };
                            controls.push(PanelControl {
                                id: format!("sel.shader.param.{pi}.hdr"),
                                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                                kind: PanelControlKind::SectionHeader,
                                label: disp_lbl.to_string(),
                                value_label: cur.to_string(),
                                active: false,
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::Default,
                                action: InspectorControlAction::None,
                            });
                            y += 22.0;
                            let sw_gap = 5.0_f32;
                            let sw_w = ((iw - sw_gap * 7.0) / 8.0).max(16.0);
                            for (si, &hex_str) in openscreen_app::catalogs::ANNOTATION_COLOR_PRESETS
                                .iter()
                                .take(8)
                                .enumerate()
                            {
                                let rgb = parse_hex_u32(hex_str).unwrap_or(0xffffff);
                                controls.push(PanelControl {
                                    id: format!("sel.shader.param.{pi}.c.{si}"),
                                    rect: RectF {
                                        x: ix + (si as f32) * (sw_w + sw_gap),
                                        y,
                                        width: sw_w,
                                        height: 22.0,
                                    },
                                    kind: PanelControlKind::Swatch,
                                    label: hex_str.to_string(),
                                    value_label: String::new(),
                                    active: cur.eq_ignore_ascii_case(hex_str),
                                    slider_frac: 0.0,
                                    swatch_colors: Some([rgb, rgb]),
                                    visual: ControlVisual::SolidSwatch(rgb),
                                    action: InspectorControlAction::SetShaderEffectParamColor {
                                        range_id: range.id.clone(),
                                        name: name.clone(),
                                        hex: hex_str.to_string(),
                                    },
                                });
                            }
                            y += 30.0;
                        }
                        ShaderEffectParam::Point { name, label, .. } => {
                            let disp_lbl = if label.is_empty() { name } else { label };
                            controls.push(PanelControl {
                                id: format!("sel.shader.param.{pi}"),
                                rect: RectF { x: ix, y, width: iw, height: 20.0 },
                                kind: PanelControlKind::SectionHeader,
                                label: disp_lbl.to_string(),
                                value_label: "point".into(),
                                active: false,
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::Default,
                                action: InspectorControlAction::None,
                            });
                            y += 24.0;
                        }
                    }
                }
            }
            controls.push(PanelControl {
                id: "sel.shader.targetHdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr_bi("settings.shader.target", "Target", "Cible").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 22.0;
            let tw = (iw - 10.0) / 3.0;
            for (ti, (tgt, lbl)) in [
                (ShaderEffectTarget::Image, "Image"),
                (ShaderEffectTarget::Text, "Text"),
                (ShaderEffectTarget::Both, "Both"),
            ]
            .iter()
            .enumerate()
            {
                controls.push(PanelControl {
                    id: format!("sel.shader.target.{lbl}"),
                    rect: RectF {
                        x: ix + (ti as f32) * (tw + 5.0),
                        y,
                        width: tw,
                        height: 28.0,
                    },
                    kind: PanelControlKind::PillButton,
                    label: (*lbl).to_string(),
                    value_label: String::new(),
                    active: range.target == *tgt,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::SetShaderEffectTarget {
                        range_id: range.id.clone(),
                        target: *tgt,
                    },
                });
            }
            y += 40.0;
            controls.push(PanelControl {
                id: "sel.shader.delete".into(),
                rect: RectF { x: ix, y, width: iw, height: 34.0 },
                kind: PanelControlKind::ActionButton,
                label: state.tr("common.actions.delete", "Delete").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::DangerOutline,
                action: InspectorControlAction::DeleteSelectedRegion,
            });
            y += 42.0;
            return (controls, (y - body_rect.y + 12.0).max(body_rect.height));
        }
            if let Some((seg_idx, run)) = sel_layout {
            use openscreen_core::document::LayoutPreset;
            use openscreen_core::layout_regions::{effective_pip_anchor, LayoutTile, LAYOUT_TILES};
            y = body_rect.y + 18.0;
            let cur_preset = core_to_cam_preset(run.member.preset);
            let cur_anchor = effective_pip_anchor(&state.doc, &run.member);
            let cur_tile = LayoutTile::from_preset_and_anchor(run.member.preset, cur_anchor);
            let has_cam = openscreen_core::layout_regions::span_has_camera(
                &state.doc,
                run.start,
                run.end,
            );
            controls.push(PanelControl {
                id: "sel.layout.range".into(),
                rect: RectF {
                    x: ix,
                    y,
                    width: iw,
                    height: 18.0,
                },
                kind: PanelControlKind::SectionHeader,
                label: format_layout_from_until(state, run.start, run.end),
                value_label: layout_choice_display_name(state, cur_preset, cur_anchor),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::InlineSectionHeader,
                action: InspectorControlAction::None,
            });
            y += 26.0;
            let tile_gap = 6.0_f32;
            let tile_w = (iw - tile_gap * 3.0) / 4.0;
            let tile_h = 44.0_f32;
            let seg_id = run.ids[0].clone();
            for (idx, tile) in LAYOUT_TILES.iter().enumerate() {
                let col = (idx % 4) as f32;
                let row = (idx / 4) as f32;
                let unavailable = !has_cam && tile.preset() != LayoutPreset::NoWebcam;
                controls.push(PanelControl {
                    id: format!("sel.layout.preset.{idx}"),
                    rect: RectF {
                        x: ix + col * (tile_w + tile_gap),
                        y: y + row * (tile_h + tile_gap),
                        width: tile_w,
                        height: tile_h,
                    },
                    kind: PanelControlKind::LayoutPresetTile,
                    label: layout_tile_short_label(state, *tile),
                    value_label: String::new(),
                    active: cur_tile == Some(*tile),
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: if unavailable {
                        ControlVisual::LayoutTileDisabled(*tile)
                    } else {
                        ControlVisual::LayoutTile(*tile)
                    },
                    action: if unavailable {
                        InspectorControlAction::None
                    } else {
                        InspectorControlAction::SetLayoutSegmentTile {
                            segment_id: seg_id.clone(),
                            tile: *tile,
                        }
                    },
                });
            }
            y += tile_h * 2.0 + tile_gap + 14.0;
            if !has_cam && cur_preset != CamLayoutPreset::NoWebcam {
                controls.push(PanelControl {
                    id: "sel.layout.noCam".into(),
                    rect: RectF {
                        x: ix,
                        y,
                        width: iw,
                        height: 28.0,
                    },
                    kind: PanelControlKind::SectionHeader,
                    label: state
                        .tr_bi(
                            "timeline.layouts.noCamera",
                            "No webcam on this footage; screen only is shown.",
                            "Pas de webcam sur cette vidéo ; l'écran seul est affiché.",
                        )
                        .to_string(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::None,
                });
                y += 32.0;
            }
            if seg_idx > 0 && layout_runs.len() > 1 {
                controls.push(PanelControl {
                    id: "sel.layout.remove".into(),
                    rect: RectF {
                        x: ix,
                        y,
                        width: iw,
                        height: 32.0,
                    },
                    kind: PanelControlKind::ActionButton,
                    label: state
                        .tr_bi(
                            "timeline.layouts.removeChange",
                            "Remove this change",
                            "Supprimer ce changement",
                        )
                        .to_string(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::DangerOutline,
                    action: InspectorControlAction::RemoveLayoutChange(seg_id),
                });
                y += 40.0;
            }
            return (controls, (y - start_y + 12.0).max(160.0));
        }

        let is_zoom = state.doc.zoom_ranges.iter().any(|z| z.id == sel_id);
        let is_speed = sel_id.starts_with("speed_");
        let is_clip = state.doc.timeline.clips.iter().any(|c| c.id == sel_id);
        let sel_trim = crate::pill_ops::lookup(&state.doc, sel_id, crate::ui_model::TimelinePillKind::Trim);
        let sel_audio = state.doc.audio_tracks.iter().find(|a| a.id == sel_id);
        let sel_annotation = state.doc.annotations.iter().find(|a| a.id == sel_id);
        y = if sel_audio.is_some() {
            body_rect.y + 10.0
        } else {
            body_rect.y + 21.0
        };

        let format_range = |start_ms: f64, end_ms: f64| -> String {
            let s = (start_ms / 1000.0).max(0.0);
            let e = (end_ms / 1000.0).max(s);
            format!(
                "{} – {} · {:.1}s",
                crate::ui_model::format_timecode(s),
                crate::ui_model::format_timecode(e),
                (e - s).max(0.0)
            )
        };

        if let Some(track) = sel_audio {
            // Full v2.5.0 `AudioTrackPane` (`AUD-2`, `DEF-4c`): Gain (-36..+12 dB), Fade in/out (0..5s),
            // Mute, Loop, Reset, Remove — sized to fit cleanly inside 1440×900 inspector body without clipping.
            let kind_badge = if track.id.starts_with("tts_track")
                || track.origin == openscreen_core::document::RegionOrigin::Agent
            {
                "AI Speech (TTS)"
            } else if track.kind == openscreen_core::document::AudioTrackKind::Voiceover {
                "Mic Voiceover"
            } else {
                state.tr("settings.audioTrack.defaultLabel", "Audio Track")
            };
            let track_title = if track.label.trim().is_empty() {
                kind_badge.to_string()
            } else {
                track.label.clone()
            };
            controls.push(PanelControl {
                id: "sel.aud.hdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                value_label: if track_title == kind_badge { String::new() } else { kind_badge.into() },
                label: track_title,
                active: true,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::InlineSectionHeader,
                action: InspectorControlAction::None,
            });
            y += 22.0;

            let aud_range = if track.offset_ms > 0 {
                format!(
                    "{} (+{:.1}s)",
                    format_range(track.start_ms, track.end_ms),
                    track.offset_ms as f64 / 1000.0
                )
            } else {
                format_range(track.start_ms, track.end_ms)
            };
            controls.push(PanelControl {
                id: "sel.aud.range".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: aud_range,
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 22.0;

            let gain_db = track.gain_db.clamp(-36.0, 12.0) as f32;
            let gain_lbl = if gain_db.abs() < 0.05 {
                "0.0 dB".to_string()
            } else {
                format!("{gain_db:+.1} dB")
            };
            controls.push(PanelControl {
                id: "sel.aud.gain".into(),
                rect: RectF { x: ix, y, width: iw, height: 36.0 },
                kind: PanelControlKind::Slider,
                label: state.tr("settings.audioTrack.gain", "Gain").to_string(),
                value_label: gain_lbl,
                active: false,
                slider_frac: ((gain_db + 36.0) / 48.0).clamp(0.0, 1.0),
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::SetAudioTrackGainDb(gain_db),
            });
            y += 42.0;

            let fi_ms = track.fade_in_ms.min(5000) as u32;
            controls.push(PanelControl {
                id: "sel.aud.fadeIn".into(),
                rect: RectF { x: ix, y, width: iw, height: 36.0 },
                kind: PanelControlKind::Slider,
                label: state.tr("settings.audioTrack.fadeIn", "Fade in").to_string(),
                value_label: format!("{:.1}s", (fi_ms as f32) / 1000.0),
                active: false,
                slider_frac: (fi_ms as f32 / 5000.0).clamp(0.0, 1.0),
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::SetAudioTrackFadeInMs(fi_ms),
            });
            y += 42.0;

            let fo_ms = track.fade_out_ms.min(5000) as u32;
            controls.push(PanelControl {
                id: "sel.aud.fadeOut".into(),
                rect: RectF { x: ix, y, width: iw, height: 36.0 },
                kind: PanelControlKind::Slider,
                label: state.tr("settings.audioTrack.fadeOut", "Fade out").to_string(),
                value_label: format!("{:.1}s", (fo_ms as f32) / 1000.0),
                active: false,
                slider_frac: (fo_ms as f32 / 5000.0).clamp(0.0, 1.0),
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::SetAudioTrackFadeOutMs(fo_ms),
            });
            y += 42.0;

            controls.push(PanelControl {
                id: "sel.aud.mute".into(),
                rect: RectF { x: ix, y, width: iw, height: 28.0 },
                kind: PanelControlKind::ToggleRow,
                label: state.tr("settings.audioTrack.mute", "Mute").to_string(),
                value_label: if track.muted { "On" } else { "Off" }.into(),
                active: track.muted,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::ToggleAudioTrackMute,
            });
            y += 33.0;

            controls.push(PanelControl {
                id: "sel.aud.loop".into(),
                rect: RectF { x: ix, y, width: iw, height: 28.0 },
                kind: PanelControlKind::ToggleRow,
                label: state.tr("settings.audioTrack.loop", "Loop").to_string(),
                value_label: if track.loop_enabled { "On" } else { "Off" }.into(),
                active: track.loop_enabled,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::ToggleAudioTrackLoop,
            });
            y += 34.0;

            controls.push(PanelControl {
                id: "sel.aud.reset".into(),
                rect: RectF { x: ix, y, width: iw, height: 28.0 },
                kind: PanelControlKind::PillButton,
                label: state.tr("settings.audio.reset", "Reset audio").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::ResetSelectedAudioTrack,
            });
            y += 34.0;
        } else if is_zoom {
            let sel_zoom = state.doc.zoom_ranges.iter().find(|z| z.id == sel_id);
            let cur_depth = sel_zoom.map_or(2, |z| z.depth);
            let cur_custom_scale = sel_zoom.and_then(|z| z.custom_scale);
            let cur_3d = sel_zoom.and_then(|z| z.rotation_preset);
            let cur_focus_mode = state.doc.zoom_focus_mode(sel_id);
            let cur_hide_cursor = sel_zoom.and_then(|z| z.hide_cursor).unwrap_or(false);

            if let Some(span) =
                crate::pill_ops::lookup(&state.doc, sel_id, crate::ui_model::TimelinePillKind::Zoom)
            {
                controls.push(PanelControl {
                    id: "sel.zoom.range".into(),
                    rect: RectF { x: ix, y, width: iw, height: 18.0 },
                    kind: PanelControlKind::SectionHeader,
                    label: format_range(span.start * 1000.0, span.end * 1000.0),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::None,
                });
                y += 22.0;
            }

            let custom_lbl = cur_custom_scale
                .filter(|cs| {
                    ![2_u8, 3, 4, 5]
                        .into_iter()
                        .any(|d| (openscreen_core::scene::zoom_scale_for_depth(d) - cs).abs() < 0.05)
                })
                .map(|cs| format!("{cs:.1}×"))
                .unwrap_or_default();
            controls.push(PanelControl {
                id: "sel.zoom.lvlHdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr("settings.zoom.level", "Zoom level").to_string(),
                value_label: custom_lbl,
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: if cur_custom_scale.is_some() {
                    ControlVisual::InlineSectionHeader
                } else {
                    ControlVisual::Default
                },
                action: InspectorControlAction::None,
            });
            y += 24.0;

            // Canonical 4-column Zoom presets: `1.5× | 1.8× | 2.2× | 3.5×`
            let bw = (iw - 18.0) / 4.0;
            for (idx, depth) in [2_u8, 3, 4, 5].iter().enumerate() {
                let scale = openscreen_core::scene::zoom_scale_for_depth(*depth);
                let matches_custom = cur_custom_scale
                    .is_some_and(|cs| (cs - scale).abs() < 0.05);
                let is_active = if cur_custom_scale.is_some() {
                    matches_custom
                } else {
                    cur_depth == *depth
                };
                controls.push(PanelControl {
                    id: format!("sel.zoom.{depth}"),
                    rect: RectF {
                        x: ix + (idx as f32) * (bw + 6.0),
                        y,
                        width: bw,
                        height: 32.0,
                    },
                    kind: PanelControlKind::PillButton,
                    label: format!("{scale:.1}×"),
                    value_label: String::new(),
                    active: is_active,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::SetZoomDepth(*depth),
                });
            }
            y += 52.0;

            let active_3d_lbl = match cur_3d {
                None => "Off",
                Some(Rotation3DPreset::Orbit) => "Orbit",
                Some(Rotation3DPreset::Left) => "Left",
                Some(Rotation3DPreset::Right) => "Right",
            };
            controls.push(PanelControl {
                id: "sel.zoom.3dHdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr("settings.zoom.camera3d", "3D camera").to_string(),
                value_label: active_3d_lbl.into(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::InlineSectionHeader,
                action: InspectorControlAction::None,
            });
            y += 22.0;
            for (idx, (key, lbl, preset)) in [
                ("off", "Off", None),
                ("orbit", "Orbit", Some(Rotation3DPreset::Orbit)),
                ("left", "Left", Some(Rotation3DPreset::Left)),
                ("right", "Right", Some(Rotation3DPreset::Right)),
            ]
            .iter()
            .enumerate()
            {
                controls.push(PanelControl {
                    id: format!("sel.zoom.3d.{key}"),
                    rect: RectF {
                        x: ix + (idx as f32) * (bw + 6.0),
                        y,
                        width: bw,
                        height: 44.0,
                    },
                    kind: PanelControlKind::PillButton,
                    label: (*lbl).into(),
                    value_label: String::new(),
                    active: cur_3d == *preset,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Zoom3dCard(key),
                    action: InspectorControlAction::SetZoom3dCamera(key),
                });
            }
            y += 64.0;

            controls.push(PanelControl {
                id: "sel.zoom.focusHdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr("settings.zoom.focusMode", "Focus mode").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 22.0;
            let hw = (iw - 6.0) * 0.5;
            for (idx, (key, lbl, mode)) in [
                ("manual", "Manual", ZoomFocusMode::Manual),
                ("auto", "Auto", ZoomFocusMode::Auto),
            ]
            .iter()
            .enumerate()
            {
                controls.push(PanelControl {
                    id: format!("sel.zoom.mode.{key}"),
                    rect: RectF {
                        x: ix + (idx as f32) * (hw + 6.0),
                        y,
                        width: hw,
                        height: 32.0,
                    },
                    kind: PanelControlKind::SegmentedTab,
                    label: (*lbl).into(),
                    value_label: String::new(),
                    active: cur_focus_mode == *mode,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::SetZoomFocusMode(key),
                });
            }
            y += 52.0;

            controls.push(PanelControl {
                id: "sel.zoom.curHdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr("settings.cursor.title", "Cursor").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 22.0;
            for (idx, (hide, lbl)) in [(false, "Visible"), (true, "Hidden")].iter().enumerate() {
                controls.push(PanelControl {
                    id: format!("sel.zoom.cur.{idx}"),
                    rect: RectF {
                        x: ix + (idx as f32) * (hw + 6.0),
                        y,
                        width: hw,
                        height: 32.0,
                    },
                    kind: PanelControlKind::SegmentedTab,
                    label: (*lbl).into(),
                    value_label: String::new(),
                    active: cur_hide_cursor == *hide,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::SetZoomHideCursor(*hide),
                });
            }
            y += 52.0;

            controls.push(PanelControl {
                id: "sel.zoom.resetFocus".into(),
                rect: RectF { x: ix, y, width: iw, height: 34.0 },
                kind: PanelControlKind::PillButton,
                label: state.tr("settings.zoom.resetFocusPoint", "Reset focus point").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::ResetZoomFocus,
            });
            y += 44.0;
        } else if is_clip {
            controls.push(PanelControl {
                id: "sel.clip.edit".into(),
                rect: RectF { x: ix, y, width: iw, height: 34.0 },
                kind: PanelControlKind::ActionButton,
                label: state
                    .tr_bi(
                        "editor.editClipDialog.title",
                        "Edit clip (Trim / Crop / Rotate)",
                        "Éditer le clip (Trim / Crop / Rotation)",
                    )
                    .to_string(),
                value_label: String::new(),
                active: true,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::OpenEditClip(Some(sel_id.to_string())),
            });
            y += 42.0;
            controls.push(PanelControl {
                id: "sel.clip.split".into(),
                rect: RectF { x: ix, y, width: iw, height: 32.0 },
                kind: PanelControlKind::PillButton,
                label: state.tr("timeline.toolbar.splitAtPlayhead", "Split at playhead").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::SplitSelectedClip,
            });
            y += 40.0;
            let clip_rot = state
                .doc
                .timeline
                .clips
                .iter()
                .find(|c| c.id == sel_id)
                .and_then(|c| c.rotation)
                .unwrap_or(0)
                % 360;
            controls.push(PanelControl {
                id: "sel.clip.rotHdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state
                    .tr_bi("settings.clip.rotation", "Rotation", "Rotation")
                    .to_string(),
                value_label: format!("{clip_rot}°"),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::InlineSectionHeader,
                action: InspectorControlAction::None,
            });
            y += 22.0;
            let rbw = (iw - 6.0) * 0.5;
            for (ri, &deg) in [0_u16, 180].iter().enumerate() {
                controls.push(PanelControl {
                    id: format!("sel.clip.rot.{deg}"),
                    rect: RectF {
                        x: ix + (ri as f32) * (rbw + 6.0),
                        y,
                        width: rbw,
                        height: 30.0,
                    },
                    kind: PanelControlKind::PillButton,
                    label: format!("{deg}°"),
                    value_label: String::new(),
                    active: clip_rot == deg,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::SetSelectedClipRotation(deg),
                });
            }
            y += 38.0;
        } else if is_speed {
            use openscreen_core::timeline::{MAX_PLAYBACK_SPEED, MIN_PLAYBACK_SPEED};
            if let Some(sp) = crate::pill_ops::lookup(&state.doc, sel_id, crate::ui_model::TimelinePillKind::Speed) {
                controls.push(PanelControl {
                    id: "sel.speed.range".into(),
                    rect: RectF { x: ix, y, width: iw, height: 18.0 },
                    kind: PanelControlKind::SectionHeader,
                    label: format_range(sp.start * 1000.0, sp.end * 1000.0),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::None,
                });
                y += 22.0;
            }
            let speeds = [0.5_f32, 1.0, 1.5, 2.0, 4.0];
            let selected = state.selected_speed();
            let columns = if iw >= 232.0 { 5 } else { 3 };
            let bw = (iw + 4.0) / columns as f32 - 4.0;
            for (idx, mult) in speeds.into_iter().enumerate() {
                let x = ix + (idx % columns) as f32 * (bw + 4.0);
                controls.push(PanelControl {
                    id: format!("sel.speed.{idx}"),
                    rect: RectF { x, y: y + (idx / columns) as f32 * 34.0, width: bw, height: 30.0 },
                    kind: PanelControlKind::PillButton,
                    label: format!("{}×", state.speed_label(f64::from(mult))),
                    value_label: String::new(),
                    active: selected == Some(f64::from(mult)),
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::SetSpeedMultiplier(mult),
                });
            }
            y += 34.0 * speeds.len().div_ceil(columns) as f32 + 4.0;
            let target = InputFocusTarget::SpeedMultiplier;
            controls.push(PanelControl {
                id: "sel.speed.input".into(),
                rect: RectF { x: ix, y, width: iw, height: 32.0 },
                kind: PanelControlKind::TextInput,
                label: format!("{}–{MAX_PLAYBACK_SPEED}×", state.speed_label(MIN_PLAYBACK_SPEED)),
                value_label: state.text_buffer_for(target).unwrap_or_default(),
                active: state.focused_input == Some(target),
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::InlineLabeledInput,
                action: InspectorControlAction::FocusSettingsField(target),
            });
            y += 40.0;
        } else if let Some(tr) = sel_trim {
            controls.push(PanelControl {
                id: "sel.trim.range".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: format!(
                    "{} {}",
                    format_range(tr.start * 1000.0, tr.end * 1000.0),
                    state.tr_bi("editor.trim.hidden", "hidden", "masqué")
                ),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 26.0;
        } else if let Some(ann) = sel_annotation {
            // Full Annotation Inspector (`P0-1`): Text, Arrow, Blur, Image controls.
            let (ann_s, ann_e) = crate::pill_ops::lookup(
                &state.doc,
                sel_id,
                crate::ui_model::TimelinePillKind::Annotation,
            )
            .map_or((ann.start_ms, ann.end_ms), |sp| (sp.start * 1000.0, sp.end * 1000.0));
            controls.push(PanelControl {
                id: "sel.ann.range".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: format_range(ann_s, ann_e),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 22.0;
            controls.push(PanelControl {
                id: "sel.ann.typeHdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr("settings.annotation.type", "Type").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 22.0;

            let type_w = (iw - 12.0) / 4.0;
            let types = [
                (
                    "text",
                    state.tr("settings.annotation.typeText", "Text"),
                    AnnotationType::Text,
                ),
                (
                    "figure",
                    state.tr("settings.annotation.typeArrow", "Arrow"),
                    AnnotationType::Figure,
                ),
                (
                    "blur",
                    state.tr("settings.annotation.typeBlur", "Blur"),
                    AnnotationType::Blur,
                ),
                (
                    "image",
                    state.tr("settings.annotation.typeImage", "Image"),
                    AnnotationType::Image,
                ),
            ];
            for (idx, (key, lbl, kind)) in types.into_iter().enumerate() {
                controls.push(PanelControl {
                    id: format!("sel.ann.type.{key}"),
                    rect: RectF {
                        x: ix + (idx as f32) * (type_w + 4.0),
                        y,
                        width: type_w,
                        height: 30.0,
                    },
                    kind: PanelControlKind::SegmentedTab,
                    label: lbl.to_string(),
                    value_label: String::new(),
                    active: ann.kind == kind,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::SetAnnotationType(kind),
                });
            }
            y += 42.0;

            match ann.kind {
                AnnotationType::Text => {
                    controls.push(PanelControl {
                        id: "sel.ann.textHdr".into(),
                        rect: RectF { x: ix, y, width: iw, height: 18.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: state
                            .tr("settings.annotation.textContent", "Text")
                            .to_string(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                    y += 22.0;

                    let target = InputFocusTarget::AnnotationText;
                    controls.push(PanelControl {
                        id: "sel.ann.text".into(),
                        rect: RectF { x: ix, y, width: iw, height: 54.0 },
                        kind: PanelControlKind::TextInput,
                        label: state
                            .tr("settings.annotation.textPlaceholder", "Enter annotation text…")
                            .to_string(),
                        value_label: state.text_buffer_for(target).unwrap_or_default(),
                        active: state.focused_input == Some(target),
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::FocusSettingsField(target),
                    });
                    y += 66.0;

                    controls.push(PanelControl {
                        id: "sel.ann.colorHdr".into(),
                        rect: RectF { x: ix, y, width: iw, height: 18.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: state.tr("settings.annotation.color", "Text color").to_string(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                    y += 22.0;
                    const TEXT_COLORS: &[(&str, u32)] = &[
                        ("#ffffff", 0xffffff),
                        ("#0f172a", 0x0f172a),
                        ("#34b27b", 0x34b27b),
                        ("#f59e0b", 0xf59e0b),
                        ("#ef4444", 0xef4444),
                        ("#38bdf8", 0x38bdf8),
                    ];
                    let sw = (iw - 25.0) / 6.0;
                    for (ci, &(chex, hex_u32)) in TEXT_COLORS.iter().enumerate() {
                        controls.push(PanelControl {
                            id: format!("sel.ann.color.{ci}"),
                            rect: RectF {
                                x: ix + (ci as f32) * (sw + 5.0),
                                y,
                                width: sw,
                                height: 24.0,
                            },
                            kind: PanelControlKind::Swatch,
                            label: String::new(),
                            value_label: chex.into(),
                            active: ann.style.color.eq_ignore_ascii_case(chex),
                            slider_frac: 0.0,
                            swatch_colors: Some([hex_u32, hex_u32]),
                            visual: ControlVisual::SolidSwatch(hex_u32),
                            action: InspectorControlAction::SetAnnotationTextColor(chex),
                        });
                    }
                    y += 32.0;
                    let is_preset =
                        TEXT_COLORS.iter().any(|(hex, _)| ann.style.color.eq_ignore_ascii_case(hex));
                    y = push_custom_color(
                        &mut controls,
                        state,
                        "sel.ann.color.custom",
                        ColorPickerTarget::AnnotationText,
                        is_preset,
                        RectF { x: ix, y, width: iw, height: 28.0 },
                    );

                    controls.push(PanelControl {
                        id: "sel.ann.plateHdr".into(),
                        rect: RectF { x: ix, y, width: iw, height: 18.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: state
                            .tr("settings.annotation.background", "Background")
                            .to_string(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                    y += 22.0;
                    let cur_plate = crate::ui_model::annotation_text_plate_of(&ann.style);
                    let pw = (iw - 8.0) / 3.0;
                    for (idx, (key, lbl)) in [
                        ("none", state.tr("settings.textPlate.none", "None")),
                        ("dark", state.tr("settings.textPlate.dark", "Dark")),
                        ("light", state.tr("settings.textPlate.light", "Light")),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        controls.push(PanelControl {
                            id: format!("sel.ann.plate.{key}"),
                            rect: RectF {
                                x: ix + (idx as f32) * (pw + 4.0),
                                y,
                                width: pw,
                                height: 30.0,
                            },
                            kind: PanelControlKind::SegmentedTab,
                            label: lbl.to_string(),
                            value_label: String::new(),
                            active: cur_plate == key,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::SetAnnotationBgPlate(key),
                        });
                    }
                    y += 38.0;
                    let is_preset = cur_plate != "custom";
                    y = push_custom_color(
                        &mut controls,
                        state,
                        "sel.ann.plate.custom",
                        ColorPickerTarget::AnnotationPlate,
                        is_preset,
                        RectF { x: ix, y, width: iw, height: 28.0 },
                    );
                }
                AnnotationType::Figure => {
                    let cur_dir = ann
                        .figure_data
                        .as_ref()
                        .map_or(ArrowDirection::Right, |f| f.arrow_direction);
                    let cur_color = ann
                        .figure_data
                        .as_ref()
                        .map_or("#34b27b", |f| f.color.as_str());
                    let cur_stroke = ann
                        .figure_data
                        .as_ref()
                        .map_or(4.0_f32, |f| (f.stroke_width as f32).clamp(1.0, 20.0));

                    controls.push(PanelControl {
                        id: "sel.ann.arrowDirHdr".into(),
                        rect: RectF { x: ix, y, width: iw, height: 18.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: state
                            .tr("settings.annotation.arrowDirection", "Direction")
                            .to_string(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                    y += 22.0;
                    const DIRS: &[(&str, &str, ArrowDirection)] = &[
                        ("up", "↑", ArrowDirection::Up),
                        ("down", "↓", ArrowDirection::Down),
                        ("left", "←", ArrowDirection::Left),
                        ("right", "→", ArrowDirection::Right),
                        ("nw", "↖", ArrowDirection::UpLeft),
                        ("ne", "↗", ArrowDirection::UpRight),
                        ("sw", "↙", ArrowDirection::DownLeft),
                        ("se", "↘", ArrowDirection::DownRight),
                    ];
                    let dw = (iw - 12.0) / 4.0;
                    for (idx, &(key, glyph, dir)) in DIRS.iter().enumerate() {
                        let col = idx % 4;
                        let row = idx / 4;
                        controls.push(PanelControl {
                            id: format!("sel.ann.dir.{key}"),
                            rect: RectF {
                                x: ix + (col as f32) * (dw + 4.0),
                                y: y + (row as f32) * 34.0,
                                width: dw,
                                height: 30.0,
                            },
                            kind: PanelControlKind::PillButton,
                            label: glyph.into(),
                            value_label: String::new(),
                            active: cur_dir == dir,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::SetAnnotationArrowDirection(dir),
                        });
                    }
                    y += 78.0;

                    controls.push(PanelControl {
                        id: "sel.ann.arrowColorHdr".into(),
                        rect: RectF { x: ix, y, width: iw, height: 18.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: state
                            .tr("settings.annotation.arrowColor", "Arrow color")
                            .to_string(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                    y += 22.0;
                    const ARROW_COLORS: &[(&str, u32)] = &[
                        ("#34b27b", 0x34b27b),
                        ("#ffffff", 0xffffff),
                        ("#ef4444", 0xef4444),
                        ("#f59e0b", 0xf59e0b),
                        ("#38bdf8", 0x38bdf8),
                        ("#a855f7", 0xa855f7),
                    ];
                    let sw = (iw - 25.0) / 6.0;
                    for (ci, &(chex, hex_u32)) in ARROW_COLORS.iter().enumerate() {
                        controls.push(PanelControl {
                            id: format!("sel.ann.arrowColor.{ci}"),
                            rect: RectF {
                                x: ix + (ci as f32) * (sw + 5.0),
                                y,
                                width: sw,
                                height: 24.0,
                            },
                            kind: PanelControlKind::Swatch,
                            label: String::new(),
                            value_label: chex.into(),
                            active: cur_color.eq_ignore_ascii_case(chex),
                            slider_frac: 0.0,
                            swatch_colors: Some([hex_u32, hex_u32]),
                            visual: ControlVisual::SolidSwatch(hex_u32),
                            action: InspectorControlAction::SetAnnotationArrowColor(chex),
                        });
                    }
                    y += 32.0;
                    let is_preset =
                        ARROW_COLORS.iter().any(|(hex, _)| cur_color.eq_ignore_ascii_case(hex));
                    y = push_custom_color(
                        &mut controls,
                        state,
                        "sel.ann.arrowColor.custom",
                        ColorPickerTarget::AnnotationArrow,
                        is_preset,
                        RectF { x: ix, y, width: iw, height: 28.0 },
                    );

                    controls.push(PanelControl {
                        id: "sel.ann.strokeWidth".into(),
                        rect: RectF { x: ix, y, width: iw, height: 38.0 },
                        kind: PanelControlKind::Slider,
                        label: state
                            .tr("settings.annotation.thickness", "Thickness")
                            .to_string(),
                        value_label: format!("{:.0}px", cur_stroke),
                        active: false,
                        slider_frac: ((cur_stroke - 1.0) / 19.0).clamp(0.0, 1.0),
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::SetAnnotationArrowStrokeWidth(cur_stroke),
                    });
                    y += 48.0;
                }
                AnnotationType::Blur => {
                    let cur_blur_type = ann.blur_data.as_ref().map_or(BlurType::Mosaic, |b| b.kind);
                    let cur_blur_shape = ann
                        .blur_data
                        .as_ref()
                        .map_or(BlurShape::Rectangle, |b| b.shape);
                    let hw = (iw - 6.0) * 0.5;

                    controls.push(PanelControl {
                        id: "sel.ann.blurTypeHdr".into(),
                        rect: RectF { x: ix, y, width: iw, height: 18.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: state
                            .tr("settings.annotation.blurType", "Blur type")
                            .to_string(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                    y += 22.0;
                    for (idx, (key, lbl, bt)) in [
                        (
                            "smooth",
                            state.tr("settings.annotation.blurTypeBlur", "Smooth"),
                            BlurType::Blur,
                        ),
                        (
                            "mosaic",
                            state.tr("settings.annotation.blurTypeMosaic", "Mosaic"),
                            BlurType::Mosaic,
                        ),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        controls.push(PanelControl {
                            id: format!("sel.ann.blurType.{key}"),
                            rect: RectF {
                                x: ix + (idx as f32) * (hw + 6.0),
                                y,
                                width: hw,
                                height: 32.0,
                            },
                            kind: PanelControlKind::SegmentedTab,
                            label: lbl.to_string(),
                            value_label: String::new(),
                            active: cur_blur_type == bt,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::SetAnnotationBlurType(bt),
                        });
                    }
                    y += 44.0;

                    controls.push(PanelControl {
                        id: "sel.ann.blurShapeHdr".into(),
                        rect: RectF { x: ix, y, width: iw, height: 18.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: state
                            .tr("settings.annotation.blurShape", "Shape")
                            .to_string(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                    y += 22.0;
                    for (idx, (key, lbl, bs)) in [
                        (
                            "rectangle",
                            state.tr("settings.annotation.blurShapeRectangle", "Rectangle"),
                            BlurShape::Rectangle,
                        ),
                        (
                            "oval",
                            state.tr("settings.annotation.blurShapeOval", "Oval"),
                            BlurShape::Oval,
                        ),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        controls.push(PanelControl {
                            id: format!("sel.ann.blurShape.{key}"),
                            rect: RectF {
                                x: ix + (idx as f32) * (hw + 6.0),
                                y,
                                width: hw,
                                height: 32.0,
                            },
                            kind: PanelControlKind::SegmentedTab,
                            label: lbl.to_string(),
                            value_label: String::new(),
                            active: cur_blur_shape == bs,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::SetAnnotationBlurShape(bs),
                        });
                    }
                    y += 44.0;
                }
                AnnotationType::Image => {
                    let img_src = ann
                        .image_content
                        .as_deref()
                        .filter(|s| !s.is_empty())
                        .or_else(|| (!ann.content.is_empty()).then_some(ann.content.as_str()));
                    let file_label = match img_src {
                        Some(p) if p.starts_with("data:") => "Embedded image".to_string(),
                        Some(p) => std::path::Path::new(p)
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or(p)
                            .to_string(),
                        None => state
                            .tr("settings.annotation.noImageSelected", "No image selected")
                            .to_string(),
                    };
                    controls.push(PanelControl {
                        id: "sel.ann.imgHdr".into(),
                        rect: RectF { x: ix, y, width: iw, height: 18.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: state.tr("settings.annotation.typeImage", "Image").to_string(),
                        value_label: file_label,
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::InlineSectionHeader,
                        action: InspectorControlAction::None,
                    });
                    y += 26.0;
                    controls.push(PanelControl {
                        id: "sel.ann.imgPick".into(),
                        rect: RectF { x: ix, y, width: iw, height: 34.0 },
                        kind: PanelControlKind::ActionButton,
                        label: state
                            .tr("settings.annotation.uploadImage", "Choose image…")
                            .to_string(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::PickAnnotationImage,
                    });
                    y += 44.0;
                }
            }
            y = push_annotation_animation(&mut controls, state, ann, RectF { x: ix, y, width: iw, height: 30.0 });
        }

        let del_lbl = if sel_trim.is_some() {
            state.tr_bi(
                "timeline.trim.restore",
                "Bring this part back",
                "Restaurer ce passage",
            )
        } else {
            state.tr("common.actions.delete", "Delete")
        };
        let del_h = if sel_audio.is_some() { 30.0 } else { 34.0 };
        controls.push(PanelControl {
            id: "sel.delete".into(),
            rect: RectF { x: ix, y, width: iw, height: del_h },
            kind: PanelControlKind::ActionButton,
            label: del_lbl.to_string(),
            value_label: String::new(),
            active: true,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::DangerOutline,
            action: InspectorControlAction::DeleteSelectedRegion,
        });
        y += del_h + 8.0;
        let content_h = (y - start_y + 18.0).max(0.0);
        let max_scroll = (content_h - body_rect.height).max(0.0);
        let scroll = state.inspector_scroll_y.clamp(0.0, max_scroll);
        if scroll > 0.0 {
            for ctrl in &mut controls {
                ctrl.rect.y -= scroll;
            }
        }
        return (controls, content_h);
    }

    match state.facet {
        InspectorFacet::Effects => {
            // Exact v2.5.0 `02_editor_dark.png` / `09_inspector_composition_top.png`:
            // content x=[1070..1314] (w=244), y_top=150, square 24×24 8-col swatches
            let ix = panel.x + 30.0;
            let iw = (panel.width - 62.0).max(160.0);
            y = body_rect.y + 18.0;

            controls.push(PanelControl {
                id: "fx.bg.hdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr("settings.background.title", "Background").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 28.0;

            // Segmented Image | Gradient | Color pill bar (exact v2.5.0 subtle elevated active pill)
            let tw = (iw - 8.0) / 3.0;
            for (i, (tab, key, fb)) in [
                (BgTabKind::Image, "settings.background.image", "Image"),
                (BgTabKind::Gradient, "settings.background.gradient", "Gradient"),
                (BgTabKind::Color, "settings.background.color", "Color"),
            ]
            .iter()
            .enumerate()
            {
                controls.push(PanelControl {
                    id: format!("fx.bgtab.{i}"),
                    rect: RectF { x: ix + 4.0 + (i as f32) * tw, y: y + 4.0, width: tw, height: 28.0 },
                    kind: PanelControlKind::SegmentedTab,
                    label: state.tr(key, fb).to_string(),
                    value_label: String::new(),
                    active: state.bg_tab == *tab,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::BgSegmentedTab,
                    action: InspectorControlAction::SetBgTab(*tab),
                });
            }
            y += 48.0;

            // 8-column SQUARE thumbnail / swatch grid (`24.5×24.5`, 7px gap, matching `02_editor_dark.png`)
            let cols = 8_usize;
            let gap = 7.0_f32;
            let sw = (iw - gap * ((cols - 1) as f32)) / (cols as f32);
            let sh = sw;
            let mut grid_count = 0_usize;

            match state.bg_tab {
                BgTabKind::Image => {
                    // Cell 0: Upload custom wallpaper (+)
                    controls.push(PanelControl {
                        id: "fx.wp.upload".into(),
                        rect: RectF { x: ix, y, width: sw, height: sh },
                        kind: PanelControlKind::Swatch,
                        label: state
                            .tr("settings.background.uploadCustom", "Upload image")
                            .to_string(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::UploadPlus,
                        action: InspectorControlAction::UploadCustomWallpaper,
                    });
                    grid_count += 1;

                    for custom in &state.custom_wallpapers {
                        let col = grid_count % cols;
                        let row = grid_count / cols;
                        controls.push(PanelControl {
                            id: format!("fx.wp.custom.{grid_count}"),
                            rect: RectF {
                                x: ix + (col as f32) * (sw + gap),
                                y: y + (row as f32) * (sh + gap),
                                width: sw,
                                height: sh,
                            },
                            kind: PanelControlKind::Swatch,
                            label: state
                                .tr("settings.background.customWallpaper", "Custom wallpaper")
                                .to_string(),
                            value_label: String::new(),
                            active: state.wallpaper_value == *custom,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::CustomImage(custom.clone()),
                            action: InspectorControlAction::SelectCustomWallpaper(custom.clone()),
                        });
                        grid_count += 1;
                    }

                    for &wp_num in &crate::bitmap_cache::WALLPAPER_ORDER {
                        let col = grid_count % cols;
                        let row = grid_count / cols;
                        let suffix = format!("/wallpaper{wp_num}.jpg");
                        controls.push(PanelControl {
                            id: format!("fx.wp.{wp_num}"),
                            rect: RectF {
                                x: ix + (col as f32) * (sw + gap),
                                y: y + (row as f32) * (sh + gap),
                                width: sw,
                                height: sh,
                            },
                            kind: PanelControlKind::Swatch,
                            label: format!("Wallpaper {wp_num}"),
                            value_label: String::new(),
                            active: state.wallpaper_value.ends_with(&suffix),
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::WallpaperThumb(wp_num),
                            action: InspectorControlAction::SelectWallpaperNum(wp_num),
                        });
                        grid_count += 1;
                    }
                }
                BgTabKind::Gradient => {
                    for (idx, &(css, c1, c2)) in GRAD_PRESETS.iter().enumerate() {
                        let col = idx % cols;
                        let row = idx / cols;
                        controls.push(PanelControl {
                            id: format!("fx.grad.{idx}"),
                            rect: RectF {
                                x: ix + (col as f32) * (sw + gap),
                                y: y + (row as f32) * (sh + gap),
                                width: sw,
                                height: sh,
                            },
                            kind: PanelControlKind::Swatch,
                            label: format!("Gradient {}", idx + 1),
                            value_label: String::new(),
                            active: state.wallpaper_value == css,
                            slider_frac: 0.0,
                            swatch_colors: Some([c1, c2]),
                            visual: ControlVisual::GradientSwatch(c1, c2),
                            action: InspectorControlAction::SelectGradientPreset(idx),
                        });
                        grid_count += 1;
                    }
                }
                BgTabKind::Color => {
                    for (idx, &(hex_str, hex_u32)) in COLOR_PALETTE.iter().enumerate() {
                        let col = idx % cols;
                        let row = idx / cols;
                        controls.push(PanelControl {
                            id: format!("fx.color.{idx}"),
                            rect: RectF {
                                x: ix + (col as f32) * (sw + gap),
                                y: y + (row as f32) * (sh + gap),
                                width: sw,
                                height: sh,
                            },
                            kind: PanelControlKind::Swatch,
                            label: hex_str.to_string(),
                            value_label: String::new(),
                            active: state.wallpaper_value.eq_ignore_ascii_case(hex_str),
                            slider_frac: 0.0,
                            swatch_colors: Some([hex_u32, hex_u32]),
                            visual: ControlVisual::SolidSwatch(hex_u32),
                            action: InspectorControlAction::SelectSolidColor(idx),
                        });
                        grid_count += 1;
                    }
                }
            }
            let grid_rows = grid_count.div_ceil(cols).max(1);
            y += (grid_rows as f32) * (sh + gap) + 10.0;

            // `Custom` ColorField row for Background -> Gradient & Color tabs (`ColorField.tsx`, `#229`)
            if state.bg_tab == BgTabKind::Gradient {
                let (_, c1, c2) = parse_css_gradient_stops_and_angle(&state.wallpaper_value)
                    .unwrap_or((135.0, 0x10b981, 0x0f766e));
                let picker_open = state
                    .color_picker
                    .as_ref()
                    .is_some_and(|cp| cp.target == ColorPickerTarget::BgGradient);
                controls.push(PanelControl {
                    id: "fx.grad.custom.lbl".into(),
                    rect: RectF {
                        x: ix,
                        y: y + 8.0,
                        width: (iw - 54.0).max(60.0),
                        height: 18.0,
                    },
                    kind: PanelControlKind::SectionHeader,
                    label: state
                        .tr_bi("settings.background.custom", "Custom", "Personnalisé")
                        .to_string(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::None,
                });
                controls.push(PanelControl {
                    id: "fx.grad.custom".into(),
                    rect: RectF {
                        x: ix + iw - 44.0,
                        y,
                        width: 44.0,
                        height: 34.0,
                    },
                    kind: PanelControlKind::Swatch,
                    label: state
                        .tr_bi("settings.background.custom", "Custom gradient", "Dégradé personnalisé")
                        .to_string(),
                    value_label: String::new(),
                    active: picker_open
                        || (state.wallpaper_value.trim().starts_with("linear-gradient(")
                            && !GRAD_PRESETS
                                .iter()
                                .any(|(css, _, _)| *css == state.wallpaper_value)),
                    slider_frac: 0.0,
                    swatch_colors: Some([c1, c2]),
                    visual: ControlVisual::GradientSwatch(c1, c2),
                    action: InspectorControlAction::OpenColorPicker(ColorPickerTarget::BgGradient),
                });
                y += 44.0;
            } else if state.bg_tab == BgTabKind::Color {
                let solid_u = parse_hex_u32(&state.wallpaper_value).unwrap_or(0x10b981);
                let picker_open = state
                    .color_picker
                    .as_ref()
                    .is_some_and(|cp| cp.target == ColorPickerTarget::BgSolid);
                controls.push(PanelControl {
                    id: "fx.color.custom.lbl".into(),
                    rect: RectF {
                        x: ix,
                        y: y + 8.0,
                        width: (iw - 54.0).max(60.0),
                        height: 18.0,
                    },
                    kind: PanelControlKind::SectionHeader,
                    label: state
                        .tr_bi("settings.background.custom", "Custom", "Personnalisé")
                        .to_string(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::None,
                });
                controls.push(PanelControl {
                    id: "fx.color.custom".into(),
                    rect: RectF {
                        x: ix + iw - 44.0,
                        y,
                        width: 44.0,
                        height: 34.0,
                    },
                    kind: PanelControlKind::Swatch,
                    label: state
                        .tr_bi("settings.background.custom", "Custom color", "Couleur personnalisée")
                        .to_string(),
                    value_label: String::new(),
                    active: picker_open
                        || (state.wallpaper_value.trim().starts_with('#')
                            && !COLOR_PALETTE
                                .iter()
                                .any(|(h, _)| state.wallpaper_value.eq_ignore_ascii_case(h))),
                    slider_frac: 0.0,
                    swatch_colors: Some([solid_u, solid_u]),
                    visual: ControlVisual::SolidSwatch(solid_u),
                    action: InspectorControlAction::OpenColorPicker(ColorPickerTarget::BgSolid),
                });
                y += 44.0;
            } else {
                y += 2.0;
            }

            // Animation (shown for image / gradient wallpapers, exact Legacy y=331, pills y=352..383)
            if state.bg_tab != BgTabKind::Color && !state.wallpaper_value.starts_with('#') {
                controls.push(PanelControl {
                    id: "fx.motion.hdr".into(),
                    rect: RectF { x: ix, y, width: iw, height: 18.0 },
                    kind: PanelControlKind::SectionHeader,
                    label: state.tr("settings.background.motion", "Animation").to_string(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::None,
                });
                y += 22.0;

                let mw = (iw - 15.0) / 4.0;
                for (i, (mot, key, fb)) in [
                    (WallpaperMotionKind::None, "settings.background.motionNone", "None"),
                    (WallpaperMotionKind::Drift, "settings.background.motionDrift", "Drift"),
                    (WallpaperMotionKind::Aurora, "settings.background.motionAurora", "Aurora"),
                    (WallpaperMotionKind::Waves, "settings.background.motionWaves", "Waves"),
                ]
                .iter()
                .enumerate()
                {
                    controls.push(PanelControl {
                        id: format!("fx.motion.{i}"),
                        rect: RectF {
                            x: ix + (i as f32) * (mw + 5.0),
                            y,
                            width: mw,
                            height: 31.0,
                        },
                        kind: PanelControlKind::PillButton,
                        label: state.tr(key, fb).to_string(),
                        value_label: String::new(),
                        active: state.wallpaper_motion == *mot,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::SetWallpaperMotion(*mot),
                    });
                }
                y += 50.0;
            }

            // Blur background slider (hidden under solid Color tab)
            if state.bg_tab != BgTabKind::Color && !state.wallpaper_value.starts_with('#') {
                controls.push(PanelControl {
                    id: "fx.blur".into(),
                    rect: RectF { x: ix, y, width: iw, height: 42.0 },
                    kind: PanelControlKind::Slider,
                    label: state.tr("settings.effects.blurBg", "Blur background").to_string(),
                    value_label: format!("{}%", state.bg_blur_pct.round() as i32),
                    active: false,
                    slider_frac: (state.bg_blur_pct / 100.0).clamp(0.0, 1.0),
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::SetBgBlur(state.bg_blur_pct),
                });
                y += 66.0;
            }

            // Frame section header
            controls.push(PanelControl {
                id: "fx.frame.hdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr("settings.effects.frame", "Frame").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 22.0;

            // Format header + auto resolution readout (e.g. "960×602")
            controls.push(PanelControl {
                id: "fx.format.hdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr("settings.effects.format", "Format").to_string(),
                value_label: if state.aspect_ratio.eq_ignore_ascii_case("auto") {
                    state.auto_dims_label()
                } else {
                    state.aspect_ratio.clone()
                },
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 20.0;

            // 4x2 Aspect ratio presets grid matching RightPanes.tsx
            let rw = (iw - 15.0) / 4.0;
            for (i, &r) in ASPECT_PRESETS.iter().enumerate() {
                let col = i % 4;
                let row = i / 4;
                controls.push(PanelControl {
                    id: format!("fx.ratio.{r}"),
                    rect: RectF {
                        x: ix + (col as f32) * (rw + 5.0),
                        y: y + (row as f32) * 30.0,
                        width: rw,
                        height: 25.0,
                    },
                    kind: PanelControlKind::PillButton,
                    label: r.to_string(),
                    value_label: String::new(),
                    active: state.aspect_ratio.eq_ignore_ascii_case(r),
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::SetAspectRatio(r.to_string()),
                });
            }
            y += 64.0;

            // Original clip format row (shows ALL mixed-ratio Original pills when clips vary)
            let orig_formats = state.original_format_infos();
            if !orig_formats.is_empty() {
                controls.push(PanelControl {
                    id: "fx.orig.hdr".into(),
                    rect: RectF { x: ix, y, width: iw, height: 18.0 },
                    kind: PanelControlKind::SectionHeader,
                    label: state.tr("settings.effects.formatOriginal", "Original").to_string(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::None,
                });
                y += 20.0;
                for (oi, (orig_token, orig_label)) in orig_formats.into_iter().enumerate() {
                    controls.push(PanelControl {
                        id: format!("fx.orig.{oi}"),
                        rect: RectF { x: ix, y, width: iw, height: 28.0 },
                        kind: PanelControlKind::PillButton,
                        label: orig_label,
                        value_label: String::new(),
                        active: state.aspect_ratio == orig_token,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::SetAspectRatio(orig_token),
                    });
                    y += 32.0;
                }
                y += 4.0;
            }

            // Recording: Whole | Follow cursor (shown when non-Auto fixed format differs from source ratio, e.g. 9:16)
            if state.format_fill_available() {
                controls.push(PanelControl {
                    id: "fx.recfill.hdr".into(),
                    rect: RectF { x: ix, y, width: iw, height: 18.0 },
                    kind: PanelControlKind::SectionHeader,
                    label: state.tr("settings.effects.recording", "Recording").to_string(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::None,
                });
                y += 22.0;
                let rw = (iw - 6.0) * 0.5;
                for (i, (follow, lbl)) in [
                    (false, state.tr("settings.effects.recordingWhole", "Whole")),
                    (true, state.tr("settings.effects.recordingFollowCursor", "Follow cursor")),
                ]
                .iter()
                .enumerate()
                {
                    controls.push(PanelControl {
                        id: format!("fx.recfill.{i}"),
                        rect: RectF { x: ix + (i as f32) * (rw + 6.0), y, width: rw, height: 30.0 },
                        kind: PanelControlKind::PillButton,
                        label: (*lbl).to_string(),
                        value_label: String::new(),
                        active: state.format_follow_cursor == *follow,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::SetFormatFollowCursor(*follow),
                    });
                }
                y += 38.0;
            }

            // Frame style tiles (exact v2.5.0 order: None, Window/Browser, Laptop, Phone, Screen/Monitor)
            let frame_label = match state.frame_style {
                FrameStyleKind::None => state.tr("settings.effects.frameNone", "None"),
                FrameStyleKind::Window => state.tr("settings.effects.frameWindow", "Window"),
                FrameStyleKind::Laptop => state.tr("settings.effects.frameLaptop", "Laptop"),
                FrameStyleKind::Phone => state.tr("settings.effects.framePhone", "Phone"),
                FrameStyleKind::Browser => state.tr("settings.effects.frameMonitor", "Screen"),
            };
            controls.push(PanelControl {
                id: "fx.framestyle.hdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr("settings.effects.style", "Style").to_string(),
                value_label: frame_label.to_string(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 22.0;

            let fw = (iw - 20.0) / 5.0;
            for (i, (style_kind, icon, lbl)) in [
                (FrameStyleKind::None, crate::lucide_data::VectorIcon::SquareDashed, "None"),
                (FrameStyleKind::Window, crate::lucide_data::VectorIcon::AppWindow, "Window"),
                (FrameStyleKind::Laptop, crate::lucide_data::VectorIcon::Laptop, "Laptop"),
                (FrameStyleKind::Phone, crate::lucide_data::VectorIcon::Smartphone, "Phone"),
                (FrameStyleKind::Browser, crate::lucide_data::VectorIcon::Monitor, "Screen"),
            ]
            .iter()
            .enumerate()
            {
                controls.push(PanelControl {
                    id: format!("fx.frame.{i}"),
                    rect: RectF { x: ix + (i as f32) * (fw + 5.0), y, width: fw, height: 34.0 },
                    kind: PanelControlKind::PillButton,
                    label: (*lbl).to_string(),
                    value_label: String::new(),
                    active: state.frame_style == *style_kind,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::FrameTile(*icon),
                    action: InspectorControlAction::SetFrameStyle(*style_kind),
                });
            }
            y += 42.0;

            if state.frame_style != FrameStyleKind::None {
                controls.push(PanelControl {
                    id: "fx.frametheme.hdr".into(),
                    rect: RectF { x: ix, y, width: iw, height: 18.0 },
                    kind: PanelControlKind::SectionHeader,
                    label: state.tr("settings.effects.frameTheme", "Frame theme").to_string(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::None,
                });
                y += 20.0;
                let btw = (iw - 6.0) / 2.0;
                for (i, (ft, lbl)) in [
                    (FrameThemeKind::Dark, state.tr("editor.topbar.dark", "Dark")),
                    (FrameThemeKind::Light, state.tr("editor.topbar.light", "Light")),
                ]
                .iter()
                .enumerate()
                {
                    controls.push(PanelControl {
                        id: format!("fx.ftheme.{i}"),
                        rect: RectF { x: ix + (i as f32) * (btw + 6.0), y, width: btw, height: 26.0 },
                        kind: PanelControlKind::PillButton,
                        label: (*lbl).to_string(),
                        value_label: String::new(),
                        active: state.frame_theme == *ft,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::SetFrameTheme(*ft),
                    });
                }
                y += 34.0;
            }

            // Shadow section
            controls.push(PanelControl {
                id: "fx.shadow.hdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr("settings.effects.shadow", "Shadow").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 20.0;
            let shw = (iw - 15.0) / 4.0;
            for (i, (sh, key, fb)) in [
                (ShadowLevelKind::None, "settings.effects.shadowNone", "None"),
                (ShadowLevelKind::Light, "settings.effects.shadowLight", "Light"),
                (ShadowLevelKind::Medium, "settings.effects.shadowMedium", "Medium"),
                (ShadowLevelKind::Strong, "settings.effects.shadowStrong", "Strong"),
            ]
            .iter()
            .enumerate()
            {
                controls.push(PanelControl {
                    id: format!("fx.shadow.{i}"),
                    rect: RectF { x: ix + (i as f32) * (shw + 5.0), y, width: shw, height: 25.0 },
                    kind: PanelControlKind::PillButton,
                    label: state.tr(key, fb).to_string(),
                    value_label: String::new(),
                    active: state.shadow_level == *sh,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::SetShadowLevel(*sh),
                });
            }
            y += 34.0;

            // Padding slider (0..100%) — conditional `↺` reset when modified off default (50%)
            let pad_modified = (state.padding_pct - 50.0).abs() > 0.5;
            controls.push(PanelControl {
                id: "fx.padding".into(),
                rect: RectF {
                    x: ix,
                    y,
                    width: if pad_modified { iw - 24.0 } else { iw },
                    height: 34.0,
                },
                kind: PanelControlKind::Slider,
                label: state.tr("settings.effects.padding", "Padding").to_string(),
                value_label: format!("{}%", state.padding_pct.round() as i32),
                active: false,
                slider_frac: (state.padding_pct / 100.0).clamp(0.0, 1.0),
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::SetPadding(state.padding_pct),
            });
            if pad_modified {
                controls.push(PanelControl {
                    id: "fx.padding.reset".into(),
                    rect: RectF { x: ix + iw - 20.0, y: y - 1.0, width: 20.0, height: 20.0 },
                    kind: PanelControlKind::PillButton,
                    label: "Reset padding".into(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::ResetIconButton,
                    action: InspectorControlAction::SetPadding(50.0),
                });
            }
            y += 40.0;

            // Roundness slider (shown when padding > 0 or framed) — conditional `↺` reset off default (12px)
            if state.padding_pct > 0.0 || state.frame_style != FrameStyleKind::None {
                let rnd_modified = (state.roundness_px - 12.0).abs() > 0.5;
                controls.push(PanelControl {
                    id: "fx.roundness".into(),
                    rect: RectF {
                        x: ix,
                        y,
                        width: if rnd_modified { iw - 24.0 } else { iw },
                        height: 34.0,
                    },
                    kind: PanelControlKind::Slider,
                    label: state.tr("settings.effects.roundness", "Roundness").to_string(),
                    value_label: format!("{}px", state.roundness_px.round() as i32),
                    active: false,
                    slider_frac: (state.roundness_px / 48.0).clamp(0.0, 1.0),
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::SetRoundness(state.roundness_px),
                });
                if rnd_modified {
                    controls.push(PanelControl {
                        id: "fx.roundness.reset".into(),
                        rect: RectF { x: ix + iw - 20.0, y: y - 1.0, width: 20.0, height: 20.0 },
                        kind: PanelControlKind::PillButton,
                        label: "Reset roundness".into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::ResetIconButton,
                        action: InspectorControlAction::SetRoundness(12.0),
                    });
                }
                y += 40.0;
            }

            // Motion section
            controls.push(PanelControl {
                id: "fx.motionblur.hdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr("settings.effects.motion", "Motion").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 20.0;
            let mb_modified = state.motion_blur_pct > 0.5;
            controls.push(PanelControl {
                id: "fx.motionblur".into(),
                rect: RectF {
                    x: ix,
                    y,
                    width: if mb_modified { iw - 24.0 } else { iw },
                    height: 34.0,
                },
                kind: PanelControlKind::Slider,
                label: state.tr("settings.effects.motionBlur", "Motion blur").to_string(),
                value_label: format!("{}%", state.motion_blur_pct.round() as i32),
                active: false,
                slider_frac: (state.motion_blur_pct / 100.0).clamp(0.0, 1.0),
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::SetMotionBlur(state.motion_blur_pct),
            });
            if mb_modified {
                controls.push(PanelControl {
                    id: "fx.motionblur.reset".into(),
                    rect: RectF { x: ix + iw - 20.0, y: y - 1.0, width: 20.0, height: 20.0 },
                    kind: PanelControlKind::PillButton,
                    label: "Reset motion blur".into(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::ResetIconButton,
                    action: InspectorControlAction::SetMotionBlur(0.0),
                });
            }
            y += 44.0;

            // Color Grade (LUT) section (`fx.color_lut`, issue #1869)
            let lut_active = state.lut_preset != openscreen_core::lut::LUT_PRESET_NONE
                || state.lut_custom_path.is_some();
            controls.push(PanelControl {
                id: "fx.colorLut.hdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr("settings.effects.colorGrade", "Color grade (LUT)").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 22.0;

            let lut_display = if let Some(cp) = state.lut_custom_path.as_deref() {
                std::path::Path::new(cp)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or(cp)
                    .to_owned()
            } else if let Some(spec) = openscreen_core::lut::builtin_lut_spec(&state.lut_preset) {
                state.tr(spec.i18n_key, spec.label).to_string()
            } else {
                state.tr("settings.effects.lutNone", "None").to_string()
            };

            controls.push(PanelControl {
                id: "fx.colorLut.preset".into(),
                rect: RectF { x: ix, y, width: iw, height: 32.0 },
                kind: PanelControlKind::PillButton,
                label: lut_display,
                value_label: "▾".into(),
                active: state
                    .open_dropdown
                    .as_ref()
                    .is_some_and(|d| d.kind == DropdownKind::ColorLut),
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::OpenDropdown(DropdownKind::ColorLut),
            });
            y += 38.0;

            let import_w = if lut_active { (iw - 6.0) * 0.66 } else { iw };
            controls.push(PanelControl {
                id: "fx.colorLut.import".into(),
                rect: RectF { x: ix, y, width: import_w, height: 30.0 },
                kind: PanelControlKind::PillButton,
                label: state.tr("settings.effects.lutImportCube", "Import .cube…").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::ImportCustomLut,
            });
            if lut_active {
                let reset_w = (iw - 6.0) - import_w;
                controls.push(PanelControl {
                    id: "fx.colorLut.reset".into(),
                    rect: RectF { x: ix + import_w + 6.0, y, width: reset_w, height: 30.0 },
                    kind: PanelControlKind::PillButton,
                    label: state.tr("settings.effects.lutReset", "Reset").to_string(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::ResetColorLut,
                });
            }
            y += 38.0;

            if lut_active {
                let int_modified = state.lut_intensity_pct < 99.5;
                controls.push(PanelControl {
                    id: "fx.colorLut.intensity".into(),
                    rect: RectF {
                        x: ix,
                        y,
                        width: if int_modified { iw - 24.0 } else { iw },
                        height: 34.0,
                    },
                    kind: PanelControlKind::Slider,
                    label: state.tr("settings.effects.lutIntensity", "Intensity").to_string(),
                    value_label: format!("{}%", state.lut_intensity_pct.round() as i32),
                    active: false,
                    slider_frac: (state.lut_intensity_pct / 100.0).clamp(0.0, 1.0),
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::SetLutIntensity(state.lut_intensity_pct),
                });
                if int_modified {
                    controls.push(PanelControl {
                        id: "fx.colorLut.intensity.reset".into(),
                        rect: RectF { x: ix + iw - 20.0, y: y - 1.0, width: 20.0, height: 20.0 },
                        kind: PanelControlKind::PillButton,
                        label: "Reset LUT intensity".into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::ResetIconButton,
                        action: InspectorControlAction::SetLutIntensity(100.0),
                    });
                }
                y += 42.0;
            }
        }
        InspectorFacet::Layout => {
            // Exact v2.5.0 `11_inspector_camera_top.png` & `12_inspector_camera_cutout_bottom.png`:
            // x=[1060..1315] (w=255), y_top=150, inline `Preset  Picture in picture`, icon-only 38px tiles
            let ix = panel.x + 20.0;
            let iw = (panel.width - 52.0).max(160.0);
            y = body_rect.y + 18.0;

            let has_layout_changes = openscreen_core::layout_regions::has_layout_lane(&state.doc);
            let layout_runs = openscreen_core::layout_regions::layout_runs(&state.doc);
            let active_passage = if has_layout_changes {
                layout_runs
                    .iter()
                    .find(|r| state.timeline_sec >= r.start && state.timeline_sec < r.end)
                    .or_else(|| {
                        layout_runs
                            .last()
                            .filter(|r| (state.timeline_sec - r.end).abs() <= 0.05)
                    })
            } else {
                None
            };
            let effective_core_preset = active_passage
                .map(|r| r.member.preset)
                .unwrap_or_else(|| cam_preset_to_core(state.cam_layout_preset));
            let effective_preset = core_to_cam_preset(effective_core_preset);
            let effective_pip_anchor = active_passage
                .and_then(|r| {
                    openscreen_core::layout_regions::effective_pip_anchor(&state.doc, &r.member)
                })
                .or_else(|| {
                    (effective_core_preset == openscreen_core::document::LayoutPreset::PictureInPicture)
                        .then(|| cam_anchor_to_core(state.cam_anchor))
                });
            let active_tile = openscreen_core::layout_regions::LayoutTile::from_preset_and_anchor(
                effective_core_preset,
                effective_pip_anchor,
            );
            let passage_has_cam = if let Some(p) = active_passage {
                openscreen_core::layout_regions::span_has_camera(&state.doc, p.start, p.end)
            } else {
                state.doc.timeline.clips.is_empty()
                    || state.doc.assets.iter().any(|a| {
                        a.camera_track
                            .as_ref()
                            .is_some_and(|c| c.visible && !c.source_path.trim().is_empty())
                    })
            };
            let preset_friendly =
                layout_choice_display_name(state, effective_preset, effective_pip_anchor);
            controls.push(PanelControl {
                id: "lay.preset.hdr".into(),
                rect: RectF { x: ix + 10.0, y, width: iw - 10.0, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr("settings.layout.preset", "Preset").to_string(),
                value_label: preset_friendly,
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::InlineSectionHeader,
                action: InspectorControlAction::None,
            });
            y += 27.0;
            let scope_lbl = if let Some(p) = active_passage {
                format_layout_from_until(state, p.start, p.end)
            } else {
                state
                    .tr_bi("timeline.layouts.wholeVideo", "Entire video", "Toute la vidéo")
                    .to_string()
            };
            controls.push(PanelControl {
                id: "lay.preset.scope".into(),
                rect: RectF { x: ix, y, width: iw, height: 16.0 },
                kind: PanelControlKind::SectionHeader,
                label: scope_lbl,
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 21.0;
            let tile_gap = 6.0_f32;
            let pw = (iw - tile_gap * 3.0) / 4.0;
            let ph = 38.0_f32;
            for (idx, tile) in openscreen_core::layout_regions::LAYOUT_TILES
                .iter()
                .enumerate()
            {
                let col = (idx % 4) as f32;
                let row = (idx / 4) as f32;
                let unavailable =
                    !passage_has_cam && tile.preset() != openscreen_core::document::LayoutPreset::NoWebcam;
                let act = if unavailable {
                    InspectorControlAction::None
                } else if let Some(p) = active_passage {
                    InspectorControlAction::SetLayoutSegmentTile {
                        segment_id: p.ids[0].clone(),
                        tile: *tile,
                    }
                } else {
                    InspectorControlAction::SetCamLayoutTile(*tile)
                };
                controls.push(PanelControl {
                    id: format!("lay.preset.{idx}"),
                    rect: RectF {
                        x: ix + col * (pw + tile_gap),
                        y: y + row * (ph + tile_gap),
                        width: pw,
                        height: ph,
                    },
                    kind: PanelControlKind::LayoutPresetTile,
                    label: layout_tile_short_label(state, *tile),
                    value_label: String::new(),
                    active: active_tile == Some(*tile),
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: if unavailable {
                        ControlVisual::LayoutTileDisabled(*tile)
                    } else {
                        ControlVisual::LayoutTile(*tile)
                    },
                    action: act,
                });
            }
            y += ph * 2.0 + tile_gap + 19.0;

            if !passage_has_cam {
                controls.push(PanelControl {
                    id: "lay.noCam".into(),
                    rect: RectF { x: ix, y, width: iw, height: 34.0 },
                    kind: PanelControlKind::SectionHeader,
                    label: state
                        .tr_bi(
                            "timeline.layouts.noWebcamTrack",
                            "No webcam track in this clip.",
                            "Aucune piste webcam dans ce clip.",
                        )
                        .to_string(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::DashedNotice,
                    action: InspectorControlAction::None,
                });
                y += 44.0;
            }

            if effective_preset != CamLayoutPreset::NoWebcam {
                let is_pip = effective_preset == CamLayoutPreset::PictureInPicture;
                let inner_x = ix + 10.0;
                let inner_w = (iw - 10.0).max(160.0);
                controls.push(PanelControl {
                    id: "lay.wc.hdr".into(),
                    rect: RectF { x: inner_x, y, width: inner_w, height: 18.0 },
                    kind: PanelControlKind::SectionHeader,
                    label: "Webcam settings · entire video".into(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::None,
                });
                y += 32.0;

                // 2. Mirror webcam & Shrink on zoom (exact Legacy y=287, y=341)
                controls.push(PanelControl {
                    id: "lay.mirror".into(),
                    rect: RectF { x: inner_x, y, width: inner_w, height: 34.0 },
                    kind: PanelControlKind::ToggleRow,
                    label: state.tr("settings.layout.mirrorWebcam", "Mirror webcam").to_string(),
                    value_label: if state.cam_mirror { "On" } else { "Off" }.into(),
                    active: state.cam_mirror,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::ToggleCamMirror,
                });
                y += 54.0;

                controls.push(PanelControl {
                    id: "lay.reactive".into(),
                    rect: RectF { x: inner_x, y, width: inner_w, height: 34.0 },
                    kind: PanelControlKind::ToggleRow,
                    label: state.tr_bi("settings.layout.reactiveZoom", "Shrink on zoom", "Réduire au zoom").to_string(),
                    value_label: if state.cam_reactive_zoom { "On" } else { "Off" }.into(),
                    active: state.cam_reactive_zoom,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::ToggleCamReactiveZoom,
                });
                y += 34.0;
                controls.push(PanelControl {
                    id: "lay.reactive.hint".into(),
                    rect: RectF { x: inner_x, y, width: inner_w, height: 16.0 },
                    kind: PanelControlKind::SectionHeader,
                    label: state
                        .tr_bi(
                            "settings.layout.reactiveZoomHint",
                            "Applies to Picture-in-Picture only",
                            "Valable uniquement pour le picture-in-picture",
                        )
                        .to_string(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::None,
                });
                y += 22.0;

                if is_pip {
                    // 3. Shadow (exact Legacy y=395, pills y=417..448)
                    if state.cam_bg_mode != CamBackgroundMode::Transparent {
                        controls.push(PanelControl {
                            id: "lay.shadow.hdr".into(),
                            rect: RectF { x: inner_x, y, width: inner_w, height: 18.0 },
                            kind: PanelControlKind::SectionHeader,
                            label: state.tr("settings.effects.shadow", "Shadow").to_string(),
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::None,
                        });
                        y += 22.0;
                        let sw = (inner_w - 15.0) / 4.0;
                        for (si, (lvl, lbl)) in [
                            (ShadowLevelKind::None, "None"),
                            (ShadowLevelKind::Light, "Light"),
                            (ShadowLevelKind::Medium, "Medium"),
                            (ShadowLevelKind::Strong, "Strong"),
                        ]
                        .iter()
                        .enumerate()
                        {
                            controls.push(PanelControl {
                                id: format!("lay.shadow.{si}"),
                                rect: RectF {
                                    x: inner_x + (si as f32) * (sw + 5.0),
                                    y,
                                    width: sw,
                                    height: 31.0,
                                },
                                kind: PanelControlKind::PillButton,
                                label: (*lbl).to_string(),
                                value_label: String::new(),
                                active: state.cam_shadow_level == *lvl,
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::Default,
                                action: InspectorControlAction::SetCamShadow(*lvl),
                            });
                        }
                        y += 42.0;
                    }

                    // 4. Camera shape (`Square` | `Original`)
                    controls.push(PanelControl {
                        id: "lay.shape.hdr".into(),
                        rect: RectF { x: ix, y, width: iw, height: 18.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: state.tr_bi("settings.layout.cameraShape", "Camera shape", "Forme caméra").to_string(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                    y += 22.0;
                    let shw = (iw - 8.0) * 0.5;
                    for (si, (shape, lbl)) in [
                        (CamMaskShape::Square, state.tr_bi("settings.layout.shapeSquare", "Square", "Carré")),
                        (CamMaskShape::Rectangle, state.tr_bi("settings.layout.shapeOriginal", "Original", "Original")),
                    ]
                    .iter()
                    .enumerate()
                    {
                        controls.push(PanelControl {
                            id: format!("lay.shape.{si}"),
                            rect: RectF {
                                x: ix + (si as f32) * (shw + 8.0),
                                y,
                                width: shw,
                                height: 32.0,
                            },
                            kind: PanelControlKind::PillButton,
                            label: (*lbl).to_string(),
                            value_label: String::new(),
                            active: state.cam_mask_shape == *shape,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::CamShape(*shape),
                            action: InspectorControlAction::SetCamShape(*shape),
                        });
                    }
                    y += 40.0;

                    // 5. Roundness & Size sliders
                    controls.push(PanelControl {
                        id: "lay.roundness".into(),
                        rect: RectF { x: ix, y, width: iw, height: 34.0 },
                        kind: PanelControlKind::Slider,
                        label: state.tr("settings.effects.roundness", "Roundness").to_string(),
                        value_label: format!("{}%", state.cam_roundness_pct.round() as i32),
                        active: false,
                        slider_frac: (state.cam_roundness_pct / 100.0).clamp(0.0, 1.0),
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::SetCamRoundness(state.cam_roundness_pct),
                    });
                    y += 42.0;

                    controls.push(PanelControl {
                        id: "lay.size".into(),
                        rect: RectF { x: ix, y, width: iw, height: 34.0 },
                        kind: PanelControlKind::Slider,
                        label: state.tr("settings.layout.webcamSize", "Size").to_string(),
                        value_label: format!("{}%", state.cam_size_pct.round() as i32),
                        active: false,
                        slider_frac: ((state.cam_size_pct - 12.0) / 38.0).clamp(0.0, 1.0),
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::SetCamSize(state.cam_size_pct),
                    });
                    y += 44.0;

                    // 6. Position 3x3 anchor grid
                    controls.push(PanelControl {
                        id: "lay.anchor.hdr".into(),
                        rect: RectF { x: ix, y, width: iw, height: 18.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: state.tr("settings.layout.webcamPosition", "Position").to_string(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                    y += 22.0;
                    let cell_w = ((iw - 12.0) / 3.0).min(56.0);
                    let cell_h = 26.0_f32;
                    let grid_w = cell_w * 3.0 + 12.0;
                    let gx0 = ix + (iw - grid_w) * 0.5;
                    let anchor_slots: [(usize, usize, Option<CamAnchorKind>); 9] = [
                        (0, 0, Some(CamAnchorKind::TopLeft)),
                        (1, 0, Some(CamAnchorKind::Top)),
                        (2, 0, Some(CamAnchorKind::TopRight)),
                        (0, 1, Some(CamAnchorKind::Left)),
                        (1, 1, None),
                        (2, 1, Some(CamAnchorKind::Right)),
                        (0, 2, Some(CamAnchorKind::BottomLeft)),
                        (1, 2, Some(CamAnchorKind::Bottom)),
                        (2, 2, Some(CamAnchorKind::BottomRight)),
                    ];
                    for (col, row, maybe_anchor) in anchor_slots {
                        let cx = gx0 + (col as f32) * (cell_w + 6.0);
                        let cy = y + (row as f32) * (cell_h + 5.0);
                        if let Some(anc) = maybe_anchor {
                            let active_anchor = effective_pip_anchor
                                .map(core_to_cam_anchor)
                                .unwrap_or(state.cam_anchor);
                            controls.push(PanelControl {
                                id: format!("lay.anchor.{}", anc.as_str()),
                                rect: RectF { x: cx, y: cy, width: cell_w, height: cell_h },
                                kind: PanelControlKind::AnchorCell,
                                label: anc.as_str().into(),
                                value_label: String::new(),
                                active: active_anchor == anc,
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::CamAnchor(anc),
                                action: InspectorControlAction::SetCamAnchor(anc),
                            });
                        }
                    }
                    y += cell_h * 3.0 + 20.0;
                }

                // 7. Camera background (AI ONNX OR GPU Green screen inside the exact same Cutout/Blur/Custom section — `#1321`)
                {
                controls.push(PanelControl {
                    id: "lay.bg.hdr".into(),
                    rect: RectF { x: ix, y, width: iw, height: 18.0 },
                    kind: PanelControlKind::SectionHeader,
                    label: state
                        .tr_bi("settings.layout.webcamBackground", "Camera background", "Arrière-plan caméra")
                        .to_string(),
                    value_label: String::new(),
                    active: state.onnx_ready || state.cam_keying_method == "chromakey",
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::None,
                });
                y += 22.0;
                let bw = (iw - 15.0) / 4.0;
                for (bi, (mode, key, fb)) in [
                    (CamBackgroundMode::None, "settings.layout.bgModes.none", "Original"),
                    (CamBackgroundMode::Transparent, "settings.layout.bgModes.transparent", "Cutout"),
                    (CamBackgroundMode::Blur, "settings.layout.bgModes.blur", "Blur"),
                    (CamBackgroundMode::Custom, "settings.layout.bgModes.custom", "Custom"),
                ]
                .iter()
                .enumerate()
                {
                    controls.push(PanelControl {
                        id: format!("lay.bg.{bi}"),
                        rect: RectF {
                            x: ix + (bi as f32) * (bw + 5.0),
                            y,
                            width: bw,
                            height: 48.0,
                        },
                        kind: PanelControlKind::CamBgModeTile,
                        label: state.tr(key, fb).to_string(),
                        value_label: String::new(),
                        active: state.cam_bg_mode == *mode,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::CamBgMode(*mode),
                        action: InspectorControlAction::SetCamBgMode(*mode),
                    });
                }
                y += 56.0;

                // Tiny `AI | Green screen` keying toggle inside Cutout / Blur / Custom (`#1321`)
                if state.cam_bg_mode != CamBackgroundMode::None {
                    let kw = (iw - 6.0) * 0.5;
                    let is_chroma = state.cam_keying_method == "chromakey";
                    controls.push(PanelControl {
                        id: "lay.bg.keying.ai".into(),
                        rect: RectF { x: ix, y, width: kw, height: 26.0 },
                        kind: PanelControlKind::SegmentedTab,
                        label: state.tr("settings.layout.keyingAi", "AI").to_string(),
                        value_label: String::new(),
                        active: !is_chroma,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: if state.onnx_ready {
                            InspectorControlAction::SetCamKeyingMethod("ai")
                        } else {
                            InspectorControlAction::None
                        },
                    });
                    controls.push(PanelControl {
                        id: "lay.bg.keying.chromakey".into(),
                        rect: RectF { x: ix + kw + 6.0, y, width: kw, height: 26.0 },
                        kind: PanelControlKind::SegmentedTab,
                        label: state
                            .tr("settings.layout.keyingGreenScreen", "Green screen")
                            .to_string(),
                        value_label: String::new(),
                        active: is_chroma,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::SetCamKeyingMethod("chromakey"),
                    });
                    y += 32.0;

                    if is_chroma {
                        // Minimal Key color swatches (Green / Blue / Magenta) + Sensitivity slider ONLY
                        let swatches: [(&str, u32); 3] = [
                            ("#00FF00", 0x00ff00),
                            ("#0000FF", 0x0000ff),
                            ("#FF00FF", 0xff00ff),
                        ];
                        let sw_w = 24.0_f32;
                        controls.push(PanelControl {
                            id: "lay.bg.chroma.colorHdr".into(),
                            rect: RectF { x: ix, y: y + 3.0, width: (iw - 96.0).max(60.0), height: 20.0 },
                            kind: PanelControlKind::SectionHeader,
                            label: state
                                .tr("settings.layout.webcamChromaKeyColor", "Key color")
                                .to_string(),
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::None,
                        });
                        for (ci, &(hex_str, hex_u32)) in swatches.iter().enumerate() {
                            let sx = ix + iw - (3 - ci) as f32 * (sw_w + 6.0) + 6.0;
                            controls.push(PanelControl {
                                id: format!("lay.bg.chroma.color.{ci}"),
                                rect: RectF { x: sx, y, width: sw_w, height: 24.0 },
                                kind: PanelControlKind::Swatch,
                                label: hex_str.to_string(),
                                value_label: String::new(),
                                active: state.cam_chroma_color.eq_ignore_ascii_case(hex_str),
                                slider_frac: 0.0,
                                swatch_colors: Some([hex_u32, hex_u32]),
                                visual: ControlVisual::SolidSwatch(hex_u32),
                                action: InspectorControlAction::SetCamChromaColor(hex_str.to_string()),
                            });
                        }
                        y += 30.0;
                        controls.push(PanelControl {
                            id: "lay.bg.chroma.sensitivity".into(),
                            rect: RectF { x: ix, y, width: iw, height: 34.0 },
                            kind: PanelControlKind::Slider,
                            label: state
                                .tr("settings.layout.webcamChromaKeySensitivity", "Sensitivity")
                                .to_string(),
                            value_label: format!("{}%", state.cam_chroma_sensitivity_pct.round() as i32),
                            active: false,
                            slider_frac: (state.cam_chroma_sensitivity_pct / 100.0).clamp(0.0, 1.0),
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::SetCamChromaSensitivity(
                                state.cam_chroma_sensitivity_pct,
                            ),
                        });
                        y += 40.0;
                    }
                }

                if state.cam_bg_mode == CamBackgroundMode::Blur {
                    controls.push(PanelControl {
                        id: "lay.bg.blur".into(),
                        rect: RectF { x: ix, y, width: iw, height: 34.0 },
                        kind: PanelControlKind::Slider,
                        label: state.tr_bi("settings.layout.blurIntensity", "Blur intensity", "Intensité du flou").to_string(),
                        value_label: format!("{}%", state.cam_blur_intensity_pct.round() as i32),
                        active: false,
                        slider_frac: (state.cam_blur_intensity_pct / 100.0).clamp(0.0, 1.0),
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::SetCamBlurIntensity(state.cam_blur_intensity_pct),
                    });
                    y += 40.0;
                } else if state.cam_bg_mode == CamBackgroundMode::Custom {
                    // Full 3-tab Image | Gradient | Color picker + Custom ColorField (`#229`, matching `RightPanes.tsx`)
                    let tab_w = (iw - 8.0) / 3.0;
                    for (ti, (tab, key, fb, fr)) in [
                        (BgTabKind::Image, "settings.background.image", "Image", "Image"),
                        (BgTabKind::Gradient, "settings.background.gradient", "Gradient", "Dégradé"),
                        (BgTabKind::Color, "settings.background.color", "Color", "Couleur"),
                    ]
                    .iter()
                    .enumerate()
                    {
                        controls.push(PanelControl {
                            id: format!("lay.bg.tab.{ti}"),
                            rect: RectF {
                                x: ix + (ti as f32) * (tab_w + 4.0),
                                y,
                                width: tab_w,
                                height: 26.0,
                            },
                            kind: PanelControlKind::SegmentedTab,
                            label: state.tr_bi(key, fb, fr).to_string(),
                            value_label: String::new(),
                            active: state.cam_bg_tab == *tab,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::SetCamBgTab(*tab),
                        });
                    }
                    y += 34.0;

                    let cols = 5usize;
                    let gap = 6.0_f32;
                    let sw = (iw - gap * ((cols - 1) as f32)) / (cols as f32);
                    let sh = 28.0_f32;
                    match state.cam_bg_tab {
                        BgTabKind::Image => {
                            let img_lbl = if !state.cam_custom_bg.is_empty()
                                && !state.cam_custom_bg.starts_with('#')
                                && !state.cam_custom_bg.starts_with("linear-gradient(")
                            {
                                state
                                    .cam_custom_bg
                                    .rsplit(['\\', '/'])
                                    .next()
                                    .unwrap_or("Custom image")
                                    .to_string()
                            } else {
                                String::new()
                            };
                            controls.push(PanelControl {
                                id: "lay.bg.chooseImg".into(),
                                rect: RectF { x: ix, y, width: iw, height: 28.0 },
                                kind: PanelControlKind::PillButton,
                                label: state
                                    .tr_bi(
                                        "settings.layout.chooseBgImage",
                                        "Choose image...",
                                        "Choisir une image...",
                                    )
                                    .to_string(),
                                value_label: img_lbl,
                                active: !state.cam_custom_bg.is_empty()
                                    && !state.cam_custom_bg.starts_with('#')
                                    && !state.cam_custom_bg.starts_with("linear-gradient(")
                                    && !state.cam_custom_bg.starts_with("/wallpapers/"),
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::UploadPlus,
                                action: InspectorControlAction::UploadCustomCamBg,
                            });
                            y += 34.0;
                            for (idx, wp_num) in (1u8..=10u8).enumerate() {
                                let col = idx % cols;
                                let row = idx / cols;
                                let suffix = format!("/wallpaper{wp_num}.jpg");
                                controls.push(PanelControl {
                                    id: format!("lay.bg.wp.{wp_num}"),
                                    rect: RectF {
                                        x: ix + (col as f32) * (sw + gap),
                                        y: y + (row as f32) * (sh + gap),
                                        width: sw,
                                        height: sh,
                                    },
                                    kind: PanelControlKind::Swatch,
                                    label: format!("Wallpaper {wp_num}"),
                                    value_label: String::new(),
                                    active: state.cam_custom_bg.ends_with(&suffix),
                                    slider_frac: 0.0,
                                    swatch_colors: None,
                                    visual: ControlVisual::WallpaperThumb(wp_num),
                                    action: InspectorControlAction::SelectCamWallpaperNum(wp_num),
                                });
                            }
                            y += 2.0 * (sh + gap) + 4.0;
                        }
                        BgTabKind::Gradient => {
                            for (idx, &(css, c1, c2)) in GRAD_PRESETS.iter().enumerate() {
                                let col = idx % cols;
                                let row = idx / cols;
                                controls.push(PanelControl {
                                    id: format!("lay.bg.grad.{idx}"),
                                    rect: RectF {
                                        x: ix + (col as f32) * (sw + gap),
                                        y: y + (row as f32) * (sh + gap),
                                        width: sw,
                                        height: sh,
                                    },
                                    kind: PanelControlKind::Swatch,
                                    label: format!("Gradient {}", idx + 1),
                                    value_label: String::new(),
                                    active: state.cam_custom_bg == css,
                                    slider_frac: 0.0,
                                    swatch_colors: Some([c1, c2]),
                                    visual: ControlVisual::GradientSwatch(c1, c2),
                                    action: InspectorControlAction::SelectCamGradientPreset(idx),
                                });
                            }
                            let rows = GRAD_PRESETS.len().div_ceil(cols).max(1);
                            y += (rows as f32) * (sh + gap) + 6.0;
                            let (_, c1, c2) =
                                parse_css_gradient_stops_and_angle(&state.cam_custom_bg)
                                    .unwrap_or((135.0, 0x10b981, 0x0f766e));
                            let picker_open = state
                                .color_picker
                                .as_ref()
                                .is_some_and(|cp| cp.target == ColorPickerTarget::CamBgGradient);
                            controls.push(PanelControl {
                                id: "lay.bg.grad.custom.lbl".into(),
                                rect: RectF {
                                    x: ix,
                                    y: y + 8.0,
                                    width: (iw - 54.0).max(60.0),
                                    height: 18.0,
                                },
                                kind: PanelControlKind::SectionHeader,
                                label: state
                                    .tr_bi("settings.background.custom", "Custom", "Personnalisé")
                                    .to_string(),
                                value_label: String::new(),
                                active: false,
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::Default,
                                action: InspectorControlAction::None,
                            });
                            controls.push(PanelControl {
                                id: "lay.bg.grad.custom".into(),
                                rect: RectF {
                                    x: ix + iw - 44.0,
                                    y,
                                    width: 44.0,
                                    height: 34.0,
                                },
                                kind: PanelControlKind::Swatch,
                                label: state
                                    .tr_bi(
                                        "settings.background.custom",
                                        "Custom gradient",
                                        "Dégradé personnalisé",
                                    )
                                    .to_string(),
                                value_label: String::new(),
                                active: picker_open
                                    || (state.cam_custom_bg.trim().starts_with("linear-gradient(")
                                        && !GRAD_PRESETS
                                            .iter()
                                            .any(|(css, _, _)| *css == state.cam_custom_bg)),
                                slider_frac: 0.0,
                                swatch_colors: Some([c1, c2]),
                                visual: ControlVisual::GradientSwatch(c1, c2),
                                action: InspectorControlAction::OpenColorPicker(
                                    ColorPickerTarget::CamBgGradient,
                                ),
                            });
                            y += 42.0;
                        }
                        BgTabKind::Color => {
                            let c_cols = 8usize;
                            let c_sw = (iw - 5.0 * ((c_cols - 1) as f32)) / (c_cols as f32);
                            for (si, &(hex_str, hex_u32)) in COLOR_PALETTE.iter().enumerate() {
                                let col = si % c_cols;
                                let row = si / c_cols;
                                controls.push(PanelControl {
                                    id: format!("lay.bg.swatch.{si}"),
                                    rect: RectF {
                                        x: ix + (col as f32) * (c_sw + 5.0),
                                        y: y + (row as f32) * 27.0,
                                        width: c_sw,
                                        height: 22.0,
                                    },
                                    kind: PanelControlKind::Swatch,
                                    label: hex_str.to_string(),
                                    value_label: String::new(),
                                    active: state.cam_custom_bg.eq_ignore_ascii_case(hex_str),
                                    slider_frac: 0.0,
                                    swatch_colors: Some([hex_u32, hex_u32]),
                                    visual: ControlVisual::SolidSwatch(hex_u32),
                                    action: InspectorControlAction::SelectCamSolidColor(si),
                                });
                            }
                            let c_rows = COLOR_PALETTE.len().div_ceil(c_cols).max(1);
                            y += (c_rows as f32) * 27.0 + 4.0;
                            let solid_u = parse_hex_u32(&state.cam_custom_bg).unwrap_or(0x10b981);
                            let picker_open = state
                                .color_picker
                                .as_ref()
                                .is_some_and(|cp| cp.target == ColorPickerTarget::CamBgSolid);
                            controls.push(PanelControl {
                                id: "lay.bg.color.custom.lbl".into(),
                                rect: RectF {
                                    x: ix,
                                    y: y + 8.0,
                                    width: (iw - 54.0).max(60.0),
                                    height: 18.0,
                                },
                                kind: PanelControlKind::SectionHeader,
                                label: state
                                    .tr_bi("settings.background.custom", "Custom", "Personnalisé")
                                    .to_string(),
                                value_label: String::new(),
                                active: false,
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::Default,
                                action: InspectorControlAction::None,
                            });
                            controls.push(PanelControl {
                                id: "lay.bg.color.custom".into(),
                                rect: RectF {
                                    x: ix + iw - 44.0,
                                    y,
                                    width: 44.0,
                                    height: 34.0,
                                },
                                kind: PanelControlKind::Swatch,
                                label: state
                                    .tr_bi(
                                        "settings.background.custom",
                                        "Custom color",
                                        "Couleur personnalisée",
                                    )
                                    .to_string(),
                                value_label: String::new(),
                                active: picker_open
                                    || (state.cam_custom_bg.trim().starts_with('#')
                                        && !COLOR_PALETTE
                                            .iter()
                                            .any(|(h, _)| state.cam_custom_bg.eq_ignore_ascii_case(h))),
                                slider_frac: 0.0,
                                swatch_colors: Some([solid_u, solid_u]),
                                visual: ControlVisual::SolidSwatch(solid_u),
                                action: InspectorControlAction::OpenColorPicker(
                                    ColorPickerTarget::CamBgSolid,
                                ),
                            });
                            y += 42.0;
                        }
                    }
                }
                }

                // 8. Free-aspect webcam crop preview (`#16`, independent edges + corners, no zoom slider)
                let [cx, cy, cw, ch] = state.effective_cam_crop_rect();
                let is_cropped = cx > 0.005 || cy > 0.005 || cw < 0.995 || ch < 0.995;
                let crop_badge = if (cw - ch).abs() > 0.02 {
                    format!(
                        "{}×{}%",
                        (cw * 100.0).round() as i32,
                        (ch * 100.0).round() as i32
                    )
                } else {
                    let zoom_pct = (100.0 / cw.clamp(WEBCAM_FREE_MIN_CROP_SIZE, 1.0)).round() as i32;
                    format!("{zoom_pct}%")
                };
                let hdr_w = if is_cropped { iw - 58.0 } else { iw };
                controls.push(PanelControl {
                    id: "lay.framing.hdr".into(),
                    rect: RectF { x: ix, y, width: hdr_w, height: 18.0 },
                    kind: PanelControlKind::SectionHeader,
                    label: state.tr_bi("settings.layout.webcamCrop", "Webcam crop", "Recadrage webcam").to_string(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::None,
                });
                if is_cropped {
                    controls.push(PanelControl {
                        id: "lay.framing.reset".into(),
                        rect: RectF { x: ix + iw - 52.0, y: y - 2.0, width: 52.0, height: 22.0 },
                        kind: PanelControlKind::PillButton,
                        label: state.tr("common.actions.reset", "Reset").to_string(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ResetCamFraming,
                    });
                }
                y += 22.0;
                let box_h = (iw * 9.0 / 16.0).clamp(112.0, 148.0);
                controls.push(PanelControl {
                    id: "lay.framing.box".into(),
                    rect: RectF { x: ix, y, width: iw, height: box_h },
                    kind: PanelControlKind::WebcamFramingBox,
                    label: String::new(),
                    value_label: crop_badge,
                    active: is_cropped,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::None,
                });
                y += box_h + 8.0;
                controls.push(PanelControl {
                    id: "lay.framing.hint".into(),
                    rect: RectF { x: ix, y, width: iw, height: 30.0 },
                    kind: PanelControlKind::SectionHeader,
                    label: state
                        .tr_bi(
                            "settings.layout.webcamCropHint",
                            "Drag the frame to move it, or an edge/corner to crop.",
                            "Glissez le cadre pour déplacer, ou un bord/coin pour recadrer.",
                        )
                        .to_string(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::None,
                });
                y += 34.0;
            }

            let is_fr = state.locale.starts_with("fr");
            if state.layout_avatar_busy {
                // Engaging studio progress card: 60fps rotating spinner + live timer + real fal.ai steps
                let total_steps = state.layout_avatar_total_steps.clamp(3, 5);
                let step_index = state.layout_avatar_step.clamp(1, total_steps);
                let card_h = 98.0 + (total_steps as f32) * 20.0;
                let elapsed_sec = state
                    .layout_avatar_started
                    .map(|t| t.elapsed().as_secs_f32())
                    .unwrap_or(0.0);
                let mins = (elapsed_sec as u32) / 60;
                let secs = (elapsed_sec as u32) % 60;
                controls.push(PanelControl {
                    id: "lay.av.progressCard".into(),
                    rect: RectF { x: ix, y, width: iw, height: card_h },
                    kind: PanelControlKind::SectionHeader,
                    label: state.layout_avatar_progress.clone(),
                    value_label: format!("{mins}:{secs:02}"),
                    active: true,
                    slider_frac: elapsed_sec,
                    swatch_colors: None,
                    visual: ControlVisual::AvatarGenProgress {
                        step_index,
                        total_steps,
                        from_script: state.layout_avatar_from_script,
                    },
                    action: InspectorControlAction::None,
                });
                y += card_h + 10.0;
                controls.push(PanelControl {
                    id: "lay.av.cancel".into(),
                    rect: RectF { x: ix, y, width: iw, height: 32.0 },
                    kind: PanelControlKind::ActionButton,
                    label: if is_fr { "Annuler la génération" } else { "Cancel generation" }.into(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::DangerOutline,
                    action: InspectorControlAction::CancelLayoutAvatarGen,
                });
                y += 40.0;
            }
        }
        InspectorFacet::Audio => {
            // The volumes of the selected clip, then the enhancement of the voice.
            let ix = panel.x + 30.0;
            let iw = (panel.width - 58.0).max(160.0);
            let compact = body_rect.height < 260.0;
            y = body_rect.y + if compact { 8.0 } else { 28.0 };
            y = push_clip_volumes(state, ix, iw, y, &mut controls);
            controls.push(PanelControl {
                id: "aud.enhance".into(),
                rect: RectF {
                    x: ix,
                    y,
                    width: iw,
                    height: if compact { 28.0 } else { 32.0 },
                },
                kind: PanelControlKind::ToggleRow,
                label: state
                    .tr_bi("settings.audio.voiceEnhance", "Studio AI Voice Enhance", "Amélioration voix IA")
                    .to_string(),
                value_label: if state.voice_enhance_enabled { "On" } else { "Off" }.into(),
                active: state.voice_enhance_enabled,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::ToggleVoiceEnhance,
            });
            y += if compact { 32.0 } else { 38.0 };
            let has_aec_ref = openscreen_core::take_sounds::doc_has_aec_reference(&state.doc);
            controls.push(PanelControl {
                id: "insp.audio.echo_cancellation".into(),
                rect: RectF {
                    x: ix,
                    y,
                    width: iw,
                    height: if compact { 28.0 } else { 32.0 },
                },
                kind: PanelControlKind::ToggleRow,
                label: state
                    .tr_bi(
                        "settings.audio.echoCancellation",
                        "Speaker echo cancellation",
                        "Annulation d’écho haut-parleur",
                    )
                    .to_string(),
                value_label: if state.aec_computing {
                    "…".into()
                } else if state.echo_cancellation_enabled {
                    "On".into()
                } else {
                    "Off".into()
                },
                active: state.echo_cancellation_enabled,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::ToggleEchoCancellation,
            });
            y += if compact { 32.0 } else { 36.0 };
            if !has_aec_ref {
                let hint_text = state
                    .tr_bi(
                        "settings.audio.echoCancellationNoRef",
                        "No system audio reference in this recording",
                        "Aucune référence audio système dans cet enregistrement",
                    )
                    .to_string();
                let hint_h = estimate_wrapped_hint_height(&hint_text, iw, 11.5);
                controls.push(PanelControl {
                    id: "insp.audio.echo_cancellation.hint".into(),
                    rect: RectF { x: ix, y, width: iw, height: hint_h },
                    kind: PanelControlKind::SectionHeader,
                    label: hint_text,
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::None,
                });
                y += hint_h + 6.0;
            } else if state.aec_computing {
                let status_text = state
                    .tr_bi(
                        "settings.audio.echoCancellationProcessing",
                        "Removing speaker echo…",
                        "Suppression de l’écho…",
                    )
                    .to_string();
                let status_h = estimate_wrapped_hint_height(&status_text, iw, 11.5);
                controls.push(PanelControl {
                    id: "insp.audio.echo_cancellation.status".into(),
                    rect: RectF { x: ix, y, width: iw, height: status_h },
                    kind: PanelControlKind::SectionHeader,
                    label: status_text,
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::None,
                });
                y += status_h + 6.0;
            }
            controls.push(PanelControl {
                id: "aud.mix_to_mono".into(),
                rect: RectF {
                    x: ix,
                    y,
                    width: iw,
                    height: if compact { 28.0 } else { 32.0 },
                },
                kind: PanelControlKind::ToggleRow,
                label: state
                    .tr_bi("settings.audio.mixToMono", "Mix stereo to mono", "Mixer stéréo en mono")
                    .to_string(),
                value_label: if state.mix_to_mono { "On" } else { "Off" }.into(),
                active: state.mix_to_mono,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::ToggleMixToMono,
            });
            y += if compact { 32.0 } else { 38.0 };
            controls.push(PanelControl {
                id: "aud.loudness_preset".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state
                    .tr_bi(
                        "settings.audio.loudnessPreset",
                        "Loudness normalization",
                        "Normalisation du volume",
                    )
                    .to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 22.0;
            let pill_h = if compact { 24.0 } else { 28.0 };
            let pill_gap = 5.0;
            let col_w = ((iw - pill_gap) * 0.5).max(70.0);
            for (idx, preset) in openscreen_core::document::LoudnessPreset::ALL
                .iter()
                .copied()
                .enumerate()
            {
                let col = idx % 2;
                let row = idx / 2;
                let is_last_odd = idx + 1 == openscreen_core::document::LoudnessPreset::ALL.len()
                    && col == 0;
                let w = if is_last_odd { iw } else { col_w };
                controls.push(PanelControl {
                    id: format!("aud.loudness_preset.{}", preset.as_str()),
                    rect: RectF {
                        x: ix + (col as f32) * (col_w + pill_gap),
                        y: y + (row as f32) * (pill_h + pill_gap),
                        width: w,
                        height: pill_h,
                    },
                    kind: PanelControlKind::PillButton,
                    label: state
                        .tr_bi(preset.i18n_key(), preset.label_en(), preset.label_fr())
                        .to_string(),
                    value_label: String::new(),
                    active: state.loudness_preset == preset,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::SetLoudnessPreset(preset),
                });
            }
            let preset_rows = openscreen_core::document::LoudnessPreset::ALL
                .len()
                .div_ceil(2) as f32;
            y += preset_rows * (pill_h + pill_gap) + 6.0;
            // An older project can still mute its whole recording. The switch only shows there,
            // to be turned off, and then it is gone.
            if state.mute_recording {
                controls.push(PanelControl {
                    id: "aud.oldMute".into(),
                    rect: RectF { x: ix, y, width: iw, height: if compact { 28.0 } else { 32.0 } },
                    kind: PanelControlKind::ToggleRow,
                    label: state.tr("settings.audio.muteRecording", "Mute recording").to_string(),
                    value_label: "On".into(),
                    active: true,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::ToggleMuteRecording,
                });
                y += if compact { 32.0 } else { 38.0 };
            }
            // Legacy standalone recordings keep their original programme clock and mix controls.
            for take in state.doc.audio_tracks.iter().filter(|t| {
                openscreen_core::audio_live::is_legacy_voiceover(t)
            }) {
                let name = state.tr_bi("settings.audio.legacyTake", "Existing take", "Ancienne prise");
                controls.push(PanelControl {
                    id: format!("aud.take.{}", take.id),
                    rect: RectF { x: ix, y, width: iw, height: 30.0 },
                    kind: PanelControlKind::ActionButton,
                    label: format!("{name} · {:.1} s", take.start_ms / 1000.0),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::InspectLegacyTake(take.id.clone()),
                });
                y += 36.0;
            }
        }
        InspectorFacet::Cursor => {
            // Exact v2.5.0 `14_inspector_cursor.png` (x=[1070..1314], y_top=160, 5-col 43×43 tiles)
            let ix = panel.x + 30.0;
            let iw = (panel.width - 62.0).max(160.0);
            y = body_rect.y + 28.0;
            controls.push(PanelControl {
                id: "cur.show".into(),
                rect: RectF { x: ix, y, width: iw, height: 34.0 },
                kind: PanelControlKind::ToggleRow,
                label: state.tr("settings.cursor.show", "Show cursor").to_string(),
                value_label: if state.cursor_visible { "On" } else { "Off" }.into(),
                active: state.cursor_visible,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::ToggleShowCursor,
            });
            y += 56.0;
            if state.cursor_visible {
                controls.push(PanelControl {
                    id: "cur.autoHide".into(),
                rect: RectF { x: ix, y, width: iw, height: 34.0 },
                kind: PanelControlKind::ToggleRow,
                label: state
                    .tr("settings.cursor.autoHide", "Auto-hide when inactive")
                    .to_string(),
                value_label: if state.cursor_auto_hide { "On" } else { "Off" }.into(),
                active: state.cursor_auto_hide,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::ToggleCursorAutoHide,
            });
            y += 50.0;
            controls.push(PanelControl {
                id: "cur.styleHdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr("settings.cursor.style", "Cursor style").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 24.0;
            let tcols = 5_usize;
            let tgap = 7.0_f32;
            let tw = (iw - (tcols as f32 - 1.0) * tgap) / (tcols as f32);
            let th = tw.clamp(40.0, 46.0);
            for (ti, &(theme_id, theme_label)) in crate::settings_store::CURSOR_THEME_IDS.iter().enumerate() {
                let col = ti % tcols;
                let row = ti / tcols;
                controls.push(PanelControl {
                    id: format!("cur.theme.{theme_id}"),
                    rect: RectF {
                        x: ix + (col as f32) * (tw + tgap),
                        y: y + (row as f32) * (th + tgap),
                        width: tw,
                        height: th,
                    },
                    kind: PanelControlKind::Swatch,
                    label: theme_label.into(),
                    value_label: theme_id.into(),
                    active: state.cursor_theme == theme_id,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::CursorThemeThumb(theme_id),
                    action: InspectorControlAction::SelectCursorTheme(theme_id),
                });
            }
            let trows = crate::settings_store::CURSOR_THEME_IDS.len().div_ceil(tcols);
            y += (trows as f32) * (th + tgap) + 14.0;

            let is_touch_cursor = state.cursor_theme == "touch";
            // Under Touch style (`#1417`), swap `3D cursor` for `Drag trail` and hide pointer-only knobs.
            if is_touch_cursor {
                controls.push(PanelControl {
                    id: "cur.touchTrail".into(),
                    rect: RectF { x: ix, y, width: iw, height: 34.0 },
                    kind: PanelControlKind::ToggleRow,
                    label: state
                        .tr("settings.cursor.touchTrail", "Drag trail")
                        .to_string(),
                    value_label: if state.cursor_touch_trail { "On" } else { "Off" }.into(),
                    active: state.cursor_touch_trail,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::ToggleCursorTouchTrail,
                });
            } else {
                controls.push(PanelControl {
                    id: "cur.3d".into(),
                    rect: RectF { x: ix, y, width: iw, height: 34.0 },
                    kind: PanelControlKind::ToggleRow,
                    label: state.tr("settings.cursor.model3d", "3D cursor").to_string(),
                    value_label: if state.cursor_3d { "On" } else { "Off" }.into(),
                    active: state.cursor_3d,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::ToggleCursor3d,
                });
            }
            y += 56.0;

            controls.push(PanelControl {
                id: "cur.size".into(),
                rect: RectF { x: ix, y, width: iw - 26.0, height: 34.0 },
                kind: PanelControlKind::Slider,
                label: state.tr("settings.cursor.size", "Size").to_string(),
                value_label: format!("{:.2}×", state.cursor_size_pct / 50.0),
                active: false,
                slider_frac: ((state.cursor_size_pct - 25.0) / 275.0).clamp(0.0, 1.0),
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::SetCursorSize(state.cursor_size_pct),
            });
            controls.push(PanelControl {
                id: "cur.size.reset".into(),
                rect: RectF { x: ix + iw - 22.0, y: y + 12.0, width: 22.0, height: 22.0 },
                kind: PanelControlKind::PillButton,
                label: "Reset size".into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::ResetIconButton,
                action: InspectorControlAction::ResetCursorSize,
            });
            y += 42.0;
            controls.push(PanelControl {
                id: "cur.smooth".into(),
                rect: RectF { x: ix, y, width: iw, height: 32.0 },
                kind: PanelControlKind::ToggleRow,
                label: state.tr("settings.cursor.smoothing", "Smoothing").to_string(),
                value_label: if state.cursor_smoothing { "On" } else { "Off" }.into(),
                active: state.cursor_smoothing,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::ToggleCursorSmooth,
            });
            y += 38.0;
            if !is_touch_cursor {
                controls.push(PanelControl {
                    id: "cur.bounce".into(),
                    rect: RectF { x: ix, y, width: iw, height: 32.0 },
                    kind: PanelControlKind::ToggleRow,
                    label: state.tr("settings.cursor.clickBounce", "Click bounce").to_string(),
                    value_label: if state.cursor_click_bounce { "On" } else { "Off" }.into(),
                    active: state.cursor_click_bounce,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::ToggleClickBounce,
                });
                y += 38.0;
            }
            controls.push(PanelControl {
                id: "cur.impact".into(),
                rect: RectF { x: ix, y, width: iw, height: 32.0 },
                kind: PanelControlKind::ToggleRow,
                label: state.tr("settings.cursor.clickImpact", "Click impact").to_string(),
                value_label: if state.click_impact { "On" } else { "Off" }.into(),
                active: state.click_impact,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::ToggleClickImpact,
            });
            y += 42.0;
            if !is_touch_cursor {
                controls.push(PanelControl {
                    id: "cur.blur".into(),
                    rect: RectF { x: ix, y, width: iw - 26.0, height: 34.0 },
                    kind: PanelControlKind::Slider,
                    label: state.tr("settings.cursor.motionBlur", "Motion blur").to_string(),
                    value_label: format!("{}%", state.cursor_motion_blur_pct.round() as i32),
                    active: false,
                    slider_frac: (state.cursor_motion_blur_pct / 100.0).clamp(0.0, 1.0),
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::SetCursorMotionBlur(state.cursor_motion_blur_pct),
                });
                controls.push(PanelControl {
                    id: "cur.blur.reset".into(),
                    rect: RectF { x: ix + iw - 22.0, y: y + 12.0, width: 22.0, height: 22.0 },
                    kind: PanelControlKind::PillButton,
                    label: "Reset blur".into(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::ResetIconButton,
                    action: InspectorControlAction::ResetCursorMotionBlur,
                });
                y += 42.0;
            }
            // CHK-3: Mouse clicks SFX toggle (hidden when !cursor_visible) + conditional Click volume (-24..0 dB) + Cursor types
            controls.push(PanelControl {
                id: "cur.clickSound".into(),
                    rect: RectF { x: ix, y, width: iw, height: 32.0 },
                    kind: PanelControlKind::ToggleRow,
                    label: state.tr("settings.cursor.clickSound", "Mouse clicks").to_string(),
                    value_label: if state.cursor_click_sound { "On" } else { "Off" }.into(),
                    active: state.cursor_click_sound,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::ToggleCursorClickSound,
                });
                y += 38.0;
                if state.cursor_click_sound {
                    let vol_frac = ((state.cursor_click_volume_db + 24.0) / 24.0).clamp(0.0, 1.0);
                    controls.push(PanelControl {
                        id: "cur.clickVol".into(),
                        rect: RectF { x: ix, y, width: iw, height: 34.0 },
                        kind: PanelControlKind::Slider,
                        label: state
                            .tr("settings.cursor.clickSoundVolume", "Click volume")
                            .to_string(),
                        value_label: format!("{:.1} dB", state.cursor_click_volume_db),
                        active: false,
                        slider_frac: vol_frac,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::SetCursorClickVolumeDb(state.cursor_click_volume_db),
                    });
                    y += 42.0;
                }
                if !is_touch_cursor && !state.recorded_cursor_types.is_empty() {
                    controls.push(PanelControl {
                        id: "cur.types.hdr".into(),
                        rect: RectF { x: ix, y, width: iw, height: 18.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: "Cursor types".into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                    y += 22.0;
                    let cols = 3usize;
                    let tw = (iw - 12.0) / (cols as f32);
                    for (ti, shape) in state.recorded_cursor_types.iter().take(9).enumerate() {
                        let col = ti % cols;
                        let row = ti / cols;
                        let kept = !state.cursor_as_arrow.iter().any(|s| s == shape);
                        controls.push(PanelControl {
                            id: format!("cur.type.{shape}"),
                            rect: RectF {
                                x: ix + (col as f32) * (tw + 6.0),
                                y: y + (row as f32) * 30.0,
                                width: tw,
                                height: 26.0,
                            },
                            kind: PanelControlKind::PillButton,
                            label: shape.clone(),
                            value_label: String::new(),
                            active: kept,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::ToggleCursorType(shape.clone()),
                        });
                    }
                    let rows = state.recorded_cursor_types.len().min(9).div_ceil(cols);
                    y += (rows as f32) * 30.0 + 6.0;
                }
            }

            // Keystroke overlay controls (PR #1633, SSOT compositor Preview == Export, non-destructive)
            y += 10.0;
            controls.push(PanelControl {
                id: "cur.keystrokes.hdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state
                    .tr("editor.inspector.keystrokes.title", "Keystrokes")
                    .to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 22.0;
            let ks = &state.keystroke_settings;
            controls.push(PanelControl {
                id: "cur.keystrokes.show".into(),
                rect: RectF { x: ix, y, width: iw, height: 32.0 },
                kind: PanelControlKind::ToggleRow,
                label: state
                    .tr("editor.inspector.keystrokes.show", "Show keystrokes")
                    .to_string(),
                value_label: if ks.show_keystrokes { "On" } else { "Off" }.into(),
                active: ks.show_keystrokes,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::ToggleShowKeystrokes,
            });
            y += 38.0;
            if ks.show_keystrokes {
                use openscreen_core::keystrokes::{KeystrokePosition, KeystrokeSize, KeystrokeTheme};
                controls.push(PanelControl {
                    id: "cur.keystrokes.posHdr".into(),
                    rect: RectF { x: ix, y, width: iw, height: 16.0 },
                    kind: PanelControlKind::SectionHeader,
                    label: state
                        .tr("editor.inspector.keystrokes.position", "Position")
                        .to_string(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::None,
                });
                y += 20.0;
                let pw = (iw - 12.0) / 3.0;
                for (pi, &(pos, lbl)) in [
                    (KeystrokePosition::TopLeft, "Top L"),
                    (KeystrokePosition::TopCenter, "Top C"),
                    (KeystrokePosition::TopRight, "Top R"),
                    (KeystrokePosition::BottomLeft, "Bot L"),
                    (KeystrokePosition::BottomCenter, "Bot C"),
                    (KeystrokePosition::BottomRight, "Bot R"),
                ]
                .iter()
                .enumerate()
                {
                    let col = pi % 3;
                    let row = pi / 3;
                    controls.push(PanelControl {
                        id: format!("cur.keystrokes.pos.{}", pos.as_str()),
                        rect: RectF {
                            x: ix + (col as f32) * (pw + 6.0),
                            y: y + (row as f32) * 28.0,
                            width: pw,
                            height: 24.0,
                        },
                        kind: PanelControlKind::SegmentedTab,
                        label: lbl.into(),
                        value_label: String::new(),
                        active: ks.position == pos,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::SetKeystrokePosition(pos),
                    });
                }
                y += 60.0;

                let sw = (iw - 12.0) / 3.0;
                for (si, &(sz, lbl)) in [
                    (KeystrokeSize::Small, "Small"),
                    (KeystrokeSize::Medium, "Medium"),
                    (KeystrokeSize::Large, "Large"),
                ]
                .iter()
                .enumerate()
                {
                    controls.push(PanelControl {
                        id: format!("cur.keystrokes.size.{}", sz.as_str()),
                        rect: RectF {
                            x: ix + (si as f32) * (sw + 6.0),
                            y,
                            width: sw,
                            height: 26.0,
                        },
                        kind: PanelControlKind::SegmentedTab,
                        label: lbl.into(),
                        value_label: String::new(),
                        active: ks.size == sz,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::SetKeystrokeSize(sz),
                    });
                }
                y += 32.0;

                for (ti, &(th, lbl)) in [
                    (KeystrokeTheme::Dark, "Dark"),
                    (KeystrokeTheme::Light, "Light"),
                    (KeystrokeTheme::Glass, "Glass"),
                ]
                .iter()
                .enumerate()
                {
                    controls.push(PanelControl {
                        id: format!("cur.keystrokes.theme.{}", th.as_str()),
                        rect: RectF {
                            x: ix + (ti as f32) * (sw + 6.0),
                            y,
                            width: sw,
                            height: 26.0,
                        },
                        kind: PanelControlKind::SegmentedTab,
                        label: lbl.into(),
                        value_label: String::new(),
                        active: ks.theme == th,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::SetKeystrokeTheme(th),
                    });
                }
                y += 34.0;
            }
        }
        InspectorFacet::Transcript => {
            match state.transcript_subtab {
                TranscriptSubtab::Transcript => {
                    if crate::transcript_ops::has_voiceover_lane(&state.doc) {
                        let lw = (iw - 6.0) * 0.5;
                        controls.push(PanelControl {
                            id: "tr.lane.rec".into(),
                            rect: RectF { x: ix, y, width: lw, height: 28.0 },
                            kind: PanelControlKind::SegmentedTab,
                            label: "Recording".into(),
                            value_label: String::new(),
                            active: state.caption_settings.caption_lane != "voiceover",
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::SetCaptionLane("recording"),
                        });
                        controls.push(PanelControl {
                            id: "tr.lane.vo".into(),
                            rect: RectF { x: ix + lw + 6.0, y, width: lw, height: 28.0 },
                            kind: PanelControlKind::SegmentedTab,
                            label: "Voice-over".into(),
                            value_label: String::new(),
                            active: state.caption_settings.caption_lane == "voiceover",
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::SetCaptionLane("voiceover"),
                        });
                        y += 36.0;
                    }

                    y = push_transcript_status(state, ix, iw, y, &mut controls);
                    let words = crate::transcript_ops::build_transcript_words(
                        &state.doc,
                        &state.caption_settings.caption_lane,
                    );

                    if words.is_empty() {
                        // Exact v2.5.0 empty state (`15_inspector_transcript.png`, card height 308px)
                        if state.transcript_insert_open {
                            let mut cx = ix;
                            let mut cy = y + 4.0;
                            push_inline_draft_flow(
                                state,
                                &state.transcript_insert_text,
                                false,
                                None,
                                ix,
                                iw,
                                30.0,
                                &mut cx,
                                &mut cy,
                                &mut controls,
                            );
                            y = cy + 36.0;
                        }
                        y += 31.0;
                        controls.push(PanelControl {
                            id: "tr.empty".into(),
                            rect: RectF { x: ix, y, width: iw, height: 140.0 },
                            kind: PanelControlKind::SectionHeader,
                            label: state
                                .tr("settings.transcript.noTranscript", "No transcript yet")
                                .to_string(),
                            value_label: state
                                .tr(
                                    "settings.transcript.whisperLocalHint",
                                    "Transcribe uses local Whisper — runs on your computer, no data leaves the device.",
                                )
                                .to_string(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::EmptyTranscriptHero,
                            action: InspectorControlAction::None,
                        });
                        y += 143.0;
                        let stt_busy = matches!(
                            state.stt_phase,
                            SttPhase::Downloading | SttPhase::Starting | SttPhase::Transcribing
                        );
                        let cta_w = 132.0_f32.min(iw);
                        controls.push(PanelControl {
                            id: "tr.transcribeNow".into(),
                            rect: RectF {
                                x: ix + (iw - cta_w) * 0.5,
                                y,
                                width: cta_w,
                                height: 34.0,
                            },
                            kind: PanelControlKind::ActionButton,
                            label: if stt_busy {
                                "Transcribing…".into()
                            } else {
                                state
                                    .tr("settings.transcript.transcribeNow", "Transcribe now")
                                    .to_string()
                            },
                            value_label: String::new(),
                            active: !stt_busy,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: if stt_busy {
                                InspectorControlAction::None
                            } else {
                                InspectorControlAction::TranscribeActiveClip
                            },
                        });
                        y += 54.0;
                    } else {
                        let silence_count =
                            openscreen_core::transcript_ops::count_transcript_silences(&state.doc);
                        if silence_count > 0 {
                            controls.push(PanelControl {
                                id: "tr.removeAllSilences".into(),
                                rect: RectF { x: ix, y, width: iw, height: 30.0 },
                                kind: PanelControlKind::PillButton,
                                label: state
                                    .tr(
                                        "settings.transcript.removeAllSilences",
                                        "Remove all silences ({{n}})",
                                    )
                                    .replace("{{n}}", &silence_count.to_string()),
                                value_label: String::new(),
                                active: false,
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::Default,
                                action: InspectorControlAction::RemoveAllTranscriptSilences,
                            });
                            y += 36.0;
                        }
                        // Calm, Descript-clean editorial prose hint (Round 19)
                        controls.push(PanelControl {
                            id: "tr.hint".into(),
                            rect: RectF { x: ix, y, width: iw, height: 30.0 },
                            kind: PanelControlKind::SectionHeader,
                            label: "Click anywhere to place cursor & type · Double-click to fix spelling · Backspace cuts".into(),
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::None,
                        });
                        y += 36.0;

                        let active_cue =
                            crate::transcript_ops::active_cue_word_id(&words, state.timeline_sec);
                        let mut sorted_clips = state.doc.timeline.clips.clone();
                        sorted_clips.sort_by(|a, b| a.timeline_start_sec.total_cmp(&b.timeline_start_sec));

                        // Round 26 — 1-to-1 per-clip separation matching v2.5 & the Main Clip Track:
                        // every real timeline clip (including Pipeline A generative speech insertions)
                        // renders under its own distinct clip header (`Clip 1`, `Clip 2 · ✨ AI Insertion`, `Clip 3`).
                        let is_fr_tr = state.locale.to_ascii_lowercase().starts_with("fr");
                        struct ProseBlock<'a> {
                            block_num: usize,
                            clip_id: Option<String>,
                            is_synth: bool,
                            asset_lbl: String,
                            tl_start: f64,
                            tl_end: f64,
                            clip_s0: f64,
                            clip_s1: f64,
                            words: Vec<&'a crate::transcript_ops::TranscriptWordItem>,
                        }
                        let mut blocks: Vec<ProseBlock<'_>> = Vec::new();
                        if sorted_clips.is_empty() {
                            blocks.push(ProseBlock {
                                block_num: 1,
                                clip_id: None,
                                is_synth: false,
                                asset_lbl: "Recording".into(),
                                tl_start: 0.0,
                                tl_end: 0.0,
                                clip_s0: 0.0,
                                clip_s1: 1e9,
                                words: words.iter().collect(),
                            });
                        } else {
                            for (ci, clip) in sorted_clips.iter().enumerate() {
                                let is_synth = clip.is_synth_speech();
                                let c_words: Vec<_> = words
                                    .iter()
                                    .filter(|w| w.clip_id.as_deref() == Some(clip.id.as_str()))
                                    .collect();
                                let bnum = ci + 1;
                                let asset_lbl = if is_synth {
                                    if is_fr_tr {
                                        "✨ Insertion IA".to_owned()
                                    } else {
                                        "✨ AI Insertion".to_owned()
                                    }
                                } else {
                                    state
                                        .doc
                                        .assets
                                        .iter()
                                        .find(|a| a.id == clip.asset_id)
                                        .map(|a| a.label.clone())
                                        .filter(|s| !s.is_empty())
                                        .unwrap_or_else(|| format!("Clip {bnum}"))
                                };
                                blocks.push(ProseBlock {
                                    block_num: bnum,
                                    clip_id: Some(clip.id.clone()),
                                    is_synth,
                                    asset_lbl,
                                    tl_start: clip.timeline_start_sec,
                                    tl_end: clip.timeline_end_sec,
                                    clip_s0: clip.source_start_sec,
                                    clip_s1: clip.resolved_source_end_sec(),
                                    words: c_words,
                                });
                            }
                        }

                        let line_h = 30.0_f32;
                        let mut overlay_badges: Vec<PanelControl> = Vec::new();
                        let trim_covers = |s0: f64, s1: f64| -> bool {
                            let mid = (s0 + s1) * 0.5;
                            state
                                .doc
                                .timeline
                                .trim_ranges
                                .iter()
                                .any(|t| mid >= t.start_sec && mid <= t.end_sec)
                        };
                        let mut inline_draft_placed = false;
                        let editing_existing_cid = if state.transcript_insert_busy {
                            state.updating_inserted_clip_id.clone()
                        } else if state.focused_input == Some(InputFocusTarget::InsertedClipEditText)
                        {
                            state.selected_inserted_clip_id.clone()
                        } else {
                            None
                        };
                        let mut existing_edit_placed = false;
                        let total_non_empty = blocks.iter().filter(|b| !b.words.is_empty()).count();
                        let mut seen_non_empty = 0usize;

                        for block in blocks {
                            if block.words.is_empty() {
                                continue;
                            }
                            if seen_non_empty > 0 {
                                controls.push(PanelControl {
                                    id: format!("tr.clipDiv.{}", block.block_num),
                                    rect: RectF { x: ix, y: y - 4.0, width: iw, height: 1.0 },
                                    kind: PanelControlKind::SectionHeader,
                                    label: String::new(),
                                    value_label: String::new(),
                                    active: false,
                                    slider_frac: 0.0,
                                    swatch_colors: None,
                                    visual: ControlVisual::DividerLine,
                                    action: InspectorControlAction::None,
                                });
                                y += 8.0;
                            }
                            seen_non_empty += 1;
                            let is_last_block = seen_non_empty == total_non_empty;
                            let block_num = block.block_num;
                            let sub_lbl = format!(
                                "Clip {} · {}–{}",
                                block_num,
                                format_timecode(block.tl_start),
                                format_timecode(block.tl_end)
                            );
                            let hdr_action = if block.is_synth {
                                block
                                    .clip_id
                                    .clone()
                                    .map(InspectorControlAction::SelectInsertedSpeechClip)
                                    .unwrap_or(InspectorControlAction::None)
                            } else {
                                InspectorControlAction::None
                            };
                            controls.push(PanelControl {
                                id: format!("tr.clipHdr.{block_num}"),
                                rect: RectF { x: ix, y, width: iw, height: 34.0 },
                                kind: PanelControlKind::SectionHeader,
                                label: block.asset_lbl,
                                value_label: sub_lbl,
                                active: block.is_synth,
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::ClipBlockHead(block_num),
                                action: hdr_action,
                            });
                            y += 44.0;

                            let mut cx = ix;
                            let mut cy = y;
                            let mut prev_end = block.clip_s0;

                            let push_silence = |controls: &mut Vec<PanelControl>,
                                                cx: &mut f32,
                                                cy: &mut f32,
                                                s0: f64,
                                                s1: f64,
                                                sid: String| {
                                let gap = s1 - s0;
                                if !(0.30..=300.0).contains(&gap) {
                                    return;
                                }
                                let lbl = format!("[silence {:.1}s]", gap);
                                let pw = ((lbl.chars().count() as f32) * 5.9 + 10.0).min(iw);
                                if *cx > ix + 1.0 && *cx + pw > ix + iw {
                                    *cx = ix;
                                    *cy += line_h;
                                }
                                controls.push(PanelControl {
                                    id: sid,
                                    rect: RectF { x: *cx, y: *cy + 1.5, width: pw, height: 21.0 },
                                    kind: PanelControlKind::WordChip,
                                    label: lbl,
                                    value_label: String::new(),
                                    active: false,
                                    slider_frac: 0.0,
                                    swatch_colors: None,
                                    visual: ControlVisual::SilencePill {
                                        trimmed: trim_covers(s0, s1),
                                    },
                                    action: InspectorControlAction::ToggleTrimSilence(s0, s1),
                                });
                                *cx += pw + 5.5;
                            };

                            for (wi, w) in block.words.iter().enumerate() {
                                if !w.is_synth && w.start_sec - prev_end >= 0.30 {
                                    push_silence(
                                        &mut controls,
                                        &mut cx,
                                        &mut cy,
                                        prev_end,
                                        w.start_sec,
                                        format!("tr.sil.{block_num}.{wi}"),
                                    );
                                }

                                // Pure Descript inline insertion BEFORE anchored word
                                if state.transcript_insert_open
                                    && !inline_draft_placed
                                    && !state.transcript_insert_side_after
                                    && state.transcript_insert_anchor_word_id.as_deref()
                                        == Some(w.word_id.as_str())
                                {
                                    push_inline_draft_flow(
                                        state,
                                        &state.transcript_insert_text,
                                        false,
                                        None,
                                        ix,
                                        iw,
                                        line_h,
                                        &mut cx,
                                        &mut cy,
                                        &mut controls,
                                    );
                                    inline_draft_placed = true;
                                }

                                // Inline re-editing an existing inserted speech clip directly in prose
                                if let Some(edit_cid) = editing_existing_cid.as_deref() {
                                    if w.is_synth && w.clip_id.as_deref() == Some(edit_cid) {
                                        if !existing_edit_placed {
                                            push_inline_draft_flow(
                                                state,
                                                &state.inserted_clip_edit_text,
                                                true,
                                                Some(edit_cid),
                                                ix,
                                                iw,
                                                line_h,
                                                &mut cx,
                                                &mut cy,
                                                &mut controls,
                                            );
                                            existing_edit_placed = true;
                                        }
                                        continue;
                                    }
                                }

                                let is_editing = state.focused_input
                                    == Some(InputFocusTarget::TranscriptWordEdit)
                                    && state.selected_transcript_word_id.as_deref()
                                        == Some(w.word_id.as_str());
                                let is_blanked = !is_editing && w.edited && w.text.trim().is_empty();
                                let shown_text = if is_editing {
                                    state.transcript_word_edit_draft.as_str()
                                } else if is_blanked {
                                    "[removed]"
                                } else {
                                    w.text.as_str()
                                };
                                let ww = estimate_prose_word_width(shown_text, is_editing, iw);
                                if cx > ix + 1.0 && cx + ww > ix + iw {
                                    cx = ix;
                                    cy += line_h;
                                }
                                let is_now = active_cue == Some(w.word_id.as_str());
                                let is_sel = state
                                    .transcript_prose_selected_ids
                                    .iter()
                                    .any(|id| id == &w.word_id)
                                    || state.selected_transcript_word_id.as_deref()
                                        == Some(w.word_id.as_str());
                                let word_rect = RectF {
                                    x: cx,
                                    y: cy,
                                    width: ww,
                                    height: 24.0,
                                };
                                let synth_clip_id_opt = if w.is_synth {
                                    w.clip_id.as_deref().and_then(|cid| {
                                        state
                                            .doc
                                            .timeline
                                            .clips
                                            .iter()
                                            .find(|c| c.id == cid && c.is_synth_speech())
                                            .map(|c| c.id.clone())
                                    })
                                } else {
                                    None
                                };
                                controls.push(PanelControl {
                                    id: format!("tr.word.{block_num}.{}", w.word_id),
                                    rect: word_rect,
                                    kind: PanelControlKind::WordChip,
                                    label: shown_text.to_string(),
                                    value_label: format!("{:.2}s", w.timeline_start_sec),
                                    active: is_sel
                                        || synth_clip_id_opt.is_some()
                                            && state.selected_inserted_clip_id == synth_clip_id_opt,
                                    slider_frac: 0.0,
                                    swatch_colors: None,
                                    visual: ControlVisual::ProseWord {
                                        offset: None,
                                        active_playhead: is_now,
                                        trimmed: w.trimmed,
                                        edited: w.edited,
                                        editing: is_editing,
                                        blanked: is_blanked,
                                        synth: w.is_synth,
                                        pending_camera: false,
                                    },
                                    action: if let Some(scid) = synth_clip_id_opt.clone() {
                                        InspectorControlAction::SelectInsertedSpeechClip(scid)
                                    } else {
                                        InspectorControlAction::SelectTranscriptWord(
                                            w.word_id.clone(),
                                            w.timeline_start_sec,
                                        )
                                    },
                                });

                                // Non-reflowing overlay restore / revert / delete-synth badge overlapped by 2px so
                                // moving pointer from word -> chip NEVER drops hover (`#230` Fix 3.10).
                                let is_hov_word = state.transcript_hovered_word_id.as_deref()
                                    == Some(w.word_id.as_str());
                                if let Some(scid) = synth_clip_id_opt.filter(|_| is_hov_word || is_sel) {
                                    let bx = (word_rect.x + word_rect.width - 2.0)
                                        .min(ix + iw - 18.0);
                                    overlay_badges.push(PanelControl {
                                        id: format!("tr.delSynth.{block_num}.{}", w.word_id),
                                        rect: RectF {
                                            x: bx,
                                            y: word_rect.y + 3.0,
                                            width: 18.0,
                                            height: 18.0,
                                        },
                                        kind: PanelControlKind::ActionButton,
                                        label: "Delete inserted speech".into(),
                                        value_label: String::new(),
                                        active: true,
                                        slider_frac: 0.0,
                                        swatch_colors: None,
                                        visual: ControlVisual::InlineActionBadge(
                                            crate::lucide_data::VectorIcon::Trash2,
                                        ),
                                        action: InspectorControlAction::DeleteInsertedSpeechClip(scid),
                                    });
                                } else if w.trimmed && (is_hov_word || is_sel) {
                                    let bx = (word_rect.x + word_rect.width - 2.0)
                                        .min(ix + iw - 18.0);
                                    overlay_badges.push(PanelControl {
                                        id: format!("tr.restore.{block_num}.{}", w.word_id),
                                        rect: RectF {
                                            x: bx,
                                            y: word_rect.y + 3.0,
                                            width: 18.0,
                                            height: 18.0,
                                        },
                                        kind: PanelControlKind::ActionButton,
                                        label: "Restore".into(),
                                        value_label: String::new(),
                                        active: true,
                                        slider_frac: 0.0,
                                        swatch_colors: None,
                                        visual: ControlVisual::InlineActionBadge(
                                            crate::lucide_data::VectorIcon::Trash2,
                                        ),
                                        action: InspectorControlAction::RestoreTrimmedWord(
                                            w.word_id.clone(),
                                        ),
                                    });
                                } else if w.edited && !w.trimmed && !is_editing && (is_hov_word || is_sel) {
                                    let bx = (word_rect.x + word_rect.width - 2.0)
                                        .min(ix + iw - 18.0);
                                    overlay_badges.push(PanelControl {
                                        id: format!("tr.revert.{block_num}.{}", w.word_id),
                                        rect: RectF {
                                            x: bx,
                                            y: word_rect.y + 3.0,
                                            width: 18.0,
                                            height: 18.0,
                                        },
                                        kind: PanelControlKind::ActionButton,
                                        label: "Revert".into(),
                                        value_label: String::new(),
                                        active: true,
                                        slider_frac: 0.0,
                                        swatch_colors: None,
                                        visual: ControlVisual::InlineActionBadge(
                                            crate::lucide_data::VectorIcon::Undo2,
                                        ),
                                        action: InspectorControlAction::RevertEditedWord(
                                            w.word_id.clone(),
                                        ),
                                    });
                                }

                                cx += ww + 5.5;
                                if !w.is_synth {
                                    prev_end = w.end_sec.max(prev_end);
                                }

                                // Pure Descript inline insertion AFTER anchored word
                                if state.transcript_insert_open
                                    && !inline_draft_placed
                                    && state.transcript_insert_side_after
                                    && state.transcript_insert_anchor_word_id.as_deref()
                                        == Some(w.word_id.as_str())
                                {
                                    push_inline_draft_flow(
                                        state,
                                        &state.transcript_insert_text,
                                        false,
                                        None,
                                        ix,
                                        iw,
                                        line_h,
                                        &mut cx,
                                        &mut cy,
                                        &mut controls,
                                    );
                                    inline_draft_placed = true;
                                }
                            }

                            if is_last_block && state.transcript_insert_open && !inline_draft_placed {
                                push_inline_draft_flow(
                                    state,
                                    &state.transcript_insert_text,
                                    false,
                                    None,
                                    ix,
                                    iw,
                                    line_h,
                                    &mut cx,
                                    &mut cy,
                                    &mut controls,
                                );
                                inline_draft_placed = true;
                            }

                            if !block.is_synth
                                && block.clip_s1 < 1e8
                                && block.clip_s1 - prev_end >= 0.30
                            {
                                push_silence(
                                    &mut controls,
                                    &mut cx,
                                    &mut cy,
                                    prev_end,
                                    block.clip_s1,
                                    format!("tr.sil.{block_num}.end"),
                                );
                            }
                            y = cy + line_h + 14.0;
                        }
                        // Push overlay badges LAST so they paint & hit-test above prose words!
                        controls.extend(overlay_badges);
                    }
                }
                TranscriptSubtab::Captions => {
                    let ix = panel.x + 18.0;
                    let iw = (panel.width - 36.0).max(160.0);
                    y += 26.0;
                    let cap = &state.caption_settings;
                    let has_transcript = !crate::transcript_ops::build_transcript_words(
                        &state.doc,
                        &cap.caption_lane,
                    )
                    .is_empty();
                    let cues = openscreen_core::captions::derive_caption_cues(&state.doc, cap);
                    controls.push(PanelControl {
                        id: "tr.captions".into(),
                        rect: RectF { x: ix, y, width: iw, height: 32.0 },
                        kind: PanelControlKind::ToggleRow,
                        label: state.tr("settings.captions.show", "Show captions").to_string(),
                        value_label: if cap.enabled { "On" } else { "Off" }.into(),
                        active: cap.enabled,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: if has_transcript {
                            InspectorControlAction::ToggleCaptions
                        } else {
                            InspectorControlAction::None
                        },
                    });
                    y += 47.0;

                    if !has_transcript {
                        controls.push(PanelControl {
                            id: "cap.noTranscriptNotice".into(),
                            rect: RectF { x: ix, y, width: iw, height: 64.0 },
                            kind: PanelControlKind::SectionHeader,
                            label: state
                                .tr(
                                    "settings.captions.noTranscript",
                                    "Captions are read from the media transcript. Transcribe this video to turn them on.",
                                )
                                .to_string(),
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::DashedNotice,
                            action: InspectorControlAction::None,
                        });
                        y += 78.0;
                    } else if cap.enabled {
                        let label = state.tr(
                            "settings.captions.derivedFromTranscript",
                            "{{count}} caption lines, derived live from the transcript.",
                        ).replace("{{count}}", &cues.len().to_string());
                        let height = estimate_wrapped_notice_height(&label, iw, 11.5);
                        controls.push(PanelControl {
                            id: "cap.cueCount".into(),
                            rect: RectF { x: ix, y, width: iw, height },
                            kind: PanelControlKind::SectionHeader,
                            label,
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::None,
                        });
                        y += height + 4.0;
                    }

                    controls.push(PanelControl {
                        id: "cap.style.hdr".into(),
                        rect: RectF { x: ix, y, width: iw, height: 18.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: state.tr("settings.captions.style", "Style").to_string(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                    y += 24.0;
                    let sw = (iw - 8.0) * 0.5;
                    for (si, &style_name) in CAPTION_STYLES.iter().enumerate() {
                        let col = si % 2;
                        let row = si / 2;
                        controls.push(PanelControl {
                            id: format!("cap.style.{style_name}"),
                            rect: RectF {
                                x: ix + (col as f32) * (sw + 8.0),
                                y: y + (row as f32) * 40.0,
                                width: sw,
                                height: 34.0,
                            },
                            kind: PanelControlKind::PillButton,
                            label: state.tr(
                                &format!("settings.captions.styles.{}", style_name.to_ascii_lowercase()),
                                style_name,
                            ).to_owned(),
                            value_label: String::new(),
                            active: cap
                                .active_style_id()
                                .is_some_and(|s| s.eq_ignore_ascii_case(style_name)),
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::SelectCaptionStyle(si),
                        });
                    }
                    y += 88.0;

                    // Language & Translate row matching 16_inspector_captions.png (`Français ▾` + muted `[Languages] Translate`)
                    controls.push(PanelControl {
                        id: "cap.lang.hdr".into(),
                        rect: RectF { x: ix, y, width: iw, height: 18.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: state.tr("settings.captions.language", "Language").to_string(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                    y += 24.0;
                    let lang_label = crate::settings_store::TRANSLATION_LANGUAGES
                        .iter()
                        .find(|(code, _)| code.eq_ignore_ascii_case(&state.caption_target_lang))
                        .map(|(_, lbl)| *lbl)
                        .unwrap_or(state.caption_target_lang.as_str());
                    let sel_w = (iw - 8.0) * 0.57;
                    let tr_w = (iw - 8.0) - sel_w;
                    controls.push(PanelControl {
                        id: "cap.targetLang".into(),
                        rect: RectF { x: ix, y, width: sel_w, height: 34.0 },
                        kind: PanelControlKind::PillButton,
                        label: lang_label.into(),
                        value_label: "▾".into(),
                        active: state
                            .open_dropdown
                            .as_ref()
                            .is_some_and(|d| d.kind == DropdownKind::CaptionTargetLang),
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::OpenDropdown(DropdownKind::CaptionTargetLang),
                    });
                    controls.push(PanelControl {
                        id: "cap.translate".into(),
                        rect: RectF { x: ix + sel_w + 8.0, y, width: tr_w, height: 34.0 },
                        kind: PanelControlKind::PillButton,
                        label: if state.caption_translating {
                            "Translating…".into()
                        } else {
                            state.tr("settings.captions.translateShort", "Translate").to_string()
                        },
                        value_label: String::new(),
                        active: state.caption_translating,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::InlineActionBadge(
                            crate::lucide_data::VectorIcon::Languages,
                        ),
                        action: if state.caption_translating {
                            InspectorControlAction::None
                        } else {
                            InspectorControlAction::TranslateCaptions
                        },
                    });
                    y += 42.0;
                    if let Some(ref tr_err) = state.caption_translate_error {
                        controls.push(PanelControl {
                            id: "cap.translateErr".into(),
                            rect: RectF { x: ix, y, width: iw, height: 24.0 },
                            kind: PanelControlKind::SectionHeader,
                            label: tr_err.clone(),
                            value_label: String::new(),
                            active: true,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::DangerOutline,
                            action: InspectorControlAction::None,
                        });
                        y += 28.0;
                    }

                    controls.push(PanelControl {
                        id: "cap.langFootnote".into(),
                        rect: RectF { x: ix, y, width: iw, height: 32.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: state
                            .tr(
                                "settings.captions.translationPrivacy",
                                "Translations are stored beside the transcript, never in it — the original text and its timings stay untouched.",
                            )
                            .to_string(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                    y += 40.0;

                    let available_translations =
                        openscreen_core::captions::read_caption_translations(&state.doc);
                    if !available_translations.is_empty() || cap.language.is_some() {
                        let disp_lbl = cap
                            .language
                            .as_deref()
                            .map(|code| {
                                crate::settings_store::TRANSLATION_LANGUAGES
                                    .iter()
                                    .find(|(c, _)| c.eq_ignore_ascii_case(code))
                                    .map(|(_, l)| *l)
                                    .unwrap_or(code)
                            })
                            .unwrap_or("Original");
                        controls.push(PanelControl {
                            id: "cap.lang".into(),
                            rect: RectF { x: ix, y, width: iw, height: 30.0 },
                            kind: PanelControlKind::PillButton,
                            label: state
                                .tr_bi("settings.captions.displayShort", "Display", "Affichage")
                                .to_string(),
                            value_label: format!("{disp_lbl} ▾"),
                            active: state
                                .open_dropdown
                                .as_ref()
                                .is_some_and(|d| d.kind == DropdownKind::CaptionDisplayLang),
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::OpenDropdown(
                                DropdownKind::CaptionDisplayLang,
                            ),
                        });
                        y += 36.0;
                        if cap.language.is_some() {
                            controls.push(PanelControl {
                                id: "cap.revertOrig".into(),
                                rect: RectF { x: ix, y, width: iw, height: 28.0 },
                                kind: PanelControlKind::PillButton,
                                label: state
                                    .tr_bi(
                                        "settings.captions.revertOriginal",
                                        "Revert to original",
                                        "Revenir à l'original",
                                    )
                                    .to_string(),
                                value_label: String::new(),
                                active: false,
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::Default,
                                action: InspectorControlAction::SelectCaptionDisplayLang(None),
                            });
                            y += 34.0;
                            controls.push(PanelControl {
                                id: "cap.delTrans".into(),
                                rect: RectF { x: ix, y, width: iw, height: 28.0 },
                                kind: PanelControlKind::PillButton,
                                label: state
                                    .tr_bi(
                                        "settings.captions.deleteTranslation",
                                        "Delete selected translation",
                                        "Supprimer la traduction sélectionnée",
                                    )
                                    .to_string(),
                                value_label: String::new(),
                                active: false,
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::Default,
                                action: InspectorControlAction::DeleteCaptionTranslation,
                            });
                            y += 34.0;
                        }
                    }

                    // Collapsible `▸ Customize` row matching S03/step_08.png
                    controls.push(PanelControl {
                        id: "cap.customize".into(),
                        rect: RectF { x: ix, y, width: iw, height: 26.0 },
                        kind: PanelControlKind::PillButton,
                        label: state.tr("settings.captions.customize", "Customize").to_string(),
                        value_label: String::new(),
                        active: state.captions_customize_open,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::DisclosureRow {
                            expanded: state.captions_customize_open,
                        },
                        action: InspectorControlAction::ToggleCaptionsCustomize,
                    });
                    y += 30.0;

                    if state.captions_customize_open {
                        // Typography & Plate customization
                        controls.push(PanelControl {
                            id: "cap.font.hdr".into(),
                            rect: RectF { x: ix, y, width: iw, height: 18.0 },
                            kind: PanelControlKind::SectionHeader,
                            label: "Typography & Plate".into(),
                            value_label: cap.font_family.clone(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::None,
                        });
                        y += 22.0;
                        const CAP_FONTS: &[&str] = &["Inter", "Geist", "Oswald", "Georgia"];
                        let fw = (iw - 6.0) * 0.5;
                        for (fi, &fname) in CAP_FONTS.iter().enumerate() {
                            controls.push(PanelControl {
                                id: format!("cap.font.{fname}"),
                                rect: RectF {
                                    x: ix + ((fi % 2) as f32) * (fw + 6.0),
                                    y: y + ((fi / 2) as f32) * 28.0,
                                    width: fw,
                                    height: 24.0,
                                },
                                kind: PanelControlKind::PillButton,
                                label: fname.into(),
                                value_label: String::new(),
                                active: cap.font_family.eq_ignore_ascii_case(fname),
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::Default,
                                action: InspectorControlAction::SetCaptionFont(fname),
                            });
                        }
                        y += 58.0;
                        controls.push(PanelControl {
                            id: "cap.bold".into(),
                            rect: RectF { x: ix, y, width: iw, height: 30.0 },
                            kind: PanelControlKind::ToggleRow,
                            label: state.tr("settings.captions.bold", "Bold text").to_string(),
                            value_label: if cap.font_weight == "bold" { "Bold" } else { "Regular" }.into(),
                            active: cap.font_weight == "bold",
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::ToggleCaptionBold,
                        });
                        y += 36.0;
                        controls.push(PanelControl {
                            id: "cap.fontSize".into(),
                            rect: RectF { x: ix, y, width: iw, height: 34.0 },
                            kind: PanelControlKind::Slider,
                            label: state.tr("settings.captions.fontSize", "Font size").to_string(),
                            value_label: format!("{}px", cap.font_size.round() as i32),
                            active: false,
                            slider_frac: ((cap.font_size - openscreen_core::captions::CAPTION_FONT_SIZE_MIN)
                                / (openscreen_core::captions::CAPTION_FONT_SIZE_MAX
                                    - openscreen_core::captions::CAPTION_FONT_SIZE_MIN))
                                .clamp(0.0, 1.0),
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::SetCaptionFontSize(cap.font_size),
                        });
                        y += 40.0;
                        let pw3 = (iw - 12.0) / 3.0;
                        for (pi, (pid, plbl)) in [("none", "None"), ("dark", "Dark plate"), ("light", "Light plate")]
                            .into_iter()
                            .enumerate()
                        {
                            let active = if pid == "none" {
                                !cap.background_enabled
                            } else if pid == "light" {
                                cap.background_enabled && cap.background_color.eq_ignore_ascii_case("#ffffff")
                            } else {
                                cap.background_enabled && cap.background_color.eq_ignore_ascii_case("#000000")
                            };
                            controls.push(PanelControl {
                                id: format!("cap.plate.{pid}"),
                                rect: RectF { x: ix + (pi as f32) * (pw3 + 6.0), y, width: pw3, height: 26.0 },
                                kind: PanelControlKind::PillButton,
                                label: plbl.into(),
                                value_label: String::new(),
                                active,
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::Default,
                                action: InspectorControlAction::SetCaptionPlate(pid),
                            });
                        }
                        y += 32.0;
                        if cap.background_enabled {
                            controls.push(PanelControl {
                                id: "cap.plateOpacity".into(),
                                rect: RectF { x: ix, y, width: iw, height: 34.0 },
                                kind: PanelControlKind::Slider,
                                label: state.tr("settings.captions.backgroundOpacity", "Plate opacity").to_string(),
                                value_label: format!("{}%", (cap.background_opacity * 100.0).round() as i32),
                                active: false,
                                slider_frac: ((cap.background_opacity
                                    - openscreen_core::captions::CAPTION_PLATE_OPACITY_MIN)
                                    / (openscreen_core::captions::CAPTION_PLATE_OPACITY_MAX
                                        - openscreen_core::captions::CAPTION_PLATE_OPACITY_MIN))
                                    .clamp(0.0, 1.0),
                                swatch_colors: None,
                                visual: ControlVisual::Default,
                                action: InspectorControlAction::SetCaptionPlateOpacity(cap.background_opacity),
                            });
                            y += 40.0;
                        }
                        const CAP_COLORS: &[(&str, u32)] = &[
                            ("#ffffff", 0xffffff),
                            ("#fde047", 0xfde047),
                            ("#34d399", 0x34d399),
                            ("#38bdf8", 0x38bdf8),
                            ("#111111", 0x111111),
                        ];
                        let cw = (iw - 20.0) / 5.0;
                        for (ci, &(chex, hex_u32)) in CAP_COLORS.iter().enumerate() {
                            controls.push(PanelControl {
                                id: format!("cap.color.{ci}"),
                                rect: RectF { x: ix + (ci as f32) * (cw + 5.0), y, width: cw, height: 22.0 },
                                kind: PanelControlKind::Swatch,
                                label: String::new(),
                                value_label: chex.into(),
                                active: cap.color.eq_ignore_ascii_case(chex),
                                slider_frac: 0.0,
                                swatch_colors: Some([hex_u32, hex_u32]),
                                visual: ControlVisual::SolidSwatch(hex_u32),
                                action: InspectorControlAction::SetCaptionColor(chex),
                            });
                        }
                        y += 30.0;
                        const ANCHORS: &[(&str, &str, &str)] = &[
                            ("top", "left", "↖ Top-L"),
                            ("top", "center", "↑ Top"),
                            ("top", "right", "↗ Top-R"),
                            ("bottom", "left", "↙ Bot-L"),
                            ("bottom", "center", "↓ Bottom"),
                            ("bottom", "right", "↘ Bot-R"),
                        ];
                        for (ai, &(av, ah, albl)) in ANCHORS.iter().enumerate() {
                            controls.push(PanelControl {
                                id: format!("cap.anchor.{av}.{ah}"),
                                rect: RectF {
                                    x: ix + ((ai % 3) as f32) * (pw3 + 6.0),
                                    y: y + ((ai / 3) as f32) * 30.0,
                                    width: pw3,
                                    height: 26.0,
                                },
                                kind: PanelControlKind::PillButton,
                                label: albl.into(),
                                value_label: String::new(),
                                active: cap.anchor_v == av && cap.anchor_h == ah,
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::Default,
                                action: InspectorControlAction::SetCaptionAnchor(av, ah),
                            });
                        }
                        y += 64.0;
                        controls.push(PanelControl {
                            id: "cap.insetY".into(),
                            rect: RectF { x: ix, y, width: iw, height: 34.0 },
                            kind: PanelControlKind::Slider,
                            label: if cap.anchor_v == "bottom" {
                                "Distance from bottom"
                            } else {
                                "Distance from top"
                            }
                            .into(),
                            value_label: format!("{:.1}%", cap.inset_y),
                            active: false,
                            slider_frac: (cap.inset_y / openscreen_core::captions::CAPTION_INSET_Y_MAX)
                                .clamp(0.0, 1.0),
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::SetCaptionInsetY(cap.inset_y),
                        });
                        y += 38.0;
                        if cap.anchor_h != "center" {
                            controls.push(PanelControl {
                                id: "cap.insetX".into(),
                                rect: RectF { x: ix, y, width: iw, height: 34.0 },
                                kind: PanelControlKind::Slider,
                                label: if cap.anchor_h == "left" {
                                    "Distance from left"
                                } else {
                                    "Distance from right"
                                }
                                .into(),
                                value_label: format!("{:.1}%", cap.inset_x),
                                active: false,
                                slider_frac: (cap.inset_x / openscreen_core::captions::CAPTION_INSET_X_MAX)
                                    .clamp(0.0, 1.0),
                                swatch_colors: None,
                                visual: ControlVisual::Default,
                                action: InspectorControlAction::SetCaptionInsetX(cap.inset_x),
                            });
                            y += 38.0;
                        }
                        controls.push(PanelControl {
                            id: "cap.minWords".into(),
                            rect: RectF { x: ix, y, width: iw, height: 34.0 },
                            kind: PanelControlKind::Slider,
                            label: state.tr("settings.captions.minWords", "Min words").to_string(),
                            value_label: format!("{}", cap.min_words_per_line),
                            active: false,
                            slider_frac: ((cap.min_words_per_line as f32 - 1.0) / 11.0).clamp(0.0, 1.0),
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::SetCaptionMinWords(cap.min_words_per_line),
                        });
                        y += 38.0;
                        controls.push(PanelControl {
                            id: "cap.maxWords".into(),
                            rect: RectF { x: ix, y, width: iw, height: 34.0 },
                            kind: PanelControlKind::Slider,
                            label: state.tr("settings.captions.maxWords", "Max words").to_string(),
                            value_label: format!("{}", cap.max_words_per_line),
                            active: false,
                            slider_frac: ((cap.max_words_per_line as f32 - 1.0) / 11.0).clamp(0.0, 1.0),
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::SetCaptionMaxWords(cap.max_words_per_line),
                        });
                        y += 42.0;
                    }
                    // F1-4: Export SRT / VTT subtitle download buttons
                    let has_any_transcript = !state.doc.transcripts.is_empty() || state.doc.transcript.is_some();
                    if has_any_transcript {
                        let hw = (iw - 8.0) * 0.5;
                        controls.push(PanelControl {
                            id: "cap.exportSrt".into(),
                            rect: RectF { x: ix, y, width: hw, height: 30.0 },
                            kind: PanelControlKind::PillButton,
                            label: "Export SRT".into(),
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::ExportCaptionsSrt,
                        });
                        controls.push(PanelControl {
                            id: "cap.exportVtt".into(),
                            rect: RectF { x: ix + hw + 8.0, y, width: hw, height: 30.0 },
                            kind: PanelControlKind::PillButton,
                            label: "Export VTT".into(),
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::ExportCaptionsVtt,
                        });
                        y += 38.0;
                    }
                }
            }
        }
    }

    let content_height = (y - start_y + 18.0).max(0.0);
    let max_scroll = (content_height - body_rect.height).max(0.0);
    let scroll = state.inspector_scroll_y.clamp(0.0, max_scroll);
    if scroll > 0.0 {
        for ctrl in &mut controls {
            ctrl.rect.y -= scroll;
        }
    }
    (controls, content_height)
}

pub(crate) fn build_rec_controls(state: &EditorPilotState, card: RectF) -> Vec<PanelControl> {
    use crate::lucide_data::VectorIcon;

    // Exact v2.5.0 `RecStage.tsx` right settings card (`08_mode_record.png`):
    // 8 rows spaced on 59px centers (padded 18px left/right) with Lucide icons,
    // `Choose what to record ▾` / `recordings ▾` dropdown buttons, and `Off`/`On` pills.
    let ix = card.x + 18.0;
    let iw = (card.width - 36.0).max(160.0);
    let max_y = card.y + card.height - 56.0; // leave room for T-001 button at card bottom
    let mut y = card.y + 1.0;
    let device_h = if card.height < 520.0 { 28.0_f32 } else { 32.0_f32 };
    let device_step = device_h + 4.0;
    let expanded_extra = (state.rec_mic as u8 + state.rec_camera as u8) as f32 * device_step;
    let avail_h = (max_y - y - expanded_extra).max(180.0);
    let row_h = (avail_h / 10.0).clamp(26.0, 52.0);
    let mut out = Vec::new();

    // Row 1: Source -> `Choose what to record ▾` (opens 660×540 visual SourceModal)
    let src_val = if state.rec_source_chosen {
        state
            .rec_sources
            .get(state.rec_source_idx)
            .map(|s| s.label.clone())
            .unwrap_or_else(|| "Display 1".into())
    } else {
        state
            .tr("editor.rec.selectSource", "Choose what to record")
            .to_string()
    };
    out.push(PanelControl {
        id: "rec.source.row".into(),
        rect: RectF { x: ix, y, width: iw, height: row_h },
        kind: PanelControlKind::PillButton,
        label: state.tr("editor.rec.source", "Source").to_string(),
        value_label: src_val,
        active: state.rec_source_chosen,
        slider_frac: 0.0,
        swatch_colors: None,
        visual: ControlVisual::RecRowPicker {
            icon: VectorIcon::MonitorSmartphone,
        },
        action: InspectorControlAction::OpenRecordSourcePicker,
    });
    y += row_h;

    // Row 2: System audio (`Off` / `On` pill)
    out.push(PanelControl {
        id: "rec.sys".into(),
        rect: RectF { x: ix, y, width: iw, height: row_h },
        kind: PanelControlKind::ToggleRow,
        label: state.tr("editor.rec.systemAudio", "System audio").to_string(),
        value_label: if state.rec_system_audio {
            state.tr("editor.rec.on", "On")
        } else {
            state.tr("editor.rec.off", "Off")
        }
        .to_string(),
        active: state.rec_system_audio,
        slider_frac: 0.0,
        swatch_colors: None,
        visual: ControlVisual::RecRowToggle {
            icon: if state.rec_system_audio {
                VectorIcon::Volume2
            } else {
                VectorIcon::VolumeX
            },
        },
        action: InspectorControlAction::RecToggleSystemAudio,
    });
    y += row_h;

    // Row 3: Microphone (`Off` / `On` pill; expands inline device selector when On)
    out.push(PanelControl {
        id: "rec.mic".into(),
        rect: RectF { x: ix, y, width: iw, height: row_h },
        kind: PanelControlKind::ToggleRow,
        label: state.tr("editor.rec.microphone", "Microphone").to_string(),
        value_label: if state.rec_mic {
            state.tr("editor.rec.on", "On")
        } else {
            state.tr("editor.rec.off", "Off")
        }
        .to_string(),
        active: state.rec_mic,
        slider_frac: 0.0,
        swatch_colors: None,
        visual: ControlVisual::RecRowToggle {
            icon: if state.rec_mic {
                VectorIcon::Mic
            } else {
                VectorIcon::MicOff
            },
        },
        action: InspectorControlAction::RecToggleMic,
    });
    y += row_h;
    if state.rec_mic && y + device_step <= max_y + 1.0 {
        let mic_name = state
            .rec_mic_devices
            .get(state.rec_mic_device_idx)
            .cloned()
            .unwrap_or_else(|| "No microphone found".into());
        out.push(PanelControl {
            id: "rec.mic.device".into(),
            rect: RectF {
                x: ix,
                y: y - 2.0,
                width: iw,
                height: device_h,
            },
            kind: PanelControlKind::PillButton,
            label: mic_name,
            value_label: "▾".into(),
            active: state
                .open_dropdown
                .as_ref()
                .is_some_and(|d| d.kind == DropdownKind::RecMicDevice),
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::Default,
            action: InspectorControlAction::OpenDropdown(DropdownKind::RecMicDevice),
        });
        y += device_step;
    }

    // Row 4: Camera (`Off` / `On` pill; expands inline camera device selector when On)
    if y + row_h <= max_y + 1.0 {
        out.push(PanelControl {
            id: "rec.cam".into(),
            rect: RectF { x: ix, y, width: iw, height: row_h },
            kind: PanelControlKind::ToggleRow,
            label: state.tr("editor.rec.camera", "Camera").to_string(),
            value_label: if state.rec_camera {
                state.tr("editor.rec.on", "On")
            } else {
                state.tr("editor.rec.off", "Off")
            }
            .to_string(),
            active: state.rec_camera,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::RecRowToggle {
                icon: if state.rec_camera {
                    VectorIcon::Camera
                } else {
                    VectorIcon::CameraOff
                },
            },
            action: InspectorControlAction::RecToggleCamera,
        });
        y += row_h;
    }
    if state.rec_camera && y + device_step <= max_y + 1.0 {
        let cam_name = state
            .rec_cam_devices
            .get(state.rec_cam_device_idx)
            .cloned()
            .unwrap_or_else(|| "No camera found".into());
        out.push(PanelControl {
            id: "rec.cam.device".into(),
            rect: RectF {
                x: ix,
                y: y - 2.0,
                width: iw,
                height: device_h,
            },
            kind: PanelControlKind::PillButton,
            label: cam_name,
            value_label: "▾".into(),
            active: state
                .open_dropdown
                .as_ref()
                .is_some_and(|d| d.kind == DropdownKind::RecCamDevice),
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::Default,
            action: InspectorControlAction::OpenDropdown(DropdownKind::RecCamDevice),
        });
        y += device_step;
    }

    // Rows 5–8: Editable cursor, Auto-zoom after recording, Hide desktop icons, Countdown (Off/3s)
    for (id, lbl, val_lbl, active, icon, action) in [
        (
            "rec.cur",
            state.tr("editor.rec.editableCursor", "Editable cursor"),
            if state.rec_editable_cursor {
                state.tr("editor.rec.on", "On")
            } else {
                state.tr("editor.rec.off", "Off")
            },
            state.rec_editable_cursor,
            VectorIcon::MousePointer2,
            InspectorControlAction::RecToggleEditableCursor,
        ),
        (
            "rec.zoom",
            state.tr("editor.rec.autoZoom", "Auto-zoom after recording"),
            if state.rec_auto_zoom {
                state.tr("editor.rec.on", "On")
            } else {
                state.tr("editor.rec.off", "Off")
            },
            state.rec_auto_zoom,
            VectorIcon::ZoomIn,
            InspectorControlAction::RecToggleAutoZoom,
        ),
        (
            "rec.icons",
            state.tr("editor.rec.hideDesktopIcons", "Hide desktop icons"),
            if state.rec_hide_icons {
                state.tr("editor.rec.on", "On")
            } else {
                state.tr("editor.rec.off", "Off")
            },
            state.rec_hide_icons,
            VectorIcon::LayoutGrid,
            InspectorControlAction::RecToggleHideIcons,
        ),
        (
            "rec.countdown",
            state.tr("editor.rec.countdown", "Countdown"),
            if state.rec_countdown_sec > 0 {
                "3s"
            } else {
                state.tr("editor.rec.off", "Off")
            },
            state.rec_countdown_sec > 0,
            VectorIcon::Clock,
            InspectorControlAction::RecToggleCountdown,
        ),
        (
            "rec.keystrokes",
            state.tr("editor.rec.keystrokeOverlay", "Show keystrokes"),
            if state.rec_keystrokes_enabled {
                state.tr("editor.rec.on", "On")
            } else {
                state.tr("editor.rec.off", "Off")
            },
            state.rec_keystrokes_enabled,
            VectorIcon::Keyboard,
            InspectorControlAction::RecToggleKeystrokes,
        ),
    ] {
        // The system cursor leaves no positions to zoom on.
        if id == "rec.zoom" && !state.rec_editable_cursor {
            continue;
        }
        if y + row_h > max_y + 1.5 {
            break;
        }
        out.push(PanelControl {
            id: id.into(),
            rect: RectF { x: ix, y, width: iw, height: row_h },
            kind: PanelControlKind::ToggleRow,
            label: lbl.to_string(),
            value_label: val_lbl.to_string(),
            active,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::RecRowToggle { icon },
            action,
        });
        y += row_h;
    }

    // Row 8: Recordings folder (`recordings ▾`, basename only matching 08_mode_record.png)
    if y + row_h <= max_y + 2.0 {
        let basename = if state.recordings_dir_override.is_none() {
            "recordings".to_string()
        } else {
            let dir_path = state.effective_recordings_dir();
            dir_path
                .file_name()
                .and_then(|n| n.to_str())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("recordings")
                .to_string()
        };
        let has_custom_dir = state.recordings_dir_override.is_some();
        let reset_w = if has_custom_dir { 64.0 } else { 0.0 };
        let picker_w = if has_custom_dir {
            (iw - reset_w - 8.0).max(140.0)
        } else {
            iw
        };
        out.push(PanelControl {
            id: "rec.folder.row".into(),
            rect: RectF { x: ix, y, width: picker_w, height: row_h },
            kind: PanelControlKind::PillButton,
            label: state
                .tr("editor.rec.recordingsFolder", "Recordings folder")
                .to_string(),
            value_label: basename,
            active: has_custom_dir,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::RecRowPicker {
                icon: VectorIcon::FolderOpen,
            },
            action: InspectorControlAction::RecChangeFolder,
        });
        if has_custom_dir {
            out.push(PanelControl {
                id: "rec.folder.reset".into(),
                rect: RectF {
                    x: ix + picker_w + 8.0,
                    y: y + (row_h - 28.0) * 0.5,
                    width: reset_w,
                    height: 28.0,
                },
                kind: PanelControlKind::PillButton,
                label: state.tr("common.actions.reset", "Reset").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::RecResetFolder,
            });
        }
    }
    out
}

