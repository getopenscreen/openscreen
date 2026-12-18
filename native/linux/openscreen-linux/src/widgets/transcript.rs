//! GTK presentation of the core narration sheet. TextBuffer offsets and Sheet
//! offsets both count Unicode scalar values. Gutter labels, silence dots and
//! restore buttons are painted separately and never enter the editable text.
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gtk4::{gdk, glib, prelude::*};
use openscreen_app::narration_clips::pending_hold;
use openscreen_core::captions::{read_caption_settings, write_caption_settings};
use openscreen_core::narration::VoiceRestore;
use openscreen_core::{
    commands::CommandHistory,
    document::AxcutDocument,
    narration::{source, Action, Editor, Mode, Session, Sheet, EPS},
};

use crate::{audio::LiveAudioWorker, i18n::LocaleCatalog, secrets_linux::LinuxSecretServiceStore};

mod media;
mod recording;
pub(super) mod setup;

const GUTTER: i32 = 110;

pub struct TranscriptPaneWidget {
    pub root: gtk4::Box,
    ui: Rc<Pane>,
}

struct Pane {
    doc: Rc<RefCell<AxcutDocument>>,
    history: Rc<RefCell<CommandHistory>>,
    catalog: Rc<RefCell<LocaleCatalog>>,
    settings: PathBuf,
    vault: Rc<LinuxSecretServiceStore>,
    audio: Rc<LiveAudioWorker>,
    open_preferences: Rc<dyn Fn()>,
    seek: Rc<dyn Fn(f64)>,
    changed: Rc<dyn Fn()>,
    sheet: RefCell<Rc<Sheet>>,
    cursor: RefCell<Editor>,
    view: gtk4::TextView,
    gutter: gtk4::DrawingArea,
    markers: RefCell<Vec<Marker>>,
    title: gtk4::Label,
    preferences: gtk4::Button,
    cut: gtk4::Button,
    fill_voice: gtk4::Button,
    fill_cam: gtk4::Button,
    menu: gtk4::Box,
    insert: gtk4::ToggleButton,
    overtype: gtk4::ToggleButton,
    voice: gtk4::Button,
    camera: gtk4::Button,
    erase: gtk4::Button,
    extend: gtk4::Button,
    captions: gtk4::ToggleButton,
    status: gtk4::Label,
    spinner: gtk4::Spinner,
    generate: gtk4::Button,
    mic: gtk4::Button,
    transcribe: gtk4::Button,
    edit_controls: gtk4::Box,
    backspace_held: Cell<bool>,
    mic_held: Cell<bool>,
    programmatic: Cell<bool>,
    placement_queued: Cell<bool>,
    own_change: Cell<bool>,
    rendered: Cell<u64>,
    recording: RefCell<Option<recording::Take>>,
    cancel: RefCell<Option<std::sync::Arc<std::sync::atomic::AtomicBool>>>,
}

#[derive(Clone)]
struct Marker {
    x: f64,
    y: f64,
    action: Action,
    label: &'static str,
}

/// Keep the unchanged GtkTextBuffer paragraphs in place. Replacing the whole
/// buffer on every keystroke discards the viewport, including the active line.
fn changed_span(old: &[char], new: &[char]) -> (usize, usize, usize) {
    let prefix = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let suffix = old[prefix..]
        .iter()
        .rev()
        .zip(new[prefix..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    (prefix, old.len() - suffix, new.len() - suffix)
}

// GTK maps clicks to the right of a line's last glyph to its end. The
// painted pause extends past the one blank that separates its start from
// EOF. Only a pointer click should snap back to the pause. Ctrl+End and
// selections must still reach the end of the document.
fn clicked_trailing_pause(sheet: &Sheet, caret: usize, selected: bool) -> Option<usize> {
    if selected || caret != sheet.text.len() {
        return None;
    }
    sheet
        .pieces
        .last()
        .filter(|p| p.gap())
        .map(|p| p.range.start)
}

fn button(label: &str) -> gtk4::Button {
    let b = gtk4::Button::with_label(label);
    b.add_css_class("flat");
    b.add_css_class("compact");

    b.set_focus_on_click(false);
    b
}

fn new_toggle(label: &str) -> gtk4::ToggleButton {
    let b = gtk4::ToggleButton::with_label(label);
    b.set_focus_on_click(false);
    b.add_css_class("openscreen-seg-btn");
    b
}

impl TranscriptPaneWidget {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        doc: Rc<RefCell<AxcutDocument>>,
        history: Rc<RefCell<CommandHistory>>,
        catalog: Rc<RefCell<LocaleCatalog>>,
        config_dir: PathBuf,
        on_seek: Rc<dyn Fn(f64)>,
        on_doc_changed: Rc<dyn Fn()>,
        vault: Rc<LinuxSecretServiceStore>,
        audio: Rc<LiveAudioWorker>,
        open_preferences: Rc<dyn Fn()>,
    ) -> Self {
        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        root.set_vexpand(true);
        let header = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        let title = gtk4::Label::new(None);
        title.set_xalign(0.0);
        title.set_hexpand(true);
        title.add_css_class("heading");
        header.append(&title);
        let captions = new_toggle("");
        header.append(&captions);
        let transcribe = button("");
        header.append(&transcribe);
        let preferences = gtk4::Button::from_icon_name("emblem-system-symbolic");
        preferences.add_css_class("flat");
        let on_settings = Rc::clone(&open_preferences);
        preferences.connect_clicked(move |_| on_settings());
        header.append(&preferences);
        root.append(&header);
        let overlay = gtk4::Overlay::new();
        overlay.set_vexpand(true);
        let view = gtk4::TextView::builder()
            .wrap_mode(gtk4::WrapMode::WordChar)
            .left_margin(GUTTER)
            .top_margin(10)
            .bottom_margin(20)
            .right_margin(8)
            .pixels_above_lines(6)
            .pixels_below_lines(6)
            .pixels_inside_wrap(9)
            .editable(false)
            .cursor_visible(true)
            .accepts_tab(false)
            .build();
        let buf = view.buffer();
        buf.set_enable_undo(false);
        for (name, color) in [
            ("speech", "#c0a3ff"),
            ("edit", "#67dbbd"),
            ("camera", "#74bbff"),
        ] {
            let tag = gtk4::TextTag::builder().name(name).build();
            if name == "camera" {
                tag.set_underline(gtk4::pango::Underline::Single);
                tag.set_underline_rgba(gtk4::gdk::RGBA::parse(color).ok().as_ref());
            } else {
                tag.set_foreground(Some(color));
            }
            buf.tag_table().add(&tag);
        }
        let scroll = gtk4::ScrolledWindow::builder()
            .vexpand(true)
            .hexpand(true)
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .child(&view)
            .build();
        overlay.set_child(Some(&scroll));
        let gutter = gtk4::DrawingArea::new();
        gutter.set_can_target(false);
        overlay.add_overlay(&gutter);
        let menu = gtk4::Box::new(gtk4::Orientation::Horizontal, 1);
        menu.add_css_class("toolbar");
        menu.add_css_class("background");
        menu.set_valign(gtk4::Align::Start);
        menu.set_halign(gtk4::Align::Start);
        menu.set_visible(false);
        let insert = new_toggle("");
        let overtype = new_toggle("");
        overtype.set_group(Some(&insert));
        let voice = button("");
        let camera = button("◉");
        let erase = button("⌫");
        let cut = button("✂");
        menu.append(&insert);
        menu.append(&overtype);
        menu.append(&voice);
        menu.append(&camera);
        menu.append(&erase);
        menu.append(&cut);
        overlay.add_overlay(&menu);
        root.append(&overlay);
        let status = gtk4::Label::new(None);
        status.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        status.set_xalign(0.);
        status.add_css_class("caption");
        status.set_visible(false);
        let progress = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let spinner = gtk4::Spinner::new();
        spinner.set_visible(false);
        progress.append(&spinner);
        progress.append(&status);
        root.append(&progress);
        let footer = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        let edit_controls = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
        edit_controls.set_hexpand(true);
        let fill_voice = button("");
        let fill_cam = button("");
        let extend = button("");
        edit_controls.append(&fill_voice);
        edit_controls.append(&fill_cam);
        edit_controls.append(&extend);
        let mic = button("");
        mic.set_icon_name("audio-input-microphone-symbolic");
        let generate = button("");
        generate.remove_css_class("flat");
        generate.add_css_class("openscreen-export-btn");
        footer.append(&edit_controls);
        footer.append(&mic);
        footer.append(&generate);
        root.append(&footer);
        let pane = Rc::new(Pane {
            doc,
            history,
            catalog,
            settings: config_dir,
            vault,
            audio,
            open_preferences,
            seek: on_seek,
            changed: on_doc_changed,
            sheet: RefCell::new(Rc::new(Sheet::default())),
            cursor: RefCell::default(),
            view,
            title,
            preferences,
            fill_voice,
            fill_cam,
            cut,
            menu,
            gutter,
            markers: RefCell::default(),
            insert,
            overtype,
            voice,
            camera,
            erase,
            extend,
            captions,
            status,
            spinner,
            generate,
            mic,
            transcribe,
            edit_controls,
            backspace_held: Cell::new(false),
            mic_held: Cell::new(false),
            programmatic: Cell::new(false),
            placement_queued: Cell::new(false),
            own_change: Cell::new(false),
            rendered: Cell::new(0),
            recording: RefCell::default(),
            cancel: RefCell::default(),
        });
        for (b, action) in [
            (&pane.voice, Action::Retake),
            (&pane.camera, Action::RetakeCamera),
            (&pane.fill_voice, Action::CompleteVoice),
            (&pane.fill_cam, Action::CompleteCamera),
            (&pane.extend, Action::Extend),
            (&pane.erase, Action::Erase),
            (&pane.cut, Action::Cut),
        ] {
            let weak = Rc::downgrade(&pane);
            b.connect_clicked(move |_| {
                if let Some(p) = weak.upgrade() {
                    p.action(action.clone());
                }
            });
        }
        for (b, m) in [
            (&pane.insert, Mode::Insert),
            (&pane.overtype, Mode::Overtype),
        ] {
            let weak = Rc::downgrade(&pane);
            b.connect_clicked(move |_| {
                if let Some(p) = weak.upgrade() {
                    p.cursor.borrow_mut().switch(m);
                    p.show_menu();
                    p.view.grab_focus();
                }
            });
        }
        let weak = Rc::downgrade(&pane);
        pane.captions.connect_toggled(move |b| {
            if let Some(p) = weak.upgrade() {
                if p.programmatic.get() {
                    return;
                }
                let mut d = p.doc.borrow_mut();
                p.history.borrow_mut().push_snapshot("Captions", d.clone());
                let mut captions = read_caption_settings(&d);
                captions.enabled = b.is_active();
                write_caption_settings(&mut d, &captions);
                drop(d);
                (p.changed)();
            }
        });
        let weak = Rc::downgrade(&pane);
        pane.generate.connect_clicked(move |_| {
            if let Some(p) = weak.upgrade() {
                media::generate(&p)
            }
        });
        let weak = Rc::downgrade(&pane);
        pane.transcribe.connect_clicked(move |_| {
            if let Some(p) = weak.upgrade() {
                recording::transcribe(&p)
            }
        });
        let weak = Rc::downgrade(&pane);
        pane.mic.connect_clicked(move |_| {
            if let Some(p) = weak.upgrade() {
                recording::toggle(&p)
            }
        });
        pane.connect_input();
        let weak = Rc::downgrade(&pane);
        pane.gutter.set_draw_func(move |_, ctx, width, _| {
            if let Some(p) = weak.upgrade() {
                p.draw(ctx, width)
            }
        });
        let weak = Rc::downgrade(&pane);
        scroll.vadjustment().connect_value_changed(move |_| {
            if let Some(p) = weak.upgrade() {
                p.gutter.queue_draw();
                p.menu.set_visible(false);
            }
        });
        let weak = Rc::downgrade(&pane);
        pane.view.connect_map(move |_| {
            if let Some(p) = weak.upgrade() {
                p.refresh(false);
            }
        });
        pane.refresh(false);
        pane.schedule_holds();
        let widget = Self { root, ui: pane };
        widget.apply_locale();
        widget
    }

    pub(super) fn apply_locale(&self) {
        let p = &self.ui;
        let fr = p.fr();
        let choose =
            |french: &'static str, english: &'static str| if fr { french } else { english };
        p.title.set_text(choose("Transcription", "Transcript"));
        p.captions.set_label("CC");
        p.captions.set_tooltip_text(Some(choose(
            "Afficher les sous-titres dans la vidéo",
            "Show captions on video",
        )));
        p.transcribe.set_label(choose("Transcrire", "Transcribe"));
        p.insert.set_label(choose("Insertion", "Insert"));
        p.overtype.set_label(choose("Refrappe", "Overtype"));
        p.fill_voice.set_label(choose("+ Voix", "+ Voice"));
        p.fill_cam.set_label(choose("+ Caméra", "+ Camera"));
        p.extend.set_label(choose("Prolonger", "Extend"));
        p.generate.set_label(if p.cursor.borrow().generating() {
            choose("Annuler", "Cancel")
        } else {
            choose("Générer", "Generate")
        });
        for (button, french, english) in [
            (
                &p.transcribe,
                "Transcrire le clip au curseur",
                "Transcribe clip at caret",
            ),
            (
                &p.preferences,
                "Voix et synchronisation labiale",
                "Voice & Lip-Sync",
            ),
            (&p.voice, "Refaire la voix", "Regenerate voice"),
            (&p.camera, "Refaire la caméra", "Regenerate camera"),
            (
                &p.erase,
                "Effacer la voix · Retour arrière",
                "Erase speech · Backspace",
            ),
            (
                &p.cut,
                "Couper la vidéo · Ctrl+Retour arrière",
                "Cut video · Ctrl+Backspace",
            ),
            (
                &p.fill_voice,
                "Compléter la voix manquante",
                "Fill missing voice",
            ),
            (
                &p.fill_cam,
                "Compléter la caméra manquante",
                "Fill missing camera",
            ),
            (
                &p.extend,
                "Prolonger la vidéo sur une image fixe",
                "Extend the video with a still frame",
            ),
            (
                &p.mic,
                "Enregistrer la voix · Ctrl+M",
                "Record voice · Ctrl+M",
            ),
            (
                &p.generate,
                "Vérifier les médias à générer",
                "Review media to generate",
            ),
        ] {
            button.set_tooltip_text(Some(choose(french, english)));
        }
        p.view.set_tooltip_text(Some(choose(
            "Retour arrière efface la voix · Ctrl+Retour arrière coupe la vidéo",
            "Backspace erases speech · Ctrl+Backspace cuts video",
        )));
        p.gutter.queue_draw();
        p.show_menu();
    }
    pub(super) fn bind_captions(&self, switch: &gtk4::Switch) {
        self.ui
            .captions
            .bind_property("active", switch, "active")
            .bidirectional()
            .sync_create()
            .build();
    }

    pub(super) fn follow_playback(&self, sec: f64) {
        let p = &self.ui;
        if !p.view.is_mapped() || !p.cursor.borrow().selection().is_empty() {
            return;
        }
        let offset = p.snapshot().at_time(sec);
        let (_, y, h) = p.position(offset);
        if y < 0 || y + h > p.view.height() {
            let mut iter = p.view.buffer().iter_at_offset(offset as i32);
            p.view.scroll_to_iter(&mut iter, 0.1, true, 0., 0.4);
        }
    }

    pub fn refresh(&self) {
        if !self.ui.own_change.get() {
            self.ui.refresh(false);
            self.ui.schedule_holds();
        }
    }
}

impl Pane {
    fn fr(&self) -> bool {
        self.catalog.borrow().locale.starts_with("fr")
    }
    fn message(&self, text: &str) {
        self.status.set_text(text);
        self.status.set_tooltip_text(Some(text));
        self.status.set_visible(!text.is_empty());
    }
    fn snapshot(&self) -> Rc<Sheet> {
        self.sheet.borrow().clone()
    }
    fn refresh(self: &Rc<Self>, local: bool) {
        self.programmatic.set(true);
        let d = self.doc.borrow();
        self.captions.set_active(read_caption_settings(&d).enabled);
        let s = Rc::new(Sheet::new(&d));
        drop(d);
        let b = self.view.buffer();
        let mut n = self.cursor.borrow_mut();
        if !local {
            n.after_history();
        }
        n.caret = n.caret.min(s.text.len());
        n.anchor = n.anchor.min(s.text.len());
        let to_iter = |i| b.iter_at_offset(i as i32);
        let (start, old_end, new_end) = changed_span(&self.snapshot().text, &s.text);
        if start < old_end {
            b.delete(&mut to_iter(start), &mut to_iter(old_end));
        }
        if start < new_end {
            b.insert(
                &mut to_iter(start),
                &s.text[start..new_end].iter().collect::<String>(),
            );
        }
        // Voice and camera flags can change without altering a single character.
        b.remove_all_tags(&b.start_iter(), &b.end_iter());
        for p in &s.pieces {
            let tag = if p.generated || p.synth {
                Some("speech")
            } else if p.edited {
                Some("edit")
            } else {
                None
            };
            if let Some(t) = tag {
                b.apply_tag_by_name(t, &to_iter(p.range.start), &to_iter(p.range.end));
            }
            if p.camera {
                b.apply_tag_by_name("camera", &to_iter(p.range.start), &to_iter(p.range.end));
            }
        }
        b.select_range(&to_iter(n.caret), &to_iter(n.anchor));
        self.extend
            .set_visible(openscreen_core::narration::shortage(&self.doc.borrow(), &n) > EPS);
        drop(n);
        self.sheet.replace(s);
        self.gutter.queue_draw();
        self.menu.set_visible(false);
        self.programmatic.set(false);
        if local {
            self.view.scroll_mark_onscreen(&b.get_insert());
        }
    }
    fn position(&self, offset: usize) -> (i32, i32, i32) {
        let rect = self
            .view
            .iter_location(&self.view.buffer().iter_at_offset(offset as i32));
        let (x, y) =
            self.view
                .buffer_to_window_coords(gtk4::TextWindowType::Widget, rect.x(), rect.y());
        (x, y, rect.height())
    }
    fn draw(&self, cr: &gtk4::cairo::Context, width: i32) {
        let s = self.snapshot();
        let doc = self.doc.borrow();
        let mut markers = self.markers.borrow_mut();
        markers.clear();
        cr.set_font_size(10.);
        let mut last_y = i32::MIN;
        let mut clip = None;
        let mut add_marker =
            |i: usize, x: f64, action: Action, label: &'static str, colour: (f64, f64, f64)| {
                let (_, y, h) = self.position(i);
                let cy = (y + h / 2) as f64;
                if markers.iter().any(|m| m.y == cy && m.x == x) {
                    return;
                }
                cr.set_source_rgb(colour.0, colour.1, colour.2);
                cr.arc(x, cy, 6., 0., std::f64::consts::TAU);
                let _ = cr.fill();
                cr.set_source_rgb(0.08, 0.09, 0.12);
                cr.move_to(x - 4., cy + 3.);
                let _ = cr.show_text("↶");
                markers.push(Marker {
                    x,
                    y: cy,
                    action,
                    label,
                });
            };
        let speeds = openscreen_core::audio_live::doc_speed_spans(&doc);
        for (idx, p) in s.pieces.iter().enumerate() {
            let (_, y, h) = self.position(p.range.start);
            if y != last_y {
                last_y = y;
                cr.set_source_rgb(0.59, 0.63, 0.70);
                cr.move_to(52., (y + h - 2) as f64);
                if clip != Some(p.clip) {
                    let _ = cr.show_text(&(p.clip + 1).to_string());
                    clip = Some(p.clip);
                }
                cr.move_to(69., (y + h - 2) as f64);
                let elapsed = openscreen_core::timeline::project_raw_timeline_sec_to_playback(
                    &doc.timeline.clips,
                    &doc.timeline.trim_ranges,
                    p.time.start,
                    &speeds,
                );
                let _ = cr.show_text(&format!("{elapsed:.1}s"));
                let row = || {
                    s.pieces[idx..]
                        .iter()
                        .take_while(|q| q.clip == p.clip && self.position(q.range.start).1 == y)
                };
                if let Some(restore) = VoiceRestore::for_words(row()) {
                    let c = &doc.timeline.clips[p.clip];
                    let end = row().last().unwrap_or(p);
                    add_marker(
                        p.range.start,
                        10.,
                        Action::RestoreRow {
                            clip_id: c.id.clone(),
                            span: source(c, p.time.start)..source(c, end.time.end),
                        },
                        match (restore, self.fr()) {
                            (VoiceRestore::Original, true) => {
                                "Rétablir le texte et la voix d’origine"
                            }
                            (VoiceRestore::Original, false) => "Restore original text and voice",
                            (VoiceRestore::RemoveGenerated, true) => "Retirer la voix générée",
                            (VoiceRestore::RemoveGenerated, false) => "Remove generated voice",
                        },
                        (0.78, 0.62, 1.),
                    );
                }
            }
            if p.gap() {
                cr.set_source_rgb(0.40, 0.45, 0.52);
                for x in (GUTTER + 4..width - 10).step_by(10) {
                    cr.arc(x as f64, (y + h / 2) as f64, 0.8, 0., std::f64::consts::TAU);
                    let _ = cr.fill();
                }
            }
        }
        for c in &doc.timeline.clips {
            for span in openscreen_core::narration_dsl::camera_spans(&doc, c) {
                let t = openscreen_core::narration::raw(c, span.start);
                add_marker(
                    s.at_time(t),
                    26.,
                    Action::RestoreCamera {
                        clip_id: c.id.clone(),
                        span,
                    },
                    if self.fr() {
                        "Rétablir la caméra"
                    } else {
                        "Restore camera"
                    },
                    (0.3, 0.76, 1.),
                );
            }
        }
        for cut in &s.cuts {
            add_marker(
                s.at_time(cut.end),
                41.,
                Action::RestoreCut { start: cut.start },
                if self.fr() {
                    "Rétablir la coupure"
                } else {
                    "Restore cut"
                },
                (1., 0.42, 0.42),
            );
        }
    }

    fn locked(&self) -> bool {
        let n = self.cursor.borrow();
        n.recording || n.transcribing || n.generating()
    }
    fn update_controls(&self) {
        let n = self.cursor.borrow();
        self.edit_controls.set_sensitive(!self.locked());
        self.spinner.set_visible(n.generating() || n.transcribing);
        self.spinner.set_spinning(n.generating() || n.transcribing);
        self.transcribe.set_sensitive(!self.locked());
        self.captions.set_sensitive(!n.generating());
        self.mic.set_sensitive(!n.generating() && !n.transcribing);
        self.generate.set_sensitive(!n.recording && !n.transcribing);
        self.view.set_sensitive(!n.generating());
        self.menu.set_visible(false);
    }
    fn show_menu(&self) {
        let n = self.cursor.borrow();
        if self.locked() || n.menu_dismissed || !n.focused || !self.view.is_mapped() {
            self.menu.set_visible(false);
            return;
        }
        let s = self.snapshot();
        if s.pieces.is_empty() {
            return;
        }
        let range = n.selection();
        let speech = s.selected_words(range.clone()).next().is_some();
        let redo = s.voice_choice(range.clone()).unwrap_or_default();
        self.voice.set_label(match (redo, self.fr()) {
            (true, true) => "✓ Voix",
            (false, true) => "Voix",
            (true, false) => "✓ Voice",
            (false, false) => "Voice",
        });
        self.voice.set_visible(speech);
        self.camera.set_visible(speech);
        self.camera.set_label(
            if s.selected_words(s.camera_target(range)).all(|p| p.camera) {
                "✓ ◉"
            } else {
                "◉"
            },
        );
        self.erase.set_visible(speech);
        self.insert.set_active(n.mode == Mode::Insert);
        self.overtype.set_active(n.mode == Mode::Overtype);
        let (_, y, h) = self.position(n.caret);
        self.menu.set_margin_start(3);
        self.menu
            .set_margin_top(if y + h + 52 < self.view.height() {
                (y + h + 5).max(0)
            } else {
                (y - 49).max(0)
            });
        self.menu.set_visible(y + h >= 0 && y < self.view.height());
    }
    fn place_from_buffer(&self) {
        if self.locked() || self.programmatic.get() {
            return;
        }
        let b = self.view.buffer();
        let caret = b.iter_at_mark(&b.get_insert()).offset() as usize;
        let anchor = b.iter_at_mark(&b.selection_bound()).offset() as usize;
        let s = self.snapshot();
        let mut n = self.cursor.borrow_mut();
        n.anchor = anchor;
        let at = n.place(&s, caret, true);
        drop(n);
        self.audio.set_playing(false, at);
        (self.seek)(at);
        self.show_menu();
    }
    fn queue_place(self: &Rc<Self>) {
        if self.programmatic.get() || self.placement_queued.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            if let Some(p) = weak.upgrade() {
                if p.placement_queued.replace(false) {
                    p.place_from_buffer();
                }
            }
        });
    }
    fn commit(self: &Rc<Self>) {
        self.own_change.set(true);
        self.refresh(true);
        (self.changed)();
        self.own_change.set(false);
        self.schedule_holds();
    }
    fn schedule_holds(self: &Rc<Self>) {
        let rev = self.rendered.get().wrapping_add(1);
        self.rendered.set(rev);
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(Duration::from_millis(350), move || {
            let Some(p) = weak.upgrade().filter(|p| p.rendered.get() == rev) else {
                return;
            };
            let jobs: Vec<_> = {
                let d = p.doc.borrow();
                // Splitting or duplicating a hold can leave multiple clips
                // sharing one still file. Rebuild that file once after import.
                let mut seen = std::collections::HashSet::new();
                d.timeline
                    .clips
                    .iter()
                    .filter(|c| c.inserted_speech.is_some() && seen.insert(&c.asset_id))
                    .filter_map(|c| pending_hold(&d, &c.id))
                    .collect()
            };
            if jobs.is_empty() {
                return;
            }
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let _ = tx.send(jobs.into_iter().try_for_each(|j| j.render()));
            });
            glib::timeout_add_local(Duration::from_millis(80), move || {
                if let Some(p) = weak.upgrade().filter(|p| p.rendered.get() == rev) {
                    match rx.try_recv() {
                        Ok(Ok(())) => {
                            p.own_change.set(true);
                            (p.changed)();
                            p.own_change.set(false);
                        }
                        Ok(Err(err)) => p.message(&err.to_string()),
                        Err(std::sync::mpsc::TryRecvError::Empty) => {
                            return glib::ControlFlow::Continue
                        }
                        Err(_) => p.message("Still frame rendering interrupted"),
                    }
                }
                glib::ControlFlow::Break
            });
        });
    }
    fn edit(self: &Rc<Self>, run: impl FnOnce(&mut Session, &Sheet) -> anyhow::Result<()>) {
        if self.locked() {
            return;
        }
        if self.placement_queued.replace(false) {
            self.place_from_buffer();
        }
        let sheet = self.snapshot();
        let (res, changed, at, status) = {
            let mut d = self.doc.borrow_mut();
            let mut n = self.cursor.borrow_mut();
            let mut h = self.history.borrow_mut();
            let locale = self.catalog.borrow();
            let mut tx = Session::new(&mut d, &mut n, &locale.locale);
            tx.timeline_sec = sheet.at(tx.narration.caret);
            tx.history = Some(&mut h);
            let result = run(&mut tx, &sheet);
            (
                result,
                tx.changed,
                tx.timeline_sec,
                tx.narration.media_status.clone(),
            )
        };
        match res {
            Err(e) => self.message(&e.to_string()),
            Ok(()) => {
                if changed {
                    self.commit();
                    (self.seek)(at);
                }
                self.message(&status);
            }
        }
    }
    fn action(self: &Rc<Self>, a: Action) {
        self.edit(|tx, s| {
            if matches!(a, Action::Erase | Action::Cut) {
                if tx.narration.selection().is_empty() {
                    let Some(word) = s.piece(tx.narration.caret) else {
                        return Ok(());
                    };
                    tx.narration.anchor = word.range.start;
                    tx.narration.caret = word.range.end;
                }
                tx.narration_erase(true, a == Action::Cut)
            } else {
                tx.apply(s, a)
            }
        });
        self.view.grab_focus();
    }
    fn type_text(self: &Rc<Self>, text: &str) {
        self.edit(|tx, _| tx.narration_type(text));
    }
    fn marker(&self, x: f64, y: f64) -> Option<Marker> {
        self.markers
            .borrow()
            .iter()
            .find(|m| (x - m.x).abs() <= 7. && (y - m.y).abs() <= 8.)
            .cloned()
    }
    fn connect_input(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.view.buffer().connect_mark_set(move |b, _, mark| {
            if mark == &b.get_insert() || mark == &b.selection_bound() {
                if let Some(p) = weak.upgrade() {
                    p.queue_place();
                }
            }
        });
        let weak = Rc::downgrade(self);
        self.view.connect_query_tooltip(move |_, x, y, _, tip| {
            if let Some(m) = weak.upgrade().and_then(|p| p.marker(x as f64, y as f64)) {
                tip.set_text(Some(m.label));
                true
            } else {
                false
            }
        });
        let gesture = gtk4::GestureClick::new();
        gesture.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        gesture.connect_pressed(move |g, _, x, y| {
            if let Some(p) = weak.upgrade() {
                if let Some(m) = p.marker(x, y) {
                    g.set_state(gtk4::EventSequenceState::Claimed);
                    p.action(m.action);
                } else {
                    p.menu.set_visible(false);
                }
            }
        });
        let weak = Rc::downgrade(self);
        gesture.connect_released(move |g, _, x, y| {
            if let Some(p) = weak.upgrade() {
                if p.marker(x, y).is_none() && g.current_button() == 1 {
                    let b = p.view.buffer();
                    let caret = b.iter_at_mark(&b.get_insert()).offset() as usize;
                    if let Some(at) =
                        clicked_trailing_pause(&p.snapshot(), caret, b.selection_bounds().is_some())
                    {
                        b.place_cursor(&b.iter_at_offset(at as i32));
                    }
                    p.queue_place();
                }
            }
        });
        self.view.add_controller(gesture);

        // IM commits cover composed accents and multi-codepoint input. GTK
        // still owns native movement, drag selection, clipboard copy and IME.
        let key = gtk4::EventControllerKey::new();
        let im = gtk4::IMMulticontext::new();
        im.set_client_widget(Some(&self.view));
        let weak = Rc::downgrade(self);
        im.connect_commit(move |_, value| {
            if let Some(p) = weak.upgrade() {
                p.type_text(value)
            }
        });
        key.set_propagation_phase(gtk4::PropagationPhase::Capture);
        key.set_im_context(Some(&im));
        let weak = Rc::downgrade(self);
        key.connect_key_released(move |_, k, _, _| {
            if let Some(p) = weak.upgrade() {
                match k {
                    gdk::Key::BackSpace => p.backspace_held.set(false),
                    gdk::Key::m | gdk::Key::M => p.mic_held.set(false),
                    _ => {}
                }
            }
        });
        let weak = Rc::downgrade(self);
        key.connect_key_pressed(move |_, k, _, mods| {
            use gdk::Key;
            use glib::Propagation::{Proceed, Stop};
            let Some(p) = weak.upgrade() else {
                return Proceed;
            };
            let ctrl = mods.contains(gdk::ModifierType::CONTROL_MASK);
            match k {
                Key::BackSpace | Key::Delete | Key::KP_Delete => p.edit(|tx, s| {
                    let repeated = k == Key::BackSpace && p.backspace_held.replace(true);
                    let silence =
                        k == Key::BackSpace && s.backspace_on_silence(tx.narration.selection());
                    if repeated && !ctrl && silence {
                        return Ok(());
                    }
                    let cut = ctrl || silence;
                    tx.narration_erase(k == Key::BackSpace, cut)
                }),
                Key::Insert if !ctrl => {
                    let mode = p.cursor.borrow().mode;
                    p.cursor.borrow_mut().switch(if mode == Mode::Insert {
                        Mode::Overtype
                    } else {
                        Mode::Insert
                    });
                    p.show_menu();
                }
                Key::v | Key::V if ctrl => {
                    let weak = Rc::downgrade(&p);
                    p.view
                        .clipboard()
                        .read_text_async(gtk4::gio::Cancellable::NONE, move |res| {
                            if let (Ok(Some(t)), Some(p)) = (res, weak.upgrade()) {
                                p.type_text(&t);
                            }
                        });
                }
                Key::x | Key::X if ctrl => {
                    let r = p.cursor.borrow().selection();
                    if !r.is_empty() {
                        p.view.clipboard().set_text(&p.snapshot().slice(r));
                        p.edit(|tx, _| tx.narration_erase(true, false));
                    }
                }
                Key::m | Key::M if ctrl => {
                    if !p.mic_held.replace(true) {
                        recording::toggle(&p);
                    }
                }
                Key::space if ctrl && !p.locked() => {
                    let (at, playing) = p.audio.read_heard_state();
                    p.audio.set_playing(!playing, at);
                }
                Key::Escape if p.locked() => recording::cancel(&p),
                Key::Escape => p.menu.set_visible(false),
                _ => return Proceed,
            }
            Stop
        });
        self.view.add_controller(key);
    }
}

#[cfg(test)]
mod tests {
    use super::{changed_span, clicked_trailing_pause, Editor, Mode, Sheet};
    use openscreen_core::document::{create_empty_document, AxcutClip, RegionOrigin};

    #[test]
    fn click_on_last_dotted_line_enters_overtype_but_end_keeps_insert() {
        let mut doc = create_empty_document("p", "Silent", "");
        doc.timeline.clips.push(AxcutClip {
            id: "c".into(),
            asset_id: "a".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(4.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 4.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::System,
            reason: "Main".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
        });
        let mut sheet = Sheet::new(&doc);
        let end = sheet.text.len();
        let start = clicked_trailing_pause(&sheet, end, false).unwrap();
        let mut editor: Editor = Editor::default();
        assert_eq!(editor.place(&sheet, start, false), 3.0);
        assert_eq!(editor.mode, Mode::Overtype);
        assert_eq!(editor.place(&sheet, end, false), 4.0);
        assert_eq!(editor.mode, Mode::Insert);
        assert_eq!(clicked_trailing_pause(&sheet, end, true), None);
        assert_eq!(clicked_trailing_pause(&sheet, start, false), None);
        sheet.pieces.last_mut().unwrap().word = Some("end".into());
        assert_eq!(clicked_trailing_pause(&sheet, end, false), None);
    }

    #[test]
    fn edits_preserve_surrounding_timed_paragraphs_and_unicode_offsets() {
        let span = |a: &str, b: &str| {
            changed_span(
                &a.chars().collect::<Vec<_>>(),
                &b.chars().collect::<Vec<_>>(),
            )
        };
        assert_eq!(span("é\n📹 bon\nfin", "é\n📹 café\nfin"), (4, 7, 8));
        assert_eq!(span("mot\n\nfin", "mot\nvoix\nfin"), (4, 4, 8));
        assert_eq!(span("phrase", "phrase"), (6, 6, 6));
        assert_eq!(span("a\n\n\nb", "a\nb"), (2, 4, 2));
        assert_eq!(span("", "é"), (0, 0, 1));
        assert_eq!(span("é", ""), (0, 1, 0));
    }
}
