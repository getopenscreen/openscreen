//! Plain writing surface. The text editor and timeline share the same sheet.
//! This surface never inspects generation jobs, drafts or voice/camera flags.
use super::*;

pub(super) fn footer(
    state: &EditorPilotState,
    x: f32,
    w: f32,
    list: &mut Vec<PanelControl>,
) -> f32 {
    let n = &state.narration;
    let fr = state.locale.starts_with("fr");
    let tr = |f, e| if fr { f } else { e };
    let mut y = 8.;
    if n.taking() {
        return take_card(state, x, w, list);
    }
    if let Some(msg) = [&n.notice, &n.media_status]
        .into_iter()
        .find(|msg| !msg.is_empty())
    {
        list.push(control(
            "tr.status",
            rect(x, y, w, 32.),
            msg.clone(),
            D::Note,
            false,
            Hit::None,
        ));
        y += 36.;
    }
    let mut options = control(
        "tr.options",
        rect(x, y, 31., 31.),
        "⋯",
        D::Tool,
        false,
        Hit::TranscriptReview(Review::Options),
    );
    options.value_label = tr("Options de transcription", "Transcript options").into();
    list.push(options);
    let generate = 122_f32.min(w - 78.);
    let mut mic = control(
        "tr.record",
        rect(x + 37., y, w - generate - 43., 31.),
        tr("Enregistrer", "Record"),
        D::Tool,
        false,
        Hit::Narration(Action::Record),
    );
    mic.value_label = tr("Enregistrer votre voix", "Record your voice").into();
    list.push(mic);
    list.push(control(
        "tr.generate",
        rect(x + w - generate, y, generate, 31.),
        tr("Générer…", "Generate…"),
        D::Primary,
        true,
        Hit::Narration(Action::Generate),
    ));
    y + 39.
}

/// The microphone is open, or the voice is being turned into text.
fn take_card(state: &EditorPilotState, x: f32, w: f32, list: &mut Vec<PanelControl>) -> f32 {
    let tr = |f, e| if state.locale.starts_with("fr") { f } else { e };
    let recording = state.narration.recording;
    let mut card = control(
        "tr.take",
        rect(x, 8., w, if recording.is_some() { 82. } else { 40. }),
        match recording {
            Some(t) => format!("{} · {}", tr("Enregistrement", "Recording"), clock(t, state.locale.starts_with("fr"))),
            None => tr("Transcription de votre voix…", "Turning your voice into text…").into(),
        },
        D::Take,
        recording.is_some(),
        Hit::None,
    );
    card.slider_frac = if recording.is_some() { state.rec_mic_level.clamp(0., 1.) } else { 0. };
    card.value_label = state.narration.media_status.clone();
    let y = 16. + card.rect.height;
    list.push(card);
    let half = (w - 6.) / 2.;
    let full = recording.is_none();
    list.push(control(
        "tr.take.cancel",
        rect(x, y, if full { w } else { half }, 31.),
        tr("Annuler", "Cancel"),
        D::Tool,
        false,
        Hit::Narration(Action::Cancel),
    ));
    if !full {
        list.push(control(
            "tr.take.stop",
            rect(x + half + 6., y, half, 31.),
            tr("Terminer", "Done"),
            D::Primary,
            true,
            Hit::Narration(Action::StopRecording),
        ));
    }
    y + 39.
}

pub(super) fn selection(fr: bool, bounds: RectF, left: f32, list: &mut Vec<PanelControl>) {
    let width = bounds.width.min(170.);
    let x = left.min(bounds.x + bounds.width - width).max(bounds.x);
    list.push(control(
        "tr.menu",
        rect(x, 0., width, 40.),
        "",
        D::Menu,
        false,
        Hit::None,
    ));
    tool(
        list,
        rect(x + 5., 5., width - 10., 30.),
        if fr { "Couper la vidéo" } else { "Cut video" },
        Action::Cut,
    );
}

const LINE: f32 = 27.;

/// The same prose for the advanced review, with one underline per passage.
/// Nothing can be typed, cut or restored from here.
pub(crate) fn reading(
    state: &EditorPilotState,
    x: f32,
    width: f32,
    y: f32,
    marks: &[(std::ops::Range<usize>, &'static str)],
) -> (Vec<PanelControl>, f32) {
    let projection = state
        .transcript_projection
        .get(&state.doc, state.scene_dirty);
    let mut list = Vec::new();
    let bottom = flow(state, &projection.sheet, x, width, y, &mut list);
    list.retain(|c| !matches!(c.visual, Visual::Narration(D::RestoreCut | D::Playhead)));
    let mut lines = Vec::new();
    for c in &mut list {
        c.id = c.id.replacen("tr.", "tr.adv.", 1);
        c.action = Hit::None;
        let Some(at) = offset(c) else { continue };
        if let Some((range, status)) = marks.iter().find(|m| m.0.contains(&at)) {
            // Cover the space before the next word of the same passage.
            let joined = range.end > at + c.label.chars().count() + 1;
            let r = rect(c.rect.x, c.rect.y + 21., c.rect.width + if joined { 2. } else { 0. }, 2.);
            lines.push(control(&format!("tr.adv.mark.{at}"), r, "", D::Mark(status), false, Hit::None));
        }
    }
    list.extend(lines);
    (list, bottom)
}

/// Struck words are visual only. They never have a sheet offset, selection
/// or edit action. A single restore target follows the final word.
fn cut(
    sheet: &Sheet,
    id: usize,
    fr: bool,
    (x, width): (f32, f32),
    column: &mut f32,
    y: &mut f32,
    list: &mut Vec<PanelControl>,
) {
    let span = &sheet.cuts[id];
    let mut words = sheet.cut_text(id).split_whitespace().enumerate().peekable();
    while let Some((i, word)) = words.next() {
        let reserve = if words.peek().is_none() { 22. } else { 0. };
        let w = crate::inspector_layout::estimate_prose_word_width(word, false, width - reserve)
            .min(width - reserve);
        if *column + w + reserve > x + width {
            *column = x;
            *y += LINE;
        }
        list.push(control(
            &format!("tr.cut.{id}.{i}"),
            rect(*column, *y + 1., w, LINE - 2.),
            word,
            D::CutText,
            false,
            Hit::None,
        ));
        *column += w + 2.;
    }
    if *column + 18. > x + width {
        *column = x;
        *y += LINE;
    }
    list.push(cut_marker(
        id,
        span.start,
        span.end - span.start,
        span.start,
        fr,
        rect(*column, *y + 4., 18., 18.),
    ));
    *column += 22.;
}

/// Paragraphs come from the shared writing projection. Inline insertions stay
/// within a paragraph, and the viewport alone determines soft wraps.
pub(super) fn flow(
    state: &EditorPilotState,
    sheet: &Sheet,
    x: f32,
    width: f32,
    mut y: f32,
    list: &mut Vec<PanelControl>,
) -> f32 {
    let cursor = state.narration.spot(sheet, state.timeline_sec);
    let writing: Vec<char> = sheet.writing_text().chars().collect();
    let editor = &state.narration;
    let caret = if editor.focused {
        editor.caret
    } else {
        sheet.at_time(state.timeline_sec)
    };
    let fr = state.locale.starts_with("fr");
    let mut cuts = sheet.cuts.iter().enumerate().peekable();
    let mut column = x;
    let mut row = None;
    y += 6.;
    for (index, piece) in sheet.pieces.iter().enumerate() {
        let start = piece.range.start;
        let end = piece.range.end;
        if start > 0 && writing[start - 1] == '\n' {
            column = x;
            y += LINE;
            row = None;
        }
        let text = sheet
            .slice(piece.range.clone())
            .replace(['\n', '\r', '\t'], " ");
        let w = if piece.gap() {
            // A silence is about as wide as the text that fits in it.
            ((piece.time.end - piece.time.start) as f32 * 85.).clamp(6., width.max(6.))
        } else {
            crate::inspector_layout::estimate_prose_word_width(&text, false, width)
        };
        // The line goes behind the marker of a cut that starts it.
        let mut behind = None;
        while let Some((id, _)) = cuts.next_if(|(_, c)| c.end <= piece.time.start + EPS) {
            let previous_y = y;
            let first = list.len();
            cut(sheet, id, fr, (x, width), &mut column, &mut y, list);
            if previous_y != y {
                row = None;
                behind = Some(first);
            }
        }
        if column > x && column + w > x + width {
            y += LINE;
            column = x;
            row = None;
            behind = None;
        }
        let line = *row.get_or_insert_with(|| {
            let at = behind.unwrap_or(list.len());
            list.insert(at, control(
                &format!("tr.line.{start}"),
                rect(x, y, width, LINE),
                "",
                D::Row {
                    first: start,
                    last: end,
                },
                false,
                Hit::Narration(Action::Place(start)),
            ));
            at
        });
        if let Visual::Narration(D::Row { last, .. }) = &mut list[line].visual {
            *last = end;
        }
        let area = rect(column, y + 1., w, LINE - 2.);
        let inserted = state.doc.timeline.clips[piece.clip].is_synth_speech();
        if inserted {
            // Include the space before the next word of the same clip.
            let joined = sheet.pieces.get(index + 1).is_some_and(|next| next.clip == piece.clip);
            list.push(control(
                &format!("tr.hold.{start}"),
                rect(area.x, area.y, w + if joined { 2. } else { 0. }, area.height),
                "",
                D::InsertBackground,
                false,
                Hit::None,
            ));
        }
        let hit = if editor.generating() {
            Hit::None
        } else if let Some(id) = piece.word.as_ref().filter(|_| !inserted) {
            // Existing selection helpers identify source words by id. In an
            // insertion the text caret must remain in the continuous sheet.
            Hit::SelectTranscriptWord(id.clone(), piece.time.start)
        } else {
            Hit::Narration(Action::Place(start))
        };
        let mut word = control(
            &format!("tr.word.{}.{start}", piece.clip + 1),
            area,
            text,
            D::InlineGap(start, piece.letters),
            start <= caret && caret <= end,
            hit,
        );
        word.kind = Kind::WordChip;
        if !piece.gap() {
            word.visual = Visual::ProseWord {
                offset: Some(start),
                active_playhead: false,
                trimmed: false,
                edited: piece.edited,
                editing: false,
                blanked: !piece.has_text,
                synth: false,
                pending_camera: false,
            };
        }
        list.push(word);
        if let Some((_, f)) = cursor.filter(|(i, _)| *i == index) {
            // The painter measures the real glyphs, so a word only gives its left edge.
            let x = if piece.gap() { (w - 1.) * f as f32 } else { 0. };
            let mut line = control(
                "tr.playhead",
                rect(column + x, y + 4., 1., 18.),
                "",
                D::Playhead,
                false,
                Hit::None,
            );
            line.slider_frac = f as f32;
            if !piece.gap() {
                line.value_label = sheet.slice(piece.range.clone());
            }
            list.push(line);
        }
        // One silence is one blank, however many pieces it wraps in.
        let goes_on = piece.gap() && sheet.pieces.get(index + 1).is_some_and(|next| next.gap() && next.clip == piece.clip);
        column += if goes_on { w } else { w + 2. };
    }
    for (id, _) in cuts {
        cut(sheet, id, fr, (x, width), &mut column, &mut y, list);
    }
    y + LINE
}
