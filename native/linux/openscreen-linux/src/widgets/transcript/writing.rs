//! Plain writing surface. The shared editor owns insertion, timing and selection.
//! One painted line is both the caret and the playhead. GTK's own caret is transparent.
use super::*;

pub(super) fn install(p: &Rc<Pane>) {
    let weak = Rc::downgrade(p);
    p.insert.connect_clicked(move |_| {
        if let Some(p) = weak.upgrade() {
            insert_clip(&p);
        }
    });
    let weak = Rc::downgrade(p);
    p.remove.connect_clicked(move |_| {
        if let Some(p) = weak.upgrade() {
            remove_clip(&p);
        }
    });
    let click = gtk4::GestureClick::new();
    click.set_button(3);
    click.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let weak = Rc::downgrade(p);
    click.connect_pressed(move |gesture, _, x, y| {
        let Some(p) = weak.upgrade() else { return };
        if p.locked() || x < f64::from(p.view.left_margin()) || p.snapshot().pieces.is_empty() {
            return;
        }
        let (x, y) =
            p.view
                .window_to_buffer_coords(gtk4::TextWindowType::Widget, x as i32, y as i32);
        let iter = p.iter_at(x, y);
        gesture.set_state(gtk4::EventSequenceState::Claimed);
        let offset = iter.offset() as usize;
        if p.displayed.borrow().inside(offset).is_some() {
            return;
        }
        p.view.grab_focus();
        p.view.buffer().place_cursor(&iter);
        p.placement_queued.set(false);
        p.place_from_buffer();
        p.insert.set_visible(true);
        p.remove.set_visible(inserted_clip(&p).is_some());
        p.cut.set_visible(false);
        p.position_menu(p.displayed.borrow().logical(offset));
    });
    p.view.add_controller(click);
}

pub(super) fn insert_clip(p: &Pane) {
    if p.locked() {
        return;
    }
    p.cursor.borrow_mut().switch(Mode::Insert);
    p.menu.set_visible(false);
    p.view.grab_focus();
    p.message(if p.fr() {
        "Tapez ou enregistrez le nouveau clip."
    } else {
        "Type or record the new clip."
    });
}

fn inserted_clip(p: &Pane) -> Option<String> {
    let doc = p.doc.borrow();
    let clip = p.snapshot().piece(p.cursor.borrow().caret)?.clip;
    doc.timeline
        .clips
        .get(clip)
        .filter(|c| c.is_synth_speech())
        .map(|c| c.id.clone())
}

fn remove_clip(p: &Rc<Pane>) {
    let Some(clip_id) = inserted_clip(p).filter(|_| !p.locked()) else {
        return;
    };
    let removed = p.history.borrow_mut().apply(
        &mut p.doc.borrow_mut(),
        DocumentCommand::DeleteClip { clip_id },
    );
    p.menu.set_visible(false);
    match removed {
        Ok(_) => {
            p.cursor.borrow_mut().after_history();
            p.commit();
        }
        Err(e) => p.message(&e.to_string()),
    }
}

pub(super) fn surface() -> gtk4::TextView {
    let view = gtk4::TextView::builder()
        .wrap_mode(gtk4::WrapMode::WordChar)
        .left_margin(12)
        .right_margin(12)
        .top_margin(12)
        .bottom_margin(14)
        .pixels_above_lines(8)
        .pixels_below_lines(6)
        .pixels_inside_wrap(14)
        .editable(false)
        .cursor_visible(true)
        .accepts_tab(false)
        .build();
    view.set_widget_name("transcript-writing");
    let tags = view.buffer().tag_table();
    let inserted = gtk4::TextTag::builder().name("inserted").build();
    inserted.set_background_rgba(Some(&gdk::RGBA::new(0.52, 0.63, 0.95, 0.17)));
    tags.add(&inserted);
    tags.add(&gtk4::TextTag::builder().name("pause").build());
    let cut = gtk4::TextTag::builder()
        .name("cut")
        .strikethrough(true)
        .build();
    cut.set_foreground_rgba(Some(&gdk::RGBA::new(0.6, 0.64, 0.7, 1.)));
    tags.add(&cut);
    // Room for the trash that ends the struck text.
    let undo = gtk4::TextTag::builder().name("undo-cut").build();
    undo.set_letter_spacing((2. * CUT_RADIUS + 6.) as i32 * gtk4::pango::SCALE);
    tags.add(&undo);
    view
}

/// Only live characters have editor offsets. All positions inside a struck label
/// resolve to the same seam, including a cut covering the entire project.
#[derive(Default)]
pub(super) struct Projection {
    text: Vec<char>,
    cuts: Vec<CutLabel>,
}

pub(super) struct CutLabel {
    at: usize,
    pub shown: std::ops::Range<usize>,
}

impl Projection {
    fn new<'a>(live: &str, labels: impl Iterator<Item = (usize, &'a str)>) -> Self {
        let mut projection = Self::default();
        let mut chars = live.chars().peekable();
        let mut offset = 0;
        for (at, label) in labels {
            projection.text.extend(chars.by_ref().take(at - offset));
            offset = at;
            let start = projection.text.len();
            if projection.text.last().is_some_and(|c| !c.is_whitespace()) {
                projection.text.push(' ');
            }
            projection.text.extend(
                if label.trim().is_empty() {
                    "…"
                } else {
                    label.trim()
                }
                .chars(),
            );
            if chars.peek().is_some_and(|c| !c.is_whitespace()) {
                projection.text.push(' ');
            }
            projection.cuts.push(CutLabel {
                at,
                shown: start..projection.text.len(),
            });
        }
        projection.text.extend(chars);
        projection
    }
    fn shift(&self, n: usize) -> usize {
        self.cuts[..n].last().map_or(0, |c| c.shown.end - c.at)
    }
    pub fn visual(&self, offset: usize) -> usize {
        offset + self.shift(self.cuts.partition_point(|c| c.at <= offset))
    }
    pub fn before(&self, offset: usize) -> usize {
        offset + self.shift(self.cuts.partition_point(|c| c.at < offset))
    }
    pub fn inside(&self, offset: usize) -> Option<&CutLabel> {
        self.cuts
            .get(self.cuts.partition_point(|c| c.shown.end <= offset))
            .filter(|c| c.shown.start < offset)
    }
    pub fn logical(&self, offset: usize) -> usize {
        let n = self.cuts.partition_point(|c| c.shown.end <= offset);
        if let Some(c) = self.cuts.get(n).filter(|c| c.shown.start <= offset) {
            c.at
        } else {
            offset - self.shift(n)
        }
    }
}

pub(super) fn render(
    view: &gtk4::TextView,
    displayed: &RefCell<Projection>,
    sheet: &Sheet,
    doc: &AxcutDocument,
) {
    let buffer = view.buffer();
    let iter = |index: usize| buffer.iter_at_offset(index as i32);
    let projection = Projection::new(
        &sheet.writing_text(),
        sheet
            .cuts
            .iter()
            .enumerate()
            .map(|(i, cut)| (sheet.at_time(cut.end), sheet.cut_text(i))),
    );
    let text = &projection.text;
    let mut previous = displayed.borrow_mut();
    let (start, old_end, new_end) = changed_span(&previous.text, text);
    if start < old_end {
        buffer.delete(&mut iter(start), &mut iter(old_end));
    }
    if start < new_end {
        buffer.insert(
            &mut iter(start),
            &text[start..new_end].iter().collect::<String>(),
        );
    }
    *previous = projection;
    // A silence is about as wide as the text that fits in it: 85 px per second.
    if let Some(pause) = buffer.tag_table().lookup("pause") {
        let blank = view.create_pango_layout(Some("\u{a0}")).size().0;
        pause.set_letter_spacing((6.8 * f64::from(gtk4::pango::SCALE)) as i32 - blank);
    }
    buffer.remove_all_tags(&buffer.start_iter(), &buffer.end_iter());
    for cut in &previous.cuts {
        buffer.apply_tag_by_name("cut", &iter(cut.shown.start), &iter(cut.shown.end));
        buffer.apply_tag_by_name("undo-cut", &iter(cut.shown.end - 1), &iter(cut.shown.end));
    }
    for (index, piece) in sheet.pieces.iter().enumerate() {
        let start = piece.range.start;
        // The separator after a silence is its last position.
        let end = start + piece.letters;
        let end = if piece.gap() && previous.text.get(previous.before(end - 1)) != Some(&'\n') { end } else { piece.range.end };
        if end <= start {
            continue;
        }
        let apply = |name| {
            buffer.apply_tag_by_name(
                name,
                &iter(previous.visual(start)),
                &iter(previous.before(end)),
            )
        };
        if piece.gap() {
            apply("pause");
        }
        if doc.timeline.clips[piece.clip].is_synth_speech() {
            // Include the separator between words of one inserted clip.
            let insertion_end = sheet
                .pieces
                .get(index + 1)
                .filter(|next| next.clip == piece.clip)
                .map_or(end, |next| next.range.start);
            buffer.apply_tag_by_name(
                "inserted",
                &iter(previous.visual(start)),
                &iter(previous.before(insertion_end)),
            );
        }
    }
}

pub(super) fn paint(p: &Pane, cr: &gtk4::cairo::Context, width: i32) {
    let sheet = p.snapshot();
    let mut markers = p.markers.borrow_mut();
    markers.clear();
    for (cut, label) in sheet.cuts.iter().zip(&p.displayed.borrow().cuts) {
        let last = p.view.iter_location(&p.view.buffer().iter_at_offset(label.shown.end as i32 - 1));
        let (x, y, h) = p.buffer_position(label.shown.end - 1);
        let x = f64::from((x + last.width()).min(width)) - CUT_RADIUS - 3.;
        let y = f64::from(y) + f64::from(h) / 2.;
        markers.push(Marker {
            x,
            y,
            action: Action::RestoreCut { start: cut.start },
            label: if p.fr() {
                "Annuler la coupe"
            } else {
                "Undo cut"
            },
        });
        cr.set_source_rgb(0.81, 0.22, 0.29);
        cr.arc(x, y, CUT_RADIUS, 0., std::f64::consts::TAU);
        let _ = cr.fill();
        cr.set_source_rgb(1., 1., 1.);
        cr.set_line_width(1.25);
        cr.move_to(x - 3., y - 2.);
        cr.line_to(x + 3., y - 2.);
        cr.move_to(x - 1., y - 3.5);
        cr.line_to(x + 1., y - 3.5);
        cr.rectangle(x - 2., y, 4., 3.);
        let _ = cr.stroke();
    }
    let Some((index, fraction)) = p
        .playhead
        .get()
        .and_then(|t| p.cursor.borrow().spot(&sheet, t)) else {
        return;
    };
    let piece = &sheet.pieces[index];
    let span = piece.letters.max(1);
    let position = fraction * span as f64;
    let offset = (piece.range.start + position.floor() as usize).min(sheet.text.len());
    let (x, y, h) = p.position(offset);
    let (next_x, next_y, _) = p.position((offset + 1).min(sheet.text.len()));
    let subpixel = if y == next_y {
        f64::from(next_x - x) * position.fract()
    } else {
        0.
    };
    let writing = {
        let n = p.cursor.borrow();
        (n.focused && n.selection().is_empty() && !p.audio.read_heard_state().1).then_some(n.mode)
    };
    match writing {
        Some(Mode::Insert) => cr.set_source_rgb(0.96, 0.62, 0.04),
        Some(Mode::Overtype) => crate::theme::set_brand_source(cr, 1.0),
        None => cr.set_source_rgb(0.58, 0.51, 1.),
    }
    cr.rectangle(
        (f64::from(x) + subpixel).floor(),
        (y + 1) as f64,
        1.5,
        (h - 2).max(1) as f64,
    );
    let _ = cr.fill();
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn archived_words_never_take_editable_offsets() {
        let p = Projection::new("a b", [(0, "x"), (2, "é"), (3, "z")].into_iter());
        assert_eq!(p.text.iter().collect::<String>(), "x a é b z");
        for i in 0..=3 {
            assert_eq!(p.logical(p.visual(i)), i);
            assert_eq!(p.logical(p.before(i)), i);
        }
        for c in &p.cuts {
            for j in c.shown.clone() {
                assert_eq!(p.logical(j), c.at);
            }
        }
        let p = Projection::new("", [(0, "one two three")].into_iter());
        assert_eq!(p.cuts.len(), 1);
        assert!((0..=p.text.len()).all(|i| p.logical(i) == 0));
    }
}
