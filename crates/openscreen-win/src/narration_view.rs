//! Native Transcript inspector. Coordinates are also used by keyboard navigation,
//! drag selection and the DirectWrite renderer.
use crate::narration::{Action, Sheet, EPS};
use crate::ui_model::*;
use openscreen_core::narration::recording::clock;
use ControlVisual as Visual;
mod writing;
pub(crate) use writing::reading;
use crate::transcript_review::Command as Review;
use InspectorControlAction as Hit;
use PanelControlKind as Kind;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Decoration {
    Row { first: usize, last: usize },
    Footer,
    Playhead,
    /// Its first offset and how many caret positions it holds.
    InlineGap(usize, usize),
    InsertBackground,
    CutText,
    Menu,
    RestoreCut,
    Progress,
    Take,
    Heading,
    Tool,
    Primary,
    Note,
    Hint,
    Mark(&'static str),
    Legend(&'static str),
}
use Decoration as D;

pub(crate) fn rect(x: f32, y: f32, width: f32, height: f32) -> RectF {
    RectF {
        x,
        y,
        width,
        height,
    }
}
pub(crate) fn control(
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
        Visual::Narration(D::InlineGap(at, _)) => Some(at),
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
    let projection = state
        .transcript_projection
        .get(&state.doc, state.scene_dirty);
    let s = &projection.sheet;
    let mut list = Vec::new();
    let x = body.x + 8.;
    let width = (body.width - 22.).max(156.);
    let fr = state.locale.starts_with("fr");
    let active = if n.focused && !state.playing {
        n.caret.min(s.text.len())
    } else {
        s.at_time(state.timeline_sec)
    };
    let mut y =
        crate::inspector_layout::push_transcript_status(state, x, width, body.y + 3., &mut list);
    if !n.generating()
        && matches!(state.stt_phase, SttPhase::Idle | SttPhase::Error)
        && s.untranscribed(&state.doc).is_some()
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
    let silence_count = openscreen_core::transcript_ops::count_transcript_silences(&state.doc);
    if !n.generating() && silence_count > 0 {
        list.push(control(
            "tr.removeAllSilences",
            rect(x, y, width, 30.),
            state
                .tr(
                    "settings.transcript.removeAllSilences",
                    "Remove all silences ({{n}})",
                )
                .replace("{{n}}", &silence_count.to_string()),
            D::Tool,
            false,
            Hit::RemoveAllTranscriptSilences,
        ));
        y += 38.;
    }

    let y = writing::flow(state, s, x, width, y, &mut list);
    let available = state.narration_tools_available();

    let mut footer = Vec::new();
    let fh = footer_controls(state, x, width, &mut footer);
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
                    .map_or(x, |c| c.rect.x);
                // Reserve the caret row first. On a short inspector use the
                // empty rail beside the adjacent row to fit one line of tools.
                let anchor = if active == start { first } else { last };
                let space = (anchor.y - body.y).max(footer_top - anchor.y - anchor.height) - 4.;
                let bounds = if space < 73. {
                    rect(body.x + 5., 0., body.width - 12., space)
                } else {
                    rect(x, 0., width, space)
                };
                let from = list.len();
                if !selection.is_empty() {
                    writing::selection(fr, bounds, left, &mut list);
                }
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
                    if pos < anchor.y + anchor.height
                        && pos + h > anchor.y
                        && state.narration_shortage() > EPS
                    {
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
        D::RestoreCut,
        false,
        Hit::Narration(Action::RestoreCut { start }),
    )
}

fn tool(list: &mut Vec<PanelControl>, r: RectF, s: &str, action: Action) {
    list.push(control(
        &format!("tr.tool.{action:?}"),
        r,
        s,
        D::Tool,
        false,
        Hit::Narration(action),
    ));
}
fn footer_controls(state: &EditorPilotState, x: f32, w: f32, list: &mut Vec<PanelControl>) -> f32 {
    let n = &state.narration;
    let fr = state.locale.starts_with("fr");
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
                if fr { "Annuler" } else { "Cancel" },
                Action::Cancel,
            );
        }
        return 99.;
    }
    writing::footer(state, x, w, list)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::ThemeMode;

    #[test]
    fn advanced_draft_keeps_selection_in_plain_writing_mode() {
        let doc = create_demo_project_document();
        let mut st = EditorPilotState::new(doc, ThemeMode::Dark, "fr");
        st.mode = EditorWorkspaceMode::Edit;
        st.inspector_open = true;
        st.facet = InspectorFacet::Transcript;
        let s = Sheet::new(&st.doc);
        let word = s.pieces.iter().find(|p| !p.gap()).unwrap();
        st.narration_place(&s, word.range.start, false);
        let body = rect(1040., 48., 400., 800.);
        assert!(menu(&controls(&st, body).0).is_none());
        st.narration_place(&s, word.range.end, true);
        let (overtype_items, _) = controls(&st, body);
        st.open_transcript_review().unwrap();
        st.apply_review_command(Review::Advanced).unwrap();
        let writing = controls(&st, body).0;
        assert!(!writing.iter().any(|c| matches!(
            c.action,
            Hit::Narration(Action::Retake | Action::RetakeCamera)
        )));
        assert!(!overtype_items
            .iter()
            .any(|c| matches!(c.action, Hit::Narration(Action::Mode(_)))));

        assert!(overtype_items
            .iter()
            .any(|c| c.action == Hit::Narration(Action::Cut)));
        assert!(overtype_items
            .iter()
            .any(|c| c.action == Hit::TranscriptReview(Review::Options)));
        assert!(!overtype_items.iter().any(|c| matches!(
            c.action,
            Hit::Narration(Action::Retake | Action::RetakeCamera)
                | Hit::TranscriptReview(Review::Restore)
        )));
    }

    #[test]
    fn prose_wraps_by_available_width_instead_of_speech_duration() {
        let mut st = EditorPilotState::new(create_demo_project_document(), ThemeMode::Dark, "fr");
        st.doc.timeline.trim_ranges.clear();
        st.doc.timeline.speed_ranges.clear();
        let same_row = |width| {
            let rows = controls(&st, rect(0., 0., width, 800.)).0;
            let y = |word| rows.iter().find(|c| c.label == word).unwrap().rect.y;
            y("Welcome") == y("native")
        };
        assert!(same_row(480.));
        assert!(!same_row(250.));
    }

    #[test]
    fn plain_writing_starts_with_inline_text_or_a_selectable_gap() {
        let mut st = EditorPilotState::new(create_demo_project_document(), ThemeMode::Dark, "fr");
        st.doc.timeline.trim_ranges.clear();
        for width in [310., 480.] {
            let rows = controls(&st, rect(20., 0., width, 800.)).0;
            assert!(!rows
                .iter()
                .any(|c| c.id.starts_with("tr.clipHdr.") || c.id.starts_with("tr.time.")));
            let first = rows.iter().find(|c| offset(c).is_some()).unwrap();
            assert_eq!(first.rect.x, 28.);
            assert!(rows
                .iter()
                .any(|c| matches!(c.visual, Visual::Narration(D::InlineGap(..)))));
            assert!(rows
                .iter()
                .all(|c| !matches!(c.visual, Visual::SilencePill { .. })));
        }
    }

    #[test]
    fn playhead_moves_within_silence_without_moving_selection() {
        let mut st = EditorPilotState::new(create_demo_project_document(), ThemeMode::Dark, "fr");
        let s = Sheet::new(&st.doc);
        let gap = s
            .pieces
            .iter()
            .max_by_key(|p| if p.gap() { p.range.len() } else { 0 })
            .unwrap();
        assert!(gap.gap());
        st.narration_place(&s, 2, false);
        st.narration_place(&s, 5, true);
        let original = st.narration.selection();
        let locate = |st: &EditorPilotState| {
            controls(st, rect(0., 0., 410., 800.))
                .0
                .into_iter()
                .find(|c| c.id == "tr.playhead")
                .unwrap()
                .rect
        };
        st.timeline_sec = gap.time.start;
        let first = locate(&st);
        st.timeline_sec = (gap.time.start + gap.time.end) / 2.;
        let second = locate(&st);
        assert!(first.x < second.x && first.y == second.y);
        assert_eq!(st.narration.selection(), original);
    }

    #[test]
    fn the_text_cursor_and_the_playhead_are_one_position() {
        let mut st = EditorPilotState::new(create_demo_project_document(), ThemeMode::Dark, "fr");
        let s = Sheet::new(&st.doc);
        let i = s.pieces.iter().position(|p| p.has_text && p.range.len() > 3).unwrap();
        let word = s.pieces[i].clone();
        // Placed after a word, the line stays there although the next piece starts then.
        st.narration_place(&s, word.range.end, false);
        assert_eq!(st.narration.spot(&s, st.timeline_sec), Some((i, 1.)));
        // Moving the time draws the exact instant, and writing starts at that letter.
        let step = (word.time.end - word.time.start) / word.range.len() as f64;
        st.timeline_sec = word.time.start + step * 2.3;
        let (at, f) = st.narration.spot(&s, st.timeline_sec).unwrap();
        assert!(at == i && (f * word.range.len() as f64 - 2.3).abs() < 1e-6);
        st.erase_script(true).unwrap();
        let mut expected: Vec<char> = s.slice(word.range.clone()).chars().collect();
        expected.remove(1);
        let after = Sheet::new(&st.doc);
        assert_eq!(after.slice(after.pieces[i].range.clone()), expected.iter().collect::<String>());
        let lines = controls(&st, rect(0., 0., 410., 800.)).0;
        assert_eq!(lines.iter().filter(|c| c.id == "tr.playhead").count(), 1);
    }

}
