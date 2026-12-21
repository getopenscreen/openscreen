//! Native Transcript inspector. Coordinates are also used by keyboard navigation,
//! drag selection and the DirectWrite renderer.
use crate::narration::{source, Action, Mode, RestoreKind, Sheet, VoiceRestore, EPS};
use crate::ui_model::*;
use ControlVisual as Visual;
use InspectorControlAction as Hit;
use PanelControlKind as Kind;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Decoration {
    Row {
        first: usize,
        last: usize,
        gutter: u16,
    },
    Clip,
    Footer,
    Menu,
    Shortcut,
    RestoreMarker(RestoreKind),
    Meter,
    Progress,
    Complete,
    Heading,
    Choice,
    Segment,
    Tool,
    Primary,
    Note,
}
use Decoration as D;

/// Keep the exact edit clock in the document. Round once before splitting time
/// components so 59.96 seconds is displayed as 1:00.0, never 0:60.0.
fn clock(t: f64, fr: bool) -> String {
    let ticks = (t.max(0.) * 10.).round() as u64;
    let (minutes, sec, tenths) = (ticks / 600, ticks / 10 % 60, ticks % 10);
    let dot = if fr { ',' } else { '.' };
    if minutes >= 60 {
        format!("{}:{:02}:{sec:02}{dot}{tenths}", minutes / 60, minutes % 60)
    } else if minutes > 0 {
        format!("{minutes}:{sec:02}{dot}{tenths}")
    } else {
        format!("{sec}{dot}{tenths} s")
    }
}

fn rect(x: f32, y: f32, width: f32, height: f32) -> RectF {
    RectF {
        x,
        y,
        width,
        height,
    }
}
fn control(
    id: &str,
    r: RectF,
    label: impl Into<String>,
    dec: D,
    active: bool,
    action: Hit,
) -> PanelControl {
    PanelControl {
        id: id.to_owned(),
        rect: r,
        label: label.into(),
        value_label: String::new(),
        kind: if action == Hit::None {
            Kind::SectionHeader
        } else {
            Kind::PillButton
        },
        active,
        visual: Visual::Narration(dec),
        action,
        slider_frac: 0.,
        swatch_colors: None,
    }
}
pub fn offset(c: &PanelControl) -> Option<usize> {
    match c.visual {
        Visual::ProseWord { offset, .. } => offset,
        Visual::SilencePill { .. } => {
            if let Hit::Narration(Action::Place(i)) = c.action {
                Some(i)
            } else {
                None
            }
        }
        _ => None,
    }
}
pub fn row_at(controls: &[PanelControl], i: usize) -> Option<RectF> {
    controls.iter().find_map(|c| match c.visual {
        Visual::Narration(D::Row { first, last, .. }) if first <= i && i <= last => Some(c.rect),
        _ => None,
    })
}
pub fn footer_y(controls: &[PanelControl]) -> Option<f32> {
    controls
        .iter()
        .rev()
        .find(|c| matches!(c.visual, Visual::Narration(D::Footer)))
        .map(|c| c.rect.y)
}

pub fn menu(controls: &[PanelControl]) -> Option<&PanelControl> {
    controls
        .iter()
        .find(|c| matches!(c.visual, Visual::Narration(D::Menu)))
}

pub fn controls(state: &EditorPilotState, body: RectF) -> (Vec<PanelControl>, f32) {
    let n = &state.narration;
    let s = Sheet::new(&state.doc);
    let mut list = Vec::new();
    let x = body.x + 12.;
    let width = (body.width - 26.).max(156.);
    let fr = state.locale.starts_with("fr");
    // Use the playback clock for display, source time for all edits. Cache
    // cumulative offsets once per layout instead of resolving all cuts per word.
    use openscreen_core::timeline::{kept_raw_spans, output_duration_of_raw_span};
    let speeds = openscreen_core::audio_live::doc_speed_spans(&state.doc);
    let mut end = 0.;
    let timeline = &state.doc.timeline;
    let kept: Vec<_> = kept_raw_spans(&timeline.clips, &timeline.trim_ranges)
        .into_iter()
        .map(|r| {
            let start = end;
            end += output_duration_of_raw_span(r.start_sec, r.end_sec, &speeds);
            (r, start)
        })
        .collect();
    let playback = |raw: f64| {
        let i = kept.partition_point(|(span, _)| span.end_sec <= raw);
        kept.get(i).map_or(end, |(span, t)| {
            t + output_duration_of_raw_span(span.start_sec, raw.max(span.start_sec), &speeds)
        })
    };
    let digits = clock(end.max(59.9), fr).chars().count().max(6);
    let clip_w = 16.
        + 6. * (state
            .doc
            .timeline
            .clips
            .len()
            .to_string()
            .len()
            .saturating_sub(2) as f32);
    let gutter = clip_w + 6. * digits as f32 + 8.;
    // A stable time rail. Edits and undo must not reflow the text just
    // because a restore marker has appeared or disappeared.
    let slot = if width >= 340. { 21. } else { 18. };
    let rail = 3. * slot;
    let row_x = x + rail;
    let text_x = row_x + gutter;
    let room = width - rail - gutter;
    let active = if n.focused && !state.playing && !n.recording {
        n.caret.min(s.text.len())
    } else {
        s.at_time(state.timeline_sec)
    };
    let mut y =
        crate::inspector_layout::push_transcript_status(state, x, width, body.y + 3., &mut list);
    let has_words = s.pieces.iter().any(|p| !p.gap());
    let empty_untranscribed = !s.pieces.is_empty() && !has_words && s.cuts.is_empty();
    if !n.generating()
        && matches!(state.stt_phase, SttPhase::Idle | SttPhase::Error)
        && empty_untranscribed
    {
        list.push(control(
            "tr.transcribe",
            rect(x, y, width, 30.),
            if fr {
                "Transcrire avec Whisper en local"
            } else {
                "Transcribe with local Whisper"
            },
            D::Tool,
            false,
            Hit::TranscribeActiveClip,
        ));
        y += 38.;
    }
    let available = state.narration_tools_available();
    let mut cut_index = 0;
    let mut cut_bottom = y;
    let mut camera_bottom = y;
    let mut cameras = Vec::new().into_iter().peekable();
    let mut filmed = false;
    let size = slot - 2.;
    let mut i = 0;
    while i < s.pieces.len() {
        let p = &s.pieces[i];
        let first_clip = i == 0 || s.pieces[i - 1].clip != p.clip;
        let c = &state.doc.timeline.clips[p.clip];
        if first_clip && available {
            let track = state
                .doc
                .assets
                .iter()
                .find(|a| a.id == c.asset_id)
                .and_then(|a| a.camera_track.as_ref());
            let legacy_insert = c
                .inserted_speech
                .as_ref()
                .is_some_and(|m| m.has_generated_webcam())
                && track.is_none_or(|t| t.active_source.is_recorded());
            filmed = !legacy_insert
                && track.is_some_and(|t| {
                    t.recorded_path().is_some()
                        && t.narration_camera
                            .as_ref()
                            .is_none_or(|layer| layer.original_visible)
                });
            cameras = openscreen_core::narration_dsl::camera_spans(&state.doc, c)
                .into_iter()
                .peekable();
        }
        let row_time = playback(p.time.start);
        let mut px = text_x;
        let mut j = i;
        let mut words = vec![];
        while j < s.pieces.len() {
            let q = &s.pieces[j];
            if q.clip != p.clip {
                break;
            }
            let gap = q.gap();
            let gap_row = gap && (q.time.end - q.time.start >= 0.75 || j == i);
            if j > i && (gap_row || (playback(q.time.start) - row_time >= 1.88 && j >= i + 2)) {
                break;
            }
            // Pasted or imported words may include a line break. Keep one
            // display character per caret position within this timed row.
            let value = s.slice(q.range.clone()).replace(['\r', '\n', '\t'], " ");
            let w = if gap_row {
                room
            } else if gap {
                21.
            } else {
                crate::inspector_layout::estimate_prose_word_width(&value, false, room)
            };
            if j > i && px + w > text_x + room {
                break;
            }
            let selected = active >= q.range.start && active <= q.range.end;
            let act = if n.generating() {
                Hit::None
            } else if gap {
                Hit::Narration(Action::Place(q.range.start))
            } else if c.is_synth_speech() {
                Hit::SelectInsertedSpeechClip(c.id.clone())
            } else {
                Hit::SelectTranscriptWord(q.word.clone().unwrap(), q.time.start)
            };
            let mut ctl = control(
                &format!("tr.word.{}.{}", p.clip + 1, q.range.start),
                rect(px, y + 1., w, if gap { 21. } else { 24. }),
                value,
                D::Tool,
                selected,
                act,
            );
            ctl.kind = Kind::WordChip;
            ctl.visual = if gap {
                Visual::SilencePill { trimmed: false }
            } else {
                Visual::ProseWord {
                    offset: Some(q.range.start),
                    active_playhead: selected,
                    trimmed: false,
                    edited: q.edited,
                    editing: false,
                    blanked: q.range.is_empty(),
                    synth: q.synth
                        || q.generated
                        || (q.take.is_none()
                            && c.inserted_speech.as_ref().is_some_and(|m| {
                                m.mode == openscreen_core::document::InsertedSpeechMode::Voice
                            })),
                    pending_camera: q.camera,
                }
            };
            words.push(ctl);
            px += w + 3.0;
            j += 1;
            if gap_row {
                break;
            }
        }
        let last = &s.pieces[j - 1];
        let h = if p.gap() {
            23.
        } else {
            ((playback(last.time.end) - row_time) as f32 * 18.).clamp(27., 36.)
        };
        for word in &mut words {
            word.rect.y = y + (h - word.rect.height) * 0.5;
        }
        let label = if empty_untranscribed {
            String::new()
        } else {
            clock(row_time, fr)
        };
        list.push(control(
            &format!("tr.time.{}", p.range.start),
            rect(row_x, y, width - rail, h),
            label,
            D::Row {
                first: p.range.start,
                last: last.range.end,
                gutter: gutter as u16,
            },
            p.range.start <= active && active <= last.range.end,
            Hit::Narration(Action::Place(p.range.start)),
        ));
        if first_clip && !empty_untranscribed {
            let mut mark = control(
                &format!("tr.clipHdr.{}", p.clip + 1),
                rect(row_x, y, clip_w, h),
                (p.clip + 1).to_string(),
                D::Clip,
                c.is_synth_speech(),
                if c.is_synth_speech() {
                    Hit::SelectInsertedSpeechClip(c.id.clone())
                } else {
                    Hit::Narration(Action::Place(p.range.start))
                },
            );
            mark.value_label = p.range.start.to_string();
            list.push(mark);
        }
        if available {
            // A collapsed span lives at the join, never on a blank text row.
            // Keep each cut independently clickable when several share a line.
            while let Some(cut) = s.cuts.get(cut_index) {
                if cut.end > last.time.end + EPS && j != s.pieces.len() {
                    break;
                }
                let top = (y + (h - size) * 0.5).max(cut_bottom);
                let seconds = output_duration_of_raw_span(cut.start, cut.end, &speeds);
                list.push(cut_marker(
                    cut_index,
                    cut.start,
                    seconds,
                    playback(cut.start),
                    fr,
                    rect(x, top, size, size),
                ));
                cut_index += 1;
                cut_bottom = top + slot;
            }
            // One handle per replacement. Its target is an immutable source
            // interval, independent of how the current transcript wraps.
            while let Some(span) =
                cameras.next_if(|span| span.start < source(c, last.time.end) - EPS)
            {
                if span.end <= source(c, p.time.start) + EPS {
                    continue;
                }
                let title = match (fr, filmed) {
                    (true, true) => "Rétablir la caméra filmée",
                    (true, false) => "Retirer la caméra générée",
                    (false, true) => "Restore recorded camera",
                    (false, false) => "Remove generated camera",
                };
                let begin = clock(playback(crate::narration::raw(c, span.start)), fr);
                let end = clock(playback(crate::narration::raw(c, span.end)), fr);
                let top = (y + (h - size) * 0.5).max(camera_bottom);
                list.push(control(
                    &format!("tr.restore.camera.{}.{}", c.id, span.start),
                    rect(x + 2. * slot, top, size, size),
                    format!("{title} · {begin} – {end}"),
                    D::RestoreMarker(RestoreKind::Camera),
                    false,
                    Hit::Narration(Action::RestoreCamera {
                        clip_id: c.id.clone(),
                        span,
                    }),
                ));
                camera_bottom = top + slot;
            }
            if let Some(recovery) = VoiceRestore::for_words(s.pieces[i..j].iter()) {
                let span = source(c, p.time.start)..source(c, last.time.end);
                let mut label = match (recovery, fr) {
                    (VoiceRestore::Original, true) => "Rétablir le texte et la voix d’origine",
                    (VoiceRestore::Original, false) => "Restore original text and voice",
                    (VoiceRestore::RemoveGenerated, true) => {
                        "Retirer la voix générée et garder le texte"
                    }
                    (VoiceRestore::RemoveGenerated, false) => {
                        "Remove generated voice and keep the text"
                    }
                }
                .to_owned();
                if recovery == VoiceRestore::Original {
                    let mut saved: Vec<_> = timeline
                        .erased_narration
                        .iter()
                        .filter(|e| {
                            crate::narration_media::is_original(c, e)
                                && e.word.start_sec < span.end - EPS
                                && e.word.end_sec > span.start + EPS
                                && s.word_visible(c, &e.word)
                        })
                        .map(|e| &e.word)
                        .collect();
                    // Older documents retain partial corrections on the word itself.
                    if let Some(tr) = state
                        .doc
                        .transcripts
                        .iter()
                        .find(|t| t.asset_id == c.asset_id)
                    {
                        let legacy: Vec<_> = tr
                            .words
                            .iter()
                            .filter(|w| {
                                !c.is_synth_speech()
                                    && w.original_text.is_some()
                                    && w.start_sec < span.end - EPS
                                    && w.end_sec > span.start + EPS
                                    && s.word_visible(c, w)
                                    && !saved.iter().any(|e| {
                                        e.start_sec < w.end_sec - EPS
                                            && e.end_sec > w.start_sec + EPS
                                    })
                            })
                            .collect();
                        saved.extend(legacy);
                    }
                    saved.sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));
                    let text = saved
                        .iter()
                        .map(|w| w.original_text.as_deref().unwrap_or(&w.text).trim())
                        .collect::<Vec<_>>()
                        .join(" ");
                    if !text.is_empty() {
                        let mut preview: String = text.chars().take(40).collect();
                        if preview.len() < text.len() {
                            preview.push('…');
                        }
                        label.push_str(&format!(" · {preview}"));
                    }
                }
                list.push(control(
                    &format!("tr.restore.voice.{}", p.range.start),
                    rect(x + slot, y + (h - size) * 0.5, size, size),
                    label,
                    D::RestoreMarker(RestoreKind::Narration(recovery)),
                    false,
                    Hit::Narration(Action::RestoreRow {
                        clip_id: c.id.clone(),
                        span,
                    }),
                ));
            }
        }
        list.extend(words);
        y += h;
        i = j;
    }
    // A fully cut project has no text anchor. Its restore handle must
    // remain accessible even when there is no previous or following word.
    if available && s.pieces.is_empty() {
        for (index, cut) in s.cuts.iter().enumerate() {
            let duration = output_duration_of_raw_span(cut.start, cut.end, &speeds);
            list.push(cut_marker(
                index,
                cut.start,
                duration,
                playback(cut.start),
                fr,
                rect(x, cut_bottom, size, size),
            ));
            cut_bottom += slot;
        }
    }
    y = y.max(cut_bottom).max(camera_bottom);
    let mut footer = Vec::new();
    let fh = footer_controls(state, &s, x, width, &mut footer);
    let footer_top = body.y + body.height - fh.min(body.height);
    let total = (y - body.y + fh + 9.).max(body.height);
    let scroll = state
        .inspector_scroll_y
        .clamp(0., (total - body.height).max(0.));
    for widget in &mut list {
        widget.rect.y -= scroll;
    }
    if available && n.focused && !n.dragging && !state.playing && !n.menu_dismissed {
        // Lay out the popover *after* scrolling. Its height must never feed back
        // into word positions, the scroll extent, or the follow-playhead logic.
        let selection = n.selection();
        let start = selection.start.min(s.text.len());
        let end = selection.end.min(s.text.len());
        if let (Some(first), Some(last)) = (row_at(&list, start), row_at(&list, end)) {
            let below = last.y + last.height;
            if first.y < footer_top && below > body.y {
                let left = list
                    .iter()
                    .find(|c| {
                        offset(c)
                            .is_some_and(|o| o <= start && start <= o + c.label.chars().count())
                    })
                    .map_or(text_x, |c| c.rect.x);
                // Reserve the caret row first. On a short inspector use the
                // empty rail beside the adjacent row to fit one line of tools.
                let anchor = if active == start { first } else { last };
                let space = (anchor.y - body.y)
                    .max(footer_top - anchor.y - anchor.height) - 4.;
                let bounds = if space < 73. {
                    rect(body.x + 5., 0., body.width - 12., space)
                } else {
                    rect(row_x, 0., width - rail, space)
                };
                let from = list.len();
                context_controls(
                    state,
                    &s,
                    active,
                    bounds,
                    left,
                    playback,
                    &mut list,
                );
                if let Some(bg) = list.get(from) {
                    let h = bg.rect.height;
                    let top = if below + 4. + h <= footer_top {
                        below + 4.
                    } else if first.y - 4. - h >= body.y {
                        first.y - 4. - h
                    } else if footer_top - anchor.y - anchor.height >= anchor.y - body.y {
                        anchor.y + anchor.height + 4.
                    } else {
                        anchor.y - 4. - h
                    };
                    let pos = top.clamp(body.y, (footer_top - h).max(body.y));
                    let dy = pos - bg.rect.y;
                    if pos < anchor.y + anchor.height && pos + h > anchor.y && state.narration_shortage() > EPS {
                        // At very small heights, keep the live draft visible.
                        // A fresh click opens the tools again.
                        list.truncate(from);
                    } else {
                        for c in &mut list[from..] {
                            c.rect.y += dy;
                        }
                    }
                }
            }
        }
    }
    list.push(control(
        "tr.footer",
        rect(body.x, footer_top, body.width, fh),
        "",
        D::Footer,
        false,
        Hit::None,
    ));
    for mut item in footer {
        item.rect.y += footer_top;
        list.push(item);
    }
    (list, total)
}

fn cut_marker(
    index: usize,
    start: f64,
    duration: f64,
    at: f64,
    fr: bool,
    rect: RectF,
) -> PanelControl {
    let label = if fr {
        format!(
            "Annuler la coupe à {} · Durée {}",
            clock(at, fr),
            clock(duration, fr)
        )
    } else {
        format!(
            "Undo cut at {} · Duration {}",
            clock(at, fr),
            clock(duration, fr)
        )
    };
    control(
        &format!("tr.restore.cut.{index}"),
        rect,
        label,
        D::RestoreMarker(RestoreKind::Cuts),
        false,
        Hit::Narration(Action::RestoreCut { start }),
    )
}

fn tool(list: &mut Vec<PanelControl>, r: RectF, s: &str, action: Action, on: bool) {
    let deco = match action {
        Action::Generate
        | Action::Configure
        | Action::Confirm
        | Action::Keep(true)
        | Action::Stop => D::Primary,
        Action::Retake | Action::RetakeCamera => D::Choice,
        Action::CompleteVoice
        | Action::CompleteCamera
        | Action::ReincludeVoice
        | Action::ReincludeCamera => D::Complete,
        Action::Mode(_) => D::Segment,
        _ => D::Tool,
    };
    list.push(control(
        &format!("tr.tool.{action:?}"),
        r,
        s,
        deco,
        on,
        Hit::Narration(action),
    ));
}
pub(crate) fn voice_title(state: &EditorPilotState) -> &'static str {
    match (
        state.locale.starts_with("fr"),
        state.narration.take_has_text,
    ) {
        (true, true) => "Garder la voix enregistrée ?",
        (false, true) => "Keep your recording?",
        (true, false) => "Transcription indisponible",
        (false, false) => "Transcript unavailable",
    }
}

pub(crate) fn voice_dialog(state: &EditorPilotState, w: f32, h: f32) -> (RectF, Vec<PanelControl>) {
    let n = &state.narration;
    let fr = state.locale.starts_with("fr");
    let tr = |fr_label, en| if fr { fr_label } else { en };
    let width = (w - 32.).clamp(268., 436.);
    let height = (if width < 355.0_f32 { 240.0_f32 } else { 218.0_f32 }).min((h - 32.0).max(180.0));
    let panel = rect(
        ((w - width) * 0.5).round(),
        ((h - height) * 0.5).round().max(16.),
        width,
        height,
    );
    let mut list = Vec::new();
    let x = panel.x + 24.;
    let inner = width - 48.;
    let status = if !n.mic_status.is_empty() {
        &n.mic_status
    } else {
        tr("Le texte est déjà dans le transcript. Vous pouvez aussi garder la voix de cette prise.",
           "Your text is already in the transcript. You can also keep the audio from this take.")
    };
    list.push(control(
        "dlg.voice.info",
        rect(x, panel.y + 54., inner, height - 168.),
        status,
        D::Note,
        !n.take_has_text,
        Hit::None,
    ));
    let play = if n.listen_until.is_some() {
        tr("Arrêter", "Stop")
    } else {
        tr("Réécouter", "Play recording")
    };
    tool(
        &mut list,
        rect(x, panel.y + height - 110., inner, 34.),
        &format!("{play}  ·  {}", clock(n.elapsed, fr)),
        Action::Listen,
        n.listen_until.is_some(),
    );
    let left = (inner - 10.) * 0.43;
    let y = panel.y + height - 56.;
    let (label, action) = if n.take_has_text {
        (tr("Texte seul", "Text only"), Action::Keep(false))
    } else {
        (tr("Annuler", "Cancel"), Action::Cancel)
    };
    tool(&mut list, rect(x, y, left, 36.), label, action, false);
    tool(
        &mut list,
        rect(x + left + 10., y, inner - left - 10., 36.),
        tr("Garder la voix", "Keep recording"),
        Action::Keep(true),
        true,
    );
    (panel, list)
}

fn footer_controls(
    state: &EditorPilotState,
    s: &Sheet,
    x: f32,
    w: f32,
    list: &mut Vec<PanelControl>,
) -> f32 {
    let n = &state.narration;
    let fr = state.locale.starts_with("fr");
    let tr = |fr_label, en| if fr { fr_label } else { en };
    let cancel = tr("Annuler", "Cancel");
    let note = |list: &mut Vec<_>, text: String, y: f32, h: f32| {
        list.push(control(
            &format!("tr.status.{y}"),
            rect(x, y, w, h),
            text,
            D::Note,
            false,
            Hit::None,
        ))
    };
    if n.recording {
        let mut meter = control(
            "tr.recording",
            rect(x, 6., w, 26.),
            format!(
                "{}   {}",
                tr("Enregistrement", "Recording"),
                clock(n.elapsed, fr)
            ),
            D::Meter,
            true,
            Hit::None,
        );
        meter.slider_frac = state.rec_mic_level.clamp(0., 1.);
        list.push(meter);
        note(list, n.mic_status.clone(), 32., 22.);
        let b = (w - 6.) * 0.39;
        tool(list, rect(x, 58., b, 32.), cancel, Action::Cancel, false);
        tool(
            list,
            rect(x + b + 6., 58., w - b - 6., 32.),
            tr("Arrêter", "Stop"),
            Action::Stop,
            true,
        );
        return 98.;
    }
    if n.transcribing {
        note(
            list,
            tr("Transcription locale…", "Transcribing locally…").into(),
            8.,
            27.,
        );
        tool(list, rect(x, 41., w, 30.), cancel, Action::Cancel, false);
        return 81.;
    }
    if let Some(progress) = &n.generation {
        let mut card = control(
            "tr.progress",
            rect(x, 8., w, 83.),
            progress.title(fr),
            D::Progress,
            false,
            Hit::None,
        );
        card.value_label = progress.detail(fr);
        list.push(card);
        if !progress.cancelling {
            tool(
                list,
                rect(x + w - 70., 8., 70., 26.),
                cancel,
                Action::Cancel,
                false,
            );
        }
        return 99.;
    }
    if n.generation_open {
        list.push(control(
            "tr.review",
            rect(x, 6., w, 24.),
            tr("Bilan de génération", "Generation summary"),
            D::Heading,
            false,
            Hit::None,
        ));
        let plan = crate::narration_media::review(state);
        let setup = plan
            .as_ref()
            .err()
            .and_then(|e| e.downcast_ref::<crate::narration_media::Setup>());
        let can_generate = plan.as_ref().is_ok_and(|p| !p.empty());
        let msg = if let Some(issue) = setup {
            crate::narration_media::hint(*issue, state).into()
        } else if !n.media_status.is_empty() {
            n.media_status.clone()
        } else {
            match &plan {
                Ok(p) => crate::narration_media::summary(state, p),
                Err(e) => e.to_string(),
            }
        };
        let h = ((msg.chars().count() as f32 * 6.7 / w).ceil() * 18.).clamp(38., 92.);
        note(list, msg, 31., h);
        let y = h + 38.;
        let left = if can_generate || setup.is_some() {
            w * 0.32
        } else {
            w
        };
        tool(
            list,
            rect(x, y, left, 30.),
            tr("Retour", "Back"),
            Action::Cancel,
            false,
        );
        let next = rect(x + left + 6., y, w - left - 6., 30.);
        if setup.is_some() {
            tool(
                list,
                next,
                tr("Ouvrir les paramètres", "Open settings"),
                Action::Configure,
                true,
            );
        } else if can_generate {
            tool(
                list,
                next,
                tr("Confirmer et générer", "Confirm generation"),
                Action::Confirm,
                true,
            );
        }
        return y + 38.;
    }
    let requests = state.requests_for_sheet(s);
    let queued_voice = requests.iter().filter(|r| r.voice).count();
    let queued_camera = requests.iter().filter(|r| r.camera).count();
    let edited_with_camera = s
        .pieces
        .iter()
        .filter(|p| p.has_text && p.edited && p.has_camera && !p.camera && !p.camera_opt_out)
        .count();
    let mut y = 8.;
    let short = state.narration_shortage();
    if short > EPS {
        note(
            list,
            if fr {
                format!("Il manque {short:.1} s").replace('.', ",")
            } else {
                format!("{short:.1} s needed")
            },
            y,
            26.,
        );
        if let Some(msg) = list.last_mut() {
            msg.rect.width = w * 0.55;
        }
        tool(
            list,
            rect(x + w * 0.57, y, w * 0.43, 26.),
            tr("Prolonger", "Extend"),
            Action::Extend,
            false,
        );
        y += 32.;
    } else if let Some(msg) = [&n.notice, &n.mic_status, &n.media_status]
        .into_iter()
        .find(|v| !v.is_empty())
    {
        note(list, msg.clone(), y, 32.);
        y += 36.;
    } else if queued_voice > 0 || queued_camera > 0 {
        let mut parts = Vec::new();
        if queued_voice > 0 {
            parts.push(if fr {
                format!("{queued_voice} voix en file")
            } else if queued_voice == 1 {
                "1 voice queued".into()
            } else {
                format!("{queued_voice} voices queued")
            });
        }
        if queued_camera > 0 {
            parts.push(if fr {
                format!(
                    "{queued_camera} {}",
                    if queued_camera == 1 {
                        "caméra en file"
                    } else {
                        "caméras en file"
                    }
                )
            } else if queued_camera == 1 {
                "1 camera queued".into()
            } else {
                format!("{queued_camera} cameras queued")
            });
        }
        let suffix = tr(" · Clique sur Générer", " · Click Generate");
        note(list, format!("{}{suffix}", parts.join(" · ")), y, 28.);
        y += 32.;
    }
    let generate_w = if w >= 360. { 120. } else { 106. };
    let mic_w = if w >= 380. { 86. } else { 32. };
    let right = x + w - generate_w;
    let compact = w < 300.;
    let area = if compact {
        w
    } else {
        w - generate_w - mic_w - 28.
    };
    let label_w = if area >= 216. { 74. } else { 0. };
    if label_w > 0. {
        list.push(control(
            "tr.complete",
            rect(x, y, label_w, 31.),
            tr("Compléter", "Fill in"),
            D::Heading,
            false,
            Hit::None,
        ));
    }
    let voice_w = ((area - label_w - 5.) * 0.43).min(68.);
    let camera_w = (area - label_w - 5. - voice_w).min(86.);
    for (action, button, title, num, queued) in [
        (
            Action::CompleteVoice,
            rect(x + label_w, y, voice_w, 31.),
            tr("Voix", "Voice"),
            requests.iter().filter(|r| r.missing_voice).count(),
            queued_voice,
        ),
        (
            Action::CompleteCamera,
            rect(x + label_w + voice_w + 5., y, camera_w, 31.),
            tr("Caméra", "Camera"),
            requests.iter().filter(|r| r.missing_camera).count(),
            queued_camera,
        ),
    ] {
        let voice = action == Action::CompleteVoice;
        let skipped = num == 0
            && s.pieces.iter().any(|p| {
                if voice {
                    p.skipped_voice()
                } else {
                    p.skipped_camera()
                }
            });
        let action = match (skipped, voice) {
            (true, true) => Action::ReincludeVoice,
            (true, false) => Action::ReincludeCamera,
            _ => action,
        };
        let label = if num == 0 && !skipped && queued > 0 && queued <= 9 && button.width >= 62. {
            format!("{title} · {queued}")
        } else {
            title.to_owned()
        };
        tool(list, button, &label, action, num > 0 || skipped);
        list.last_mut().unwrap().value_label = if skipped {
            if voice {
                tr(
                    "Réactiver la voix sur les passages exclus",
                    "Include previously skipped silent passages for voice",
                )
            } else {
                tr(
                    "Réactiver la caméra sur les passages exclus",
                    "Include previously skipped passages without a camera",
                )
            }
            .into()
        } else if num > 0 {
            let hint = match (voice, fr) {
                (true, true) => "Préparer la voix sur les passages muets",
                (false, true) => "Préparer la caméra là où elle manque",
                (true, false) => "Prepare speech for silent passages",
                (false, false) => "Prepare camera where missing",
            };
            format!("{hint} · {num}")
        } else if !s.pieces.iter().any(|p| !p.gap()) {
            tr(
                "Écris ou transcris un passage",
                "Write or transcribe a passage",
            )
            .into()
        } else if queued > 0 {
            match (voice, fr, queued == 1) {
                (true, true, true) => {
                    "1 passage déjà en file pour la voix · Clique sur Générer".into()
                }
                (true, true, false) => {
                    format!("{queued} passages déjà en file pour la voix · Clique sur Générer")
                }
                (false, true, true) => {
                    "1 passage déjà en file pour la caméra · Clique sur Générer".into()
                }
                (false, true, false) => {
                    format!("{queued} passages déjà en file pour la caméra · Clique sur Générer")
                }
                (true, false, true) => {
                    "1 passage already queued for voice · Click Generate".into()
                }
                (true, false, false) => {
                    format!("{queued} passages already queued for voice · Click Generate")
                }
                (false, false, true) => {
                    "1 passage already queued for camera · Click Generate".into()
                }
                (false, false, false) => {
                    format!("{queued} passages already queued for camera · Click Generate")
                }
            }
        } else if !voice && edited_with_camera > 0 {
            tr(
                "Caméra enregistrée présente · Clique sur un mot modifié pour la refaire",
                "Recorded camera present · Select an edited word to redo camera",
            )
            .into()
        } else if voice {
            tr(
                "Chaque passage a déjà une voix",
                "Every passage already has voice audio",
            )
            .into()
        } else {
            tr(
                "Chaque passage a déjà une caméra",
                "Every passage already has camera video",
            )
            .into()
        };
    }
    if compact {
        y += 36.;
    }
    let insert = if n.focused {
        n.mode == Mode::Insert
    } else {
        !s.piece(s.at_time(state.timeline_sec))
            .is_some_and(|p| p.gap())
    };
    tool(
        list,
        rect(right - 8. - mic_w, y, mic_w, 31.),
        if insert {
            tr(
                "Insérer une prise sur une image fixe",
                "Insert a recording on a still frame",
            )
        } else {
            tr("Enregistrer sur la vidéo", "Record over the video")
        },
        Action::Mic,
        false,
    );
    list.last_mut().unwrap().value_label = crate::narration::Editor::MIC_SHORTCUT.into();
    let pending = requests.iter().filter(|r| r.voice || r.camera).count();
    let mut button = control(
        "tr.generate",
        rect(right, y, generate_w, 31.),
        tr("Générer", "Generate"),
        if short > EPS { D::Tool } else { D::Primary },
        short <= EPS,
        if short > EPS { Hit::None } else { Hit::Narration(Action::Generate) },
    );
    if pending > 0 {
        button.value_label = if pending > 99 {
            "99+".into()
        } else {
            pending.to_string()
        };
    }
    list.push(button);
    y + 36.
}

fn shortcut(list: &mut Vec<PanelControl>, r: RectF, fr: bool, action: Hit, word: Option<&str>) {
    let cut = !matches!(action, Hit::Narration(Action::Erase));
    let (keys, title) = match (fr, cut) {
        (true, false) => ("Retour arrière", "Effacer la voix"),
        (true, true) => ("Ctrl + Retour arrière", "Couper la vidéo"),
        (false, false) => ("Backspace", "Erase voice"),
        (false, true) => ("Ctrl + Backspace", "Cut video"),
    };
    let mut hint = control(
        if cut { "tr.cut" } else { "tr.erase" },
        r,
        keys,
        D::Shortcut,
        false,
        action,
    );
    // Keep the keycaps stable. A click targets a word, while plain
    // Backspace at a caret still removes a single character.
    hint.value_label = match (fr, cut, word) {
        (true, false, Some(word)) => {
            format!("Effacer « {word} » au clic · Un caractère au clavier")
        }
        (false, false, Some(word)) => {
            format!("Click to erase “{word}” · One character by keyboard")
        }
        (true, true, Some(word)) => format!("Couper la vidéo sur « {word} »"),
        (false, true, Some(word)) => format!("Cut video at “{word}”"),
        (_, _, None) => title.into(),
    };
    list.push(hint);
}

/// Compute local coordinates for the floating tools, independent of scrolling.
fn context_controls(
    state: &EditorPilotState,
    s: &Sheet,
    at: usize,
    bounds: RectF,
    left: f32,
    playback: impl Fn(f64) -> f64,
    list: &mut Vec<PanelControl>,
) {
    let n = &state.narration;
    let Some(piece) = s.piece(at) else {
        return;
    };
    let fr = state.locale.starts_with("fr");
    let tr = |a, b| if fr { a } else { b };
    let selection = n.selection();
    let voice = s.voice_choice(selection.clone());
    let selected = !selection.is_empty()
        && (voice.is_some()
            || s.pieces
                .iter()
                .any(|p| p.gap() && selection.contains(&p.range.start)));
    if !selected && !selection.is_empty() {
        return;
    }
    let wanted = if voice.is_some() {
        486.
    } else if selected || piece.gap() {
        252.
    } else {
        return;
    };
    let width = bounds.width.min(wanted);
    let x = left.min(bounds.x + bounds.width - width).max(bounds.x) + 5.;
    let w = width - 10.;
    let mut y = bounds.y + 8.;
    let menu = list.len();
    list.push(control(
        "tr.menu",
        rect(x - 5., y - 5., width, 0.),
        "",
        D::Menu,
        false,
        Hit::None,
    ));
    // Modes are a property of the caret, shared by typing and the microphone.
    // Keep them reachable on silence even after switching to Insert.
    let stacked = voice.is_some() && w < 342. && (w < 300. || bounds.height >= 73.);
    let modes_w = if stacked {
        w
    } else if voice.is_some() {
        (w * 0.36).clamp(112., 150.)
    } else {
        // Keep a silence on one row, with the same tools in both modes.
        (w - 86.).max(w * 0.60)
    };
    let gap = if stacked { 0. } else { modes_w + 6. };
    for (i, (mode, title)) in [
        (Mode::Insert, tr("Insertion", "Insert")),
        (Mode::Overtype, tr("Refrappe", "Overtype")),
    ]
    .into_iter()
    .enumerate()
    {
        tool(
            list,
            rect(x + i as f32 * modes_w * 0.5, y, modes_w * 0.5, 30.),
            title,
            Action::Mode(mode),
            n.mode == mode,
        );
    }
    if stacked {
        y += 33.;
    }
    let right = x + gap;
    let room = w - gap;
    if let Some(on) = voice {
        let word = (!selected).then(|| s.slice(piece.range.clone()));
        let (mute, cut) = if room < 276. { (44., 71.) } else { (52., 83.) };
        let voice_w = room - mute - cut;
        let choice_gap = 2.;
        let choices_w = (voice_w - choice_gap - 2.).max(40.);
        let half = choices_w * 0.45;
        let target = s.camera_target(selection);
        let camera_on = s.selected_words(target.clone()).all(|p| p.camera);
        let existing = s.selected_words(target).any(|p| p.has_camera);
        tool(
            list,
            rect(right, y, half, 30.),
            tr("Voix", "Voice"),
            Action::Retake,
            on,
        );
        tool(
            list,
            rect(right + half + choice_gap, y, choices_w - half, 30.),
            tr("Caméra", "Camera"),
            Action::RetakeCamera,
            camera_on,
        );
        list.last_mut().unwrap().value_label = if camera_on {
            tr("Ne pas générer la caméra", "Skip camera generation")
        } else if existing {
            tr(
                "Refaire la caméra lors de la génération",
                "Redo camera when generating",
            )
        } else {
            tr(
                "Créer la caméra lors de la génération",
                "Create camera when generating",
            )
        }
        .into();
        shortcut(
            list,
            rect(right + voice_w, y, mute, 30.),
            fr,
            Hit::Narration(Action::Erase),
            word.as_deref(),
        );
        shortcut(
            list,
            rect(right + voice_w + mute, y, cut, 30.),
            fr,
            Hit::Narration(Action::Cut),
            word.as_deref(),
        );
    } else {
        shortcut(
            list,
            rect(right, y, room, 30.),
            fr,
            Hit::Narration(Action::Cut),
            None,
        );
        if !selected {
            let duration = clock(playback(piece.time.end) - playback(piece.time.start), fr);
            list.last_mut().unwrap().value_label = if fr {
                format!("Couper ce silence · {duration}")
            } else {
                format!("Cut this silence · {duration}")
            };
        }
    }
    y += 30.;
    list[menu].rect.height = y - bounds.y + 2.;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::ThemeMode;

    #[test]
    fn mode_transition_immediately_updates_insert_overtype_pills_and_choice_separation() {
        let mut doc = create_demo_project_document();
        doc.timeline.trim_ranges.clear();
        doc.timeline.speed_ranges.clear();
        let mut st = EditorPilotState::new(doc, ThemeMode::Dark, "fr");
        st.mode = EditorWorkspaceMode::Edit;
        st.inspector_open = true;
        st.facet = InspectorFacet::Transcript;

        let s = Sheet::new(&st.doc);
        let first_word = s.pieces.iter().find(|p| !p.gap()).expect("spoken word");
        st.narration_place(&s, first_word.range.start, false);
        st.narration.mode = Mode::Overtype;

        let body = rect(1040., 48., 400., 800.);
        let (overtype_items, _) = controls(&st, body);
        let ins_before = overtype_items
            .iter()
            .find(|c| c.action == Hit::Narration(Action::Mode(Mode::Insert)))
            .expect("Insert mode pill");
        let ovr_before = overtype_items
            .iter()
            .find(|c| c.action == Hit::Narration(Action::Mode(Mode::Overtype)))
            .expect("Overtype mode pill");
        assert!(!ins_before.active);
        assert!(ovr_before.active);

        // Voice and Camera choice pills are cleanly separated with non-overlapping rects.
        let voice = overtype_items
            .iter()
            .find(|c| c.action == Hit::Narration(Action::Retake))
            .expect("Voice choice");
        let camera = overtype_items
            .iter()
            .find(|c| c.action == Hit::Narration(Action::RetakeCamera))
            .expect("Camera choice");
        assert_eq!(voice.visual, Visual::Narration(D::Choice));
        assert_eq!(camera.visual, Visual::Narration(D::Choice));
        assert!(
            camera.rect.x >= voice.rect.x + voice.rect.width + 1.5,
            "Voice and Camera choice pills must have clean horizontal separation"
        );

        // Simulate openscreen-core auto-switching n.mode from Overtype -> Insert at clip boundary.
        st.narration.mode = Mode::Insert;
        let (insert_items, _) = controls(&st, body);
        let ins_after = insert_items
            .iter()
            .find(|c| c.action == Hit::Narration(Action::Mode(Mode::Insert)))
            .expect("Insert mode pill after auto-switch");
        let ovr_after = insert_items
            .iter()
            .find(|c| c.action == Hit::Narration(Action::Mode(Mode::Overtype)))
            .expect("Overtype mode pill after auto-switch");
        assert!(ins_after.active);
        assert!(!ovr_after.active);

        let mic_after = insert_items
            .iter()
            .find(|c| c.action == Hit::Narration(Action::Mic))
            .expect("Mic action after auto-switch");
        assert!(mic_after.label.contains("Insérer"));
    }

    #[test]
    fn queued_voice_and_camera_show_inline_status_and_clear_tooltips() {
        let mut doc = create_demo_project_document();
        doc.timeline.trim_ranges.clear();
        doc.timeline.speed_ranges.clear();
        // Queue all words so neither CompleteVoice nor CompleteCamera has unqueued gaps.
        let tr = doc.transcripts.first_mut().expect("transcript");
        for w in &mut tr.words {
            w.source = Some(openscreen_core::document::WordSource::Synth);
            w.camera_requested = Some(true);
        }
        let mut st = EditorPilotState::new(doc, ThemeMode::Dark, "en");
        st.mode = EditorWorkspaceMode::Edit;
        st.inspector_open = true;
        st.facet = InspectorFacet::Transcript;

        let body = rect(1040., 48., 440., 800.);
        let (items, _) = controls(&st, body);

        let status = items
            .iter()
            .find(|c| c.id.starts_with("tr.status."))
            .expect("inline queued summary");
        assert!(
            status.label.contains("queued") && status.label.contains("Generate"),
            "expected inline queued guidance, got: {:?}",
            status.label
        );

        let voice = items
            .iter()
            .find(|c| c.action == Hit::Narration(Action::CompleteVoice))
            .expect("CompleteVoice button");
        assert!(
            voice.value_label.contains("queued for voice")
                && voice.value_label.contains("Generate"),
            "expected unambiguous queued voice tooltip, got: {:?}",
            voice.value_label
        );
        assert!(
            voice.label.contains('1'),
            "expected queued count on Voice pill, got: {:?}",
            voice.label
        );

        let camera = items
            .iter()
            .find(|c| c.action == Hit::Narration(Action::CompleteCamera))
            .expect("CompleteCamera button");
        assert!(
            camera.value_label.contains("queued for camera")
                && camera.value_label.contains("Generate"),
            "expected unambiguous queued camera tooltip, got: {:?}",
            camera.value_label
        );
        assert!(
            camera.label.contains('1'),
            "expected queued count on Camera pill, got: {:?}",
            camera.label
        );
    }

    #[test]
    fn edited_word_with_existing_camera_explains_why_camera_is_kept() {
        let mut doc = create_demo_project_document();
        doc.timeline.trim_ranges.clear();
        doc.timeline.speed_ranges.clear();
        let asset_id = doc.timeline.clips[0].asset_id.clone();
        if let Some(asset) = doc.assets.iter_mut().find(|a| a.id == asset_id) {
            asset.camera_track = Some(openscreen_core::document::AxcutCameraTrack {
                source_path: "cam.mp4".into(),
                visible: true,
                offset_ms: 0,
                active_source: openscreen_core::document::CameraTrackSource::Recorded,
                ..Default::default()
            });
        }
        let tr = doc.transcripts.first_mut().expect("transcript");
        tr.words[0].original_text = Some("before".into());
        tr.words[0].source = Some(openscreen_core::document::WordSource::User);
        let mut st = EditorPilotState::new(doc, ThemeMode::Dark, "en");
        st.mode = EditorWorkspaceMode::Edit;
        st.inspector_open = true;
        st.facet = InspectorFacet::Transcript;

        let body = rect(1040., 48., 440., 800.);
        let (items, _) = controls(&st, body);
        let camera = items
            .iter()
            .find(|c| c.action == Hit::Narration(Action::CompleteCamera))
            .expect("CompleteCamera button");
        assert!(
            camera.value_label.contains("Recorded camera present")
                || camera.value_label.contains("already has camera"),
            "expected clear camera tooltip for edited word, got: {:?}",
            camera.value_label
        );
    }
}
