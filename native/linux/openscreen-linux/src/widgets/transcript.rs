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

use crate::theme::{
    apply_interactive_cursors, build_help_popover_button, mark_custom_cursor, set_default_cursor,
    set_interactive_cursor, HelpPopoverButton,
};
use crate::{audio::LiveAudioWorker, i18n::LocaleCatalog, secrets_linux::LinuxSecretServiceStore};

mod media;
mod recording;
pub(super) mod setup;

pub const GUTTER: i32 = 124;
pub const GUTTER_SLOT_RADIUS: f64 = 7.0;
pub const GUTTER_VOICE_X: f64 = 16.0;
pub const GUTTER_CAMERA_X: f64 = 33.0;
pub const GUTTER_CUT_X: f64 = 50.0;
pub const GUTTER_CLIP_X: f64 = 64.0;
pub const GUTTER_TIME_RIGHT_X: f64 = 114.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum MarkerKind {
    Voice,
    Camera,
    Cut,
}

/// Decide whether a click at window coordinates should dismiss the Transcript floating menu.
pub fn should_dismiss_menu_on_click(inside_view: bool, inside_menu: bool) -> bool {
    !inside_view && !inside_menu
}

/// Resolve the cursor name over the Transcript `TextView` (gutter markers -> `"pointer"`,
/// left gutter background or locked state -> `"default"`, editable text prose -> `"text"`).
pub fn transcript_hover_cursor_name(locked: bool, over_marker: bool, x: f64) -> &'static str {
    if locked {
        "default"
    } else if over_marker {
        "pointer"
    } else if x < f64::from(GUTTER) {
        "default"
    } else {
        "text"
    }
}

/// Localized floating-popup label for the Voice regeneration toggle pill.
pub fn transcript_popup_voice_label(active: bool, fr: bool) -> &'static str {
    match (active, fr) {
        (true, true) => "✓ Voix",
        (false, true) => "Voix",
        (true, false) => "✓ Voice",
        (false, false) => "Voice",
    }
}

/// Localized floating-popup label for the Camera regeneration toggle pill.
pub fn transcript_popup_camera_label(active: bool, fr: bool) -> &'static str {
    match (active, fr) {
        (true, true) => "✓ Caméra",
        (false, true) => "Caméra",
        (true, false) => "✓ Camera",
        (false, false) => "Camera",
    }
}

#[derive(Default, Clone, Copy)]
struct FillState {
    voice_complete: bool,
    camera_complete: bool,
    queued: usize,
}

impl FillState {
    fn for_requests(requests: &[openscreen_core::narration::Request]) -> Self {
        Self {
            voice_complete: !requests.is_empty() && !requests.iter().any(|r| r.missing_voice),
            camera_complete: !requests.is_empty() && !requests.iter().any(|r| r.missing_camera),
            queued: requests
                .iter()
                .map(|r| usize::from(r.voice) + usize::from(r.camera))
                .sum(),
        }
    }
}

fn set_widget_css_class(widget: &impl IsA<gtk4::Widget>, class: &str, active: bool) {
    if active {
        widget.add_css_class(class);
    } else {
        widget.remove_css_class(class);
    }
}

fn transcript_help_strings(fr: bool) -> (&'static str, &'static str, &'static str) {
    if fr {
        (
            "Aide sur l’édition de la transcription",
            "Éditer via la transcription",
            "Cliquez dans le texte pour placer le curseur et la tête de lecture. Saisissez pour éditer ou insérer, Retour arrière efface la voix, Ctrl+Retour arrière coupe la vidéo. Utilisez la barre contextuelle pour basculer Insertion/Refrappe, Voix et Caméra, ou cliquez les pastilles de gauche pour rétablir.",
        )
    } else {
        (
            "Transcript editing help",
            "Editing with Transcript",
            "Click anywhere in the transcript to place the caret and seek. Type to edit or insert words, Backspace erases speech, Ctrl+Backspace cuts video. Use the floating bar to toggle Insert/Overtype, Voice, and Camera, or click left-gutter badges to restore.",
        )
    }
}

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
    fill_state: Cell<FillState>,
    cursor: RefCell<Editor>,
    view: gtk4::TextView,
    gutter: gtk4::DrawingArea,
    markers: RefCell<Vec<Marker>>,
    title: gtk4::Label,
    help: HelpPopoverButton,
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
    status_box: gtk4::Box,
    progress_box: gtk4::Box,
    progress_bar: gtk4::ProgressBar,
    empty_lbl: gtk4::Label,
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
    outside_click_bound: Cell<bool>,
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
    set_interactive_cursor(&b);
    b
}

fn new_toggle(label: &str) -> gtk4::ToggleButton {
    let b = gtk4::ToggleButton::with_label(label);
    b.set_focus_on_click(false);
    b.add_css_class("openscreen-seg-btn");
    set_interactive_cursor(&b);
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
        header.set_margin_start(12);
        header.set_margin_end(12);
        let title = gtk4::Label::new(None);
        title.set_xalign(0.0);
        title.set_hexpand(true);
        title.add_css_class("heading");
        header.append(&title);
        let captions = new_toggle("");
        header.append(&captions);
        let transcribe = button("");
        header.append(&transcribe);
        let (help_tip, help_title, help_body) =
            transcript_help_strings(catalog.borrow().locale.starts_with("fr"));
        let help = build_help_popover_button(help_tip, help_title, help_body);
        header.append(&help.button);
        let preferences = gtk4::Button::from_icon_name("emblem-system-symbolic");
        preferences.add_css_class("flat");
        preferences.set_tooltip_text(Some("Voice & Lip-Sync"));
        set_interactive_cursor(&preferences);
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
            .right_margin(12)
            .pixels_above_lines(6)
            .pixels_below_lines(6)
            .pixels_inside_wrap(9)
            .editable(false)
            .cursor_visible(true)
            .accepts_tab(false)
            .build();
        mark_custom_cursor(&view);
        view.set_cursor_from_name(Some("text"));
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
            .overlay_scrolling(false)
            .child(&view)
            .build();
        overlay.set_child(Some(&scroll));
        let gutter = gtk4::DrawingArea::new();
        gutter.set_can_target(false);
        overlay.add_overlay(&gutter);
        let menu = gtk4::Box::new(gtk4::Orientation::Horizontal, 3);
        menu.add_css_class("toolbar");
        menu.add_css_class("background");
        menu.add_css_class("openscreen-transcript-menu");
        menu.set_valign(gtk4::Align::Start);
        menu.set_halign(gtk4::Align::Start);
        menu.set_visible(false);
        set_default_cursor(&menu);
        // Absorb clicks on small inter-button gaps so clicking the toolbar background
        // never passes through to the TextView to move the caret or dismiss the menu.
        // Restrict to Target phase so child button clicks are never swallowed in Bubble phase (LIN-12).
        let menu_absorb = gtk4::GestureClick::new();
        menu_absorb.set_propagation_phase(gtk4::PropagationPhase::Target);
        menu_absorb.connect_pressed(|g, _, _, _| {
            g.set_state(gtk4::EventSequenceState::Claimed);
        });
        menu.add_controller(menu_absorb);
        let insert = new_toggle("");
        let overtype = new_toggle("");
        overtype.set_group(Some(&insert));
        let voice = button("");
        voice.add_css_class("openscreen-transcript-pill");
        let camera = button("");
        camera.add_css_class("openscreen-transcript-pill");
        let erase = button("⌫");
        let cut = button("✂");
        menu.append(&insert);
        menu.append(&overtype);
        menu.append(&voice);
        menu.append(&camera);
        menu.append(&erase);
        menu.append(&cut);
        overlay.add_overlay(&menu);
        let empty_lbl = gtk4::Label::new(Some(
            "No transcript yet — click Transcribe to generate one.",
        ));
        empty_lbl.add_css_class("caption");
        empty_lbl.add_css_class("openscreen-muted");
        empty_lbl.set_wrap(true);
        empty_lbl.set_justify(gtk4::Justification::Center);
        empty_lbl.set_halign(gtk4::Align::Center);
        empty_lbl.set_valign(gtk4::Align::Center);
        empty_lbl.set_can_target(false);
        empty_lbl.set_margin_start(16);
        empty_lbl.set_margin_end(16);
        empty_lbl.set_visible(false);
        overlay.add_overlay(&empty_lbl);
        root.append(&overlay);
        let status_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        status_box.add_css_class("openscreen-card");
        status_box.set_visible(false);
        let status = gtk4::Label::new(None);
        status.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        status.set_wrap(true);
        status.set_xalign(0.);
        status.set_hexpand(true);
        status.add_css_class("caption");
        let progress_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        progress_box.set_visible(false);
        let spinner = gtk4::Spinner::new();
        spinner.set_visible(false);
        let progress_bar = gtk4::ProgressBar::new();
        progress_bar.set_hexpand(true);
        progress_bar.set_valign(gtk4::Align::Center);
        progress_bar.set_show_text(true);
        progress_bar.set_text(Some("Transcribing…"));
        progress_bar.set_fraction(0.0);
        progress_bar.set_visible(false);
        progress_box.append(&spinner);
        progress_box.append(&progress_bar);
        status_box.append(&status);
        root.append(&progress_box);
        root.append(&status_box);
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
            fill_state: Cell::new(FillState::default()),
            cursor: RefCell::default(),
            view,
            title,
            help,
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
            status_box,
            progress_box,
            progress_bar,
            empty_lbl,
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
            outside_click_bound: Cell::new(false),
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
                    if p.programmatic.get() {
                        return;
                    }
                    {
                        let mut n = p.cursor.borrow_mut();
                        n.focused = true;
                        n.menu_dismissed = false;
                        n.switch(m);
                    }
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
                p.show_menu();
            }
        });
        let weak = Rc::downgrade(&pane);
        pane.view.connect_map(move |_| {
            if let Some(p) = weak.upgrade() {
                p.bind_outside_click();
                p.refresh(false);
            }
        });
        pane.refresh(false);
        pane.schedule_holds();
        apply_interactive_cursors(&root);
        let widget = Self { root, ui: pane };
        widget.apply_locale();
        widget
    }

    pub fn view(&self) -> &gtk4::TextView {
        &self.ui.view
    }

    pub fn floating_menu(&self) -> &gtk4::Box {
        &self.ui.menu
    }

    pub fn help_button(&self) -> &gtk4::MenuButton {
        &self.ui.help.button
    }

    pub fn insert_button(&self) -> &gtk4::ToggleButton {
        &self.ui.insert
    }

    pub fn overtype_button(&self) -> &gtk4::ToggleButton {
        &self.ui.overtype
    }

    pub fn voice_button(&self) -> &gtk4::Button {
        &self.ui.voice
    }

    pub fn camera_button(&self) -> &gtk4::Button {
        &self.ui.camera
    }

    pub fn erase_button(&self) -> &gtk4::Button {
        &self.ui.erase
    }

    pub fn cut_button(&self) -> &gtk4::Button {
        &self.ui.cut
    }

    pub fn is_menu_active(&self) -> bool {
        let n = self.ui.cursor.borrow();
        !self.ui.locked() && n.focused && !n.menu_dismissed
    }

    pub fn simulate_focus_and_place(&self, caret: usize) {
        let s = self.ui.snapshot();
        let clamped = caret.min(s.text.len());
        {
            let mut n = self.ui.cursor.borrow_mut();
            n.anchor = clamped;
            n.place(&s, clamped, true);
            n.focused = true;
            n.menu_dismissed = false;
        }
        self.ui.show_menu();
    }

    pub fn simulate_focus_leave(&self) {
        self.ui.cursor.borrow_mut().focused = false;
        self.ui.menu.set_visible(false);
    }

    pub fn simulate_escape(&self) {
        self.ui.cursor.borrow_mut().menu_dismissed = true;
        self.ui.menu.set_visible(false);
    }

    pub fn simulate_outside_click(&self) {
        if should_dismiss_menu_on_click(false, false) {
            self.ui.cursor.borrow_mut().focused = false;
            self.ui.menu.set_visible(false);
        }
    }

    pub(super) fn apply_locale(&self) {
        let p = &self.ui;
        let fr = p.fr();
        let choose =
            |french: &'static str, english: &'static str| if fr { french } else { english };
        let (help_tip, help_title, help_body) = transcript_help_strings(fr);
        p.help.set_content(help_tip, help_title, help_body);
        p.title.set_text(choose("Transcription", "Transcript"));
        p.captions.set_label("CC");
        p.captions.set_tooltip_text(Some(choose(
            "Afficher les sous-titres dans la vidéo",
            "Show captions on video",
        )));
        p.transcribe.set_label(choose("Transcrire", "Transcribe"));
        p.insert.set_label(choose("Insertion", "Insert"));
        p.insert.set_tooltip_text(Some(choose(
            "Mode insertion : insérer du texte sans écraser (Inser)",
            "Insert mode: insert words without overwriting (Insert)",
        )));
        p.overtype.set_label(choose("Refrappe", "Overtype"));
        p.overtype.set_tooltip_text(Some(choose(
            "Mode refrappe : remplacer les mots existants (Inser)",
            "Overtype mode: replace existing words (Insert)",
        )));
        p.voice.set_label(transcript_popup_voice_label(false, fr));
        p.camera.set_label(transcript_popup_camera_label(false, fr));
        p.extend.set_label(choose("Prolonger", "Extend"));
        p.empty_lbl.set_text(choose(
            "Aucune transcription — cliquez sur Transcrire pour en générer une.",
            "No transcript yet — click Transcribe to generate one.",
        ));
        p.progress_bar.set_text(Some(choose("Transcription…", "Transcribing…")));
        p.update_fill_labels();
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
    fn update_fill_labels(&self) {
        let state = self.fill_state.get();
        let fr = self.fr();
        self.fill_voice.set_label(if state.voice_complete {
            transcript_popup_voice_label(true, fr)
        } else if fr {
            "+ Voix"
        } else {
            "+ Voice"
        });
        self.fill_cam.set_label(if state.camera_complete {
            transcript_popup_camera_label(true, fr)
        } else if fr {
            "+ Caméra"
        } else {
            "+ Camera"
        });
        self.generate.set_label(&self.generate_label());
    }
    fn generate_label(&self) -> String {
        let fr = self.fr();
        if self.cursor.borrow().generating() {
            return if fr { "Annuler" } else { "Cancel" }.to_string();
        }
        let count = self.fill_state.get().queued;
        if count > 0 {
            if fr {
                format!("Générer ({count})")
            } else {
                format!("Generate ({count})")
            }
        } else if fr {
            "Générer".to_string()
        } else {
            "Generate".to_string()
        }
    }
    fn message(&self, text: &str) {
        self.status.set_text(text);
        self.status.set_tooltip_text(Some(text));
        let show = !text.is_empty();
        self.status.set_visible(show);
        self.status_box.set_visible(show);
    }
    fn snapshot(&self) -> Rc<Sheet> {
        self.sheet.borrow().clone()
    }
    fn refresh(self: &Rc<Self>, local: bool) {
        self.programmatic.set(true);
        let d = self.doc.borrow();
        self.captions.set_active(read_caption_settings(&d).enabled);
        let s = Rc::new(Sheet::new(&d));
        // Use the same clip-local requests as the generator, including after an undo.
        let requests = openscreen_core::narration::requests_for_sheet(&d, &s);
        self.fill_state.set(FillState::for_requests(&requests));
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
        self.update_empty_state();
        self.update_fill_labels();
        self.gutter.queue_draw();
        if !local || self.locked() {
            self.menu.set_visible(false);
        }
        self.programmatic.set(false);
        if local {
            self.view.scroll_mark_onscreen(&b.get_insert());
            self.show_menu();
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
        cr.set_font_size(10.5);
        let mut last_y = i32::MIN;
        let mut clip = None;
        let mut add_marker = |i: usize,
                              x: f64,
                              kind: MarkerKind,
                              action: Action,
                              label: &'static str,
                              colour: (f64, f64, f64)| {
            let (_, y, h) = self.position(i);
            let cy = f64::from(y) + f64::from(h.max(12)) * 0.5;
            if markers.iter().any(|m| (m.y - cy).abs() < 1.0 && (m.x - x).abs() < 1.0) {
                return;
            }
            let r = GUTTER_SLOT_RADIUS;
            cr.set_source_rgb(colour.0, colour.1, colour.2);
            cr.arc(x, cy, r, 0., std::f64::consts::TAU);
            let _ = cr.fill();

            cr.set_source_rgb(0.08, 0.09, 0.12);
            match kind {
                MarkerKind::Voice => {
                    // Pure Cairo vector undo-arrow (avoids missing-glyph tofu boxes on Linux toy fonts).
                    cr.set_line_width(1.45);
                    cr.set_line_cap(gtk4::cairo::LineCap::Round);
                    cr.arc(x + 0.3, cy + 0.5, 3.1, -2.55, 0.95);
                    let _ = cr.stroke();
                    // Arrowhead at top-left end of arc (~ -2.55 rad)
                    cr.move_to(x - 3.9, cy - 1.3);
                    cr.line_to(x - 1.2, cy - 3.4);
                    cr.line_to(x - 1.3, cy - 0.5);
                    cr.close_path();
                    let _ = cr.fill();
                }
                MarkerKind::Camera => {
                    // Centered camera body + lens dot glyph
                    cr.rectangle(x - 3.6, cy - 2.3, 5.2, 4.6);
                    let _ = cr.fill();
                    cr.move_to(x + 1.8, cy - 1.2);
                    cr.line_to(x + 4.0, cy - 2.4);
                    cr.line_to(x + 4.0, cy + 2.4);
                    cr.line_to(x + 1.8, cy + 1.2);
                    cr.close_path();
                    let _ = cr.fill();
                }
                MarkerKind::Cut => {
                    // Centered crisp scissors/cut cross glyph
                    cr.set_line_width(1.5);
                    cr.move_to(x - 3.2, cy - 3.2);
                    cr.line_to(x + 3.2, cy + 3.2);
                    cr.move_to(x + 3.2, cy - 3.2);
                    cr.line_to(x - 3.2, cy + 3.2);
                    let _ = cr.stroke();
                }
            }
            markers.push(Marker {
                x,
                y: cy,
                action,
                label,
            });
        };
        let has_words = s.pieces.iter().any(|p| !p.gap());
        if !has_words {
            return;
        }
        let speeds = openscreen_core::audio_live::doc_speed_spans(&doc);
        for (idx, p) in s.pieces.iter().enumerate() {
            let (_, y, h) = self.position(p.range.start);
            if y != last_y {
                last_y = y;
                let cy = f64::from(y) + f64::from(h.max(12)) * 0.5;
                cr.set_font_size(10.0);
                cr.set_source_rgb(0.59, 0.63, 0.70);
                if clip != Some(p.clip) {
                    let clip_txt = (p.clip + 1).to_string();
                    let baseline_y = cr
                        .text_extents(&clip_txt)
                        .map(|ext| cy - ext.height() * 0.5 - ext.y_bearing())
                        .unwrap_or((y + h - 3) as f64);
                    cr.move_to(GUTTER_CLIP_X, baseline_y);
                    let _ = cr.show_text(&clip_txt);
                    clip = Some(p.clip);
                }
                let elapsed = openscreen_core::timeline::project_raw_timeline_sec_to_playback(
                    &doc.timeline.clips,
                    &doc.timeline.trim_ranges,
                    p.time.start,
                    &speeds,
                );
                let time_txt = format!("{elapsed:.1}s");
                if let Ok(ext) = cr.text_extents(&time_txt) {
                    let tx = (GUTTER_TIME_RIGHT_X - ext.width() - ext.x_bearing())
                        .max(GUTTER_CLIP_X + 14.0);
                    let ty = cy - ext.height() * 0.5 - ext.y_bearing();
                    cr.move_to(tx, ty);
                } else {
                    cr.move_to(GUTTER_CLIP_X + 16.0, (y + h - 3) as f64);
                }
                let _ = cr.show_text(&time_txt);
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
                        GUTTER_VOICE_X,
                        MarkerKind::Voice,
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
                    GUTTER_CAMERA_X,
                    MarkerKind::Camera,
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
                GUTTER_CUT_X,
                MarkerKind::Cut,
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
    fn update_empty_state(&self) {
        let s = self.snapshot();
        let has_words = s.pieces.iter().any(|p| !p.gap());
        let n = self.cursor.borrow();
        self.empty_lbl
            .set_visible(!has_words && !n.transcribing && !n.recording);
    }
    fn update_controls(&self) {
        let n = self.cursor.borrow();
        let busy = n.generating() || n.transcribing;
        self.edit_controls.set_sensitive(!self.locked());
        self.progress_box.set_visible(busy);
        self.spinner.set_visible(busy);
        self.spinner.set_spinning(busy);
        self.progress_bar.set_visible(n.transcribing);
        if n.transcribing {
            self.progress_bar.set_text(Some(if self.fr() {
                "Transcription…"
            } else {
                "Transcribing…"
            }));
            self.progress_bar.pulse();
        }
        self.transcribe.set_sensitive(!self.locked());
        self.captions.set_sensitive(!n.generating());
        self.mic.set_sensitive(!n.generating() && !n.transcribing);
        self.generate.set_sensitive(!n.recording && !n.transcribing);
        self.view.set_sensitive(!n.generating());
        self.menu.set_visible(false);
        drop(n);
        self.update_empty_state();
        self.generate.set_label(&self.generate_label());
    }
    fn show_menu(&self) {
        let n = self.cursor.borrow();
        if self.locked() || n.menu_dismissed || !n.focused {
            self.menu.set_visible(false);
            return;
        }
        let s = self.snapshot();
        if s.pieces.is_empty() {
            self.menu.set_visible(false);
            return;
        }
        let range = n.selection();
        let speech = s.selected_words(range.clone()).next().is_some();
        let redo = speech && s.voice_choice(range.clone()).unwrap_or_default();
        let cam_active = speech && s.selected_words(s.camera_target(range)).all(|p| p.camera);
        let fr = self.fr();
        self.voice
            .set_label(transcript_popup_voice_label(redo, fr));
        set_widget_css_class(&self.voice, "os-pill-active", redo);
        self.voice.set_visible(speech);
        self.camera.set_visible(speech);
        self.camera
            .set_label(transcript_popup_camera_label(cam_active, fr));
        set_widget_css_class(&self.camera, "os-pill-active", cam_active);
        self.erase.set_visible(speech);
        let prev = self.programmatic.replace(true);
        let is_insert = n.mode == Mode::Insert;
        self.insert.set_active(is_insert);
        self.overtype.set_active(!is_insert);
        set_widget_css_class(&self.insert, "os-pill-active", is_insert);
        set_widget_css_class(&self.overtype, "os-pill-active", !is_insert);
        self.programmatic.set(prev);
        if !self.view.is_mapped() {
            self.menu.set_visible(false);
            return;
        }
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
        if self.view.has_focus() {
            n.focused = true;
        }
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
        let keep_open = matches!(
            a,
            Action::Retake | Action::RetakeCamera | Action::Erase | Action::Cut
        );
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
        if keep_open && !self.locked() {
            {
                let mut n = self.cursor.borrow_mut();
                n.focused = true;
                n.menu_dismissed = false;
            }
            self.show_menu();
        }
        self.view.grab_focus();
    }
    fn type_text(self: &Rc<Self>, text: &str) {
        self.edit(|tx, _| tx.narration_type(text));
    }
    fn bind_outside_click(self: &Rc<Self>) {
        if self.outside_click_bound.get() {
            return;
        }
        let Some(win) = self
            .view
            .root()
            .and_then(|r| r.downcast::<gtk4::Window>().ok())
        else {
            return;
        };
        self.outside_click_bound.set(true);
        let outside = gtk4::GestureClick::new();
        outside.set_button(0);
        outside.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        let win_weak = win.downgrade();
        outside.connect_pressed(move |_, _, x, y| {
            let (Some(p), Some(w)) = (weak.upgrade(), win_weak.upgrade()) else {
                return;
            };
            if !p.menu.is_visible() && !p.cursor.borrow().focused {
                return;
            }
            let pt = gtk4::graphene::Point::new(x as f32, y as f32);
            let inside = |target: &gtk4::Widget| {
                target.is_mapped()
                    && w.compute_point(target, &pt).is_some_and(|local| {
                        (0.0..=target.width() as f32).contains(&local.x())
                            && (0.0..=target.height() as f32).contains(&local.y())
                    })
            };
            let in_view = inside(p.view.upcast_ref::<gtk4::Widget>());
            let in_menu = inside(p.menu.upcast_ref::<gtk4::Widget>());
            if should_dismiss_menu_on_click(in_view, in_menu) {
                p.cursor.borrow_mut().focused = false;
                p.menu.set_visible(false);
            }
        });
        win.add_controller(outside);
    }
    fn marker(&self, x: f64, y: f64) -> Option<Marker> {
        self.markers
            .borrow()
            .iter()
            .find(|m| {
                (x - m.x).abs() <= GUTTER_SLOT_RADIUS + 1.5
                    && (y - m.y).abs() <= GUTTER_SLOT_RADIUS + 2.0
            })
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
                    p.cursor.borrow_mut().menu_dismissed = false;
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
                    {
                        let mut n = p.cursor.borrow_mut();
                        n.focused = true;
                        n.menu_dismissed = false;
                    }
                    p.queue_place();
                }
            }
        });
        self.view.add_controller(gesture);

        // Track hover cursor across TextView: gutter badges -> pointer, empty gutter -> default, prose -> text
        let motion = gtk4::EventControllerMotion::new();
        let last_cur = Rc::new(Cell::new("text"));
        {
            let weak = Rc::downgrade(self);
            let cur_slot = Rc::clone(&last_cur);
            motion.connect_motion(move |_, x, y| {
                if let Some(p) = weak.upgrade() {
                    let cur = transcript_hover_cursor_name(
                        p.locked(),
                        p.marker(x, y).is_some(),
                        x,
                    );
                    if cur_slot.replace(cur) != cur {
                        p.view.set_cursor_from_name(Some(cur));
                    }
                }
            });
        }
        {
            let weak = Rc::downgrade(self);
            let cur_slot = Rc::clone(&last_cur);
            motion.connect_leave(move |_| {
                if let Some(p) = weak.upgrade() {
                    if cur_slot.replace("default") != "default" {
                        p.view.set_cursor_from_name(Some("default"));
                    }
                }
            });
        }
        self.view.add_controller(motion);

        // Dismiss the floating contextual menu ONLY when focus genuinely leaves the Transcript view
        // (clicking Audio / Camera / Insert / Overtype keeps focus in `view` and keeps the menu open).
        let focus_ctrl = gtk4::EventControllerFocus::new();
        {
            let weak = Rc::downgrade(self);
            focus_ctrl.connect_enter(move |_| {
                if let Some(p) = weak.upgrade() {
                    p.cursor.borrow_mut().focused = true;
                }
            });
        }
        {
            let weak = Rc::downgrade(self);
            focus_ctrl.connect_leave(move |_| {
                if let Some(p) = weak.upgrade() {
                    let inside_menu = p
                        .view
                        .root()
                        .and_then(|r| r.downcast::<gtk4::Window>().ok())
                        .and_then(|win| gtk4::prelude::GtkWindowExt::focus(&win))
                        .is_some_and(|w| {
                            &w == p.menu.upcast_ref::<gtk4::Widget>() || w.is_ancestor(&p.menu)
                        });
                    if !inside_menu {
                        p.cursor.borrow_mut().focused = false;
                        p.menu.set_visible(false);
                    }
                }
            });
        }
        self.view.add_controller(focus_ctrl);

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
                Key::Escape => {
                    p.cursor.borrow_mut().menu_dismissed = true;
                    p.menu.set_visible(false);
                }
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

    #[test]
    fn fill_state_counts_requested_layers_and_checks_all_passages() {
        use super::FillState;
        use openscreen_core::narration::Request;
        let first = Request {
            clip_id: "A".into(),
            start: 0.0,
            end: 1.0,
            text: "One".into(),
            voice: true,
            camera: true,
            has_voice: false,
            missing_camera: false,
            missing_voice: false,
        };
        let second = Request {
            clip_id: "B".into(),
            text: "Two".into(),
            voice: false,
            camera: false,
            has_voice: true,
            missing_camera: true,
            ..first.clone()
        };
        let empty = FillState::for_requests(&[]);
        assert!(!empty.voice_complete && !empty.camera_complete);
        let done = FillState::for_requests(std::slice::from_ref(&first));
        assert!(done.voice_complete && done.camera_complete);
        let mixed = FillState::for_requests(&[first, second]);
        assert!(mixed.voice_complete && !mixed.camera_complete);
        assert_eq!(mixed.queued, 2);
    }

    #[test]
    fn transcript_popup_voice_and_camera_labels_are_explicit_and_localized() {
        assert_eq!(super::transcript_popup_voice_label(false, false), "Voice");
        assert_eq!(super::transcript_popup_voice_label(true, false), "✓ Voice");
        assert_eq!(super::transcript_popup_voice_label(false, true), "Voix");
        assert_eq!(super::transcript_popup_voice_label(true, true), "✓ Voix");

        assert_eq!(super::transcript_popup_camera_label(false, false), "Camera");
        assert_eq!(
            super::transcript_popup_camera_label(true, false),
            "✓ Camera"
        );
        assert_eq!(super::transcript_popup_camera_label(false, true), "Caméra");
        assert_eq!(
            super::transcript_popup_camera_label(true, true),
            "✓ Caméra"
        );
        assert!(!super::transcript_popup_camera_label(false, false).contains('◉'));
        assert!(!super::transcript_popup_camera_label(true, true).contains('◉'));
    }
}
