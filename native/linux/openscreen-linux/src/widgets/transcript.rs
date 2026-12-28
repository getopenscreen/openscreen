//! GTK editor bindings. The writing surface is a projection of the shared sheet.
//! All text offsets count Unicode scalar values.
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gtk4::{gdk, glib, prelude::*};
use openscreen_app::narration_clips::pending_hold;
use openscreen_core::captions::{read_caption_settings, write_caption_settings};
use openscreen_core::{
    commands::{CommandHistory, DocumentCommand},
    document::AxcutDocument,
    narration::{recording::added_voices, Action, Editor, Mode, Session, Sheet},
};

use crate::theme::{
    apply_interactive_cursors, build_help_popover_button, mark_custom_cursor, set_default_cursor,
    set_interactive_cursor, HelpPopoverButton,
};
use crate::{audio::LiveAudioWorker, i18n::LocaleCatalog, secrets_linux::LinuxSecretServiceStore};

mod media;
mod recording;
mod review;
pub(super) mod setup;
mod transcribe;
mod writing;

const CUT_RADIUS: f64 = 7.;

/// Decide whether a click at window coordinates should dismiss the Transcript floating menu.
pub fn should_dismiss_menu_on_click(inside_view: bool, inside_menu: bool) -> bool {
    !inside_view && !inside_menu
}

/// Compute clamped `(margin_start, margin_top)` for the Transcript floating action menu
/// so right-clicking a word near the right edge keeps `[Insert clip | Delete inserted clip]`
/// 100% inside the Transcript pane without clipping behind the right Inspector rail.
pub fn clamp_transcript_menu_position(
    anchor_x: i32,
    anchor_y: i32,
    line_height: i32,
    menu_width: i32,
    menu_height: i32,
    pane_width: i32,
    pane_height: i32,
) -> (i32, i32) {
    const EDGE_PAD: i32 = 6;
    const GAP_Y: i32 = 5;
    const CARET_OFFSET_X: i32 = 12;

    let eff_menu_w = menu_width.max(0);
    let eff_menu_h = menu_height.max(1);
    let max_x = (pane_width - eff_menu_w - EDGE_PAD).max(EDGE_PAD);
    let margin_start = (anchor_x - CARET_OFFSET_X).clamp(EDGE_PAD, max_x);

    let below_y = anchor_y + line_height.max(0) + GAP_Y;
    let fits_below = below_y + eff_menu_h + EDGE_PAD <= pane_height;
    let margin_top = if fits_below {
        below_y.max(EDGE_PAD)
    } else {
        let above_y = anchor_y - eff_menu_h - GAP_Y;
        let max_y = (pane_height - eff_menu_h - EDGE_PAD).max(EDGE_PAD);
        above_y.clamp(EDGE_PAD, max_y)
    };

    (margin_start, margin_top)
}

/// Resolve the cursor name over the Transcript `TextView` (cut markers -> `"pointer"`,
/// margin or locked state -> `"default"`, editable text prose -> `"text"`).
pub fn transcript_hover_cursor_name(
    locked: bool,
    over_marker: bool,
    x: f64,
    margin: i32,
) -> &'static str {
    if locked {
        "default"
    } else if over_marker {
        "pointer"
    } else if x < f64::from(margin) {
        "default"
    } else {
        "text"
    }
}

fn transcript_help_strings(fr: bool) -> (&'static str, &'static str, &'static str) {
    if fr {
        (
            "Aide sur l’édition de la transcription",
            "Éditer via la transcription",
            "Écrivez dans le temps disponible. Clic droit pour insérer un clip, sélectionnez du texte pour couper la vidéo. Ctrl+Z annule la dernière modification.",
        )
    } else {
        (
            "Transcript editing help",
            "Editing with Transcript",
            "Type within the available time. Right-click to insert a clip or select text to cut video. Ctrl+Z undoes the last edit.",
        )
    }
}

pub struct TranscriptPaneWidget {
    pub root: gtk4::Box,
    ui: Rc<Pane>,
}

struct Pane {
    /// Advanced choices. While they exist, the two switches do not apply.
    plan: RefCell<Option<openscreen_core::narration::review::Plan>>,
    switches: Cell<(bool, bool)>,
    /// The project these choices belong to.
    project: RefCell<(String, String)>,
    doc: Rc<RefCell<AxcutDocument>>,
    history: Rc<RefCell<CommandHistory>>,
    catalog: Rc<RefCell<LocaleCatalog>>,
    settings: PathBuf,
    open_preferences: Rc<dyn Fn() -> libadwaita::Dialog>,
    vault: Rc<LinuxSecretServiceStore>,
    audio: Rc<LiveAudioWorker>,
    seek: Rc<dyn Fn(f64)>,
    changed: Rc<dyn Fn()>,
    sheet: RefCell<Rc<Sheet>>,
    cursor: RefCell<Editor>,
    view: gtk4::TextView,
    ink: gtk4::DrawingArea,
    displayed: RefCell<writing::Projection>,
    last_visual: Cell<usize>,
    markers: RefCell<Vec<Marker>>,
    title: gtk4::Label,
    help: HelpPopoverButton,
    preferences: gtk4::Button,
    cut: gtk4::Button,
    menu: gtk4::Box,
    insert: gtk4::Button,
    remove: gtk4::Button,
    playhead: Cell<Option<f64>>,
    /// The recordings whose silences were looked for.
    listened: RefCell<Vec<String>>,
    captions: gtk4::ToggleButton,
    status: gtk4::Label,
    status_box: gtk4::Box,
    progress_box: gtk4::Box,
    progress_bar: gtk4::ProgressBar,
    spinner: gtk4::Spinner,
    mic: gtk4::Button,
    mic_icon: gtk4::Image,
    mic_label: gtk4::Label,
    generate: gtk4::Button,
    transcribe: gtk4::Button,
    remove_silences: gtk4::Button,
    more: gtk4::MenuButton,
    restore: gtk4::Button,
    programmatic: Cell<bool>,
    placement_queued: Cell<bool>,
    own_change: Cell<bool>,
    outside_click_bound: Cell<bool>,
    rendered: Cell<u64>,
    take: RefCell<Option<recording::Take>>,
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
        open_preferences: Rc<dyn Fn() -> libadwaita::Dialog>,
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
        transcribe.set_widget_name("transcript-transcribe");
        transcribe.remove_css_class("flat");
        transcribe.add_css_class("openscreen-seg-btn");
        transcribe.set_margin_start(12);
        transcribe.set_margin_end(12);
        let remove_silences = button("");
        remove_silences.set_widget_name("transcript-remove-silences");
        remove_silences.remove_css_class("flat");
        remove_silences.add_css_class("openscreen-seg-btn");
        remove_silences.set_margin_start(12);
        remove_silences.set_margin_end(12);
        remove_silences.set_visible(false);
        let (help_tip, help_title, help_body) =
            transcript_help_strings(catalog.borrow().locale.starts_with("fr"));
        let help = build_help_popover_button(help_tip, help_title, help_body);
        header.append(&help.button);
        let preferences = button("");
        preferences.add_css_class("flat");
        preferences.set_tooltip_text(Some("Voice & Lip-Sync"));
        set_interactive_cursor(&preferences);
        let on_settings = Rc::clone(&open_preferences);
        preferences.connect_clicked(move |_| drop(on_settings()));
        let more = gtk4::MenuButton::builder()
            .icon_name("view-more-symbolic")
            .build();
        more.add_css_class("flat");
        set_interactive_cursor(&more);
        let popup = gtk4::Popover::new();
        let options = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        popup.set_child(Some(&options));
        more.set_popover(Some(&popup));
        options.append(&preferences);
        let restore = button("");
        restore.set_widget_name("transcript-restore");
        options.append(&restore);
        let voices = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        options.append(&voices);
        root.append(&header);
        root.append(&transcribe);
        root.append(&remove_silences);
        let overlay = gtk4::Overlay::new();
        overlay.set_vexpand(true);
        let view = writing::surface();
        mark_custom_cursor(&view);
        view.set_cursor_from_name(Some("text"));
        let buf = view.buffer();
        buf.set_enable_undo(false);
        let scroll = gtk4::ScrolledWindow::builder()
            .vexpand(true)
            .hexpand(true)
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .overlay_scrolling(false)
            .child(&view)
            .build();
        overlay.set_child(Some(&scroll));
        let ink = gtk4::DrawingArea::new();
        ink.set_can_target(false);
        overlay.add_overlay(&ink);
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
        let insert = button("");
        let cut = button("");
        menu.append(&insert);
        let remove = button("");
        remove.set_widget_name("transcript-remove-clip");
        remove.set_visible(false);
        menu.append(&remove);
        menu.append(&cut);
        overlay.add_overlay(&menu);
        overlay.set_clip_overlay(&menu, true);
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
        footer.set_margin_start(12);
        footer.set_margin_end(12);
        footer.set_margin_bottom(12);
        let generate = button("");
        generate.set_widget_name("transcript-generate");
        generate.remove_css_class("flat");
        generate.add_css_class("openscreen-export-btn");
        header.append(&more);
        for action in [&preferences, &restore] {
            let popup = popup.downgrade();
            action.connect_clicked(move |_| {
                if let Some(popup) = popup.upgrade() {
                    popup.popdown();
                }
            });
        }
        let mic = button("");
        mic.set_widget_name("transcript-record");
        mic.remove_css_class("flat");
        mic.add_css_class("openscreen-seg-btn");
        mic.set_hexpand(true);
        let mic_label = gtk4::Label::new(None);
        let mic_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        mic_box.set_halign(gtk4::Align::Center);
        let mic_icon = gtk4::Image::from_icon_name("audio-input-microphone-symbolic");
        mic_box.append(&mic_icon);
        mic_box.append(&mic_label);
        mic.set_child(Some(&mic_box));
        footer.append(&mic);
        footer.append(&generate);
        root.append(&footer);
        let pane = Rc::new(Pane {
            plan: RefCell::default(),
            switches: Cell::new((true, true)),
            project: RefCell::default(),
            doc,
            history,
            catalog,
            settings: config_dir,
            open_preferences,
            vault,
            audio,
            seek: on_seek,
            changed: on_doc_changed,
            sheet: RefCell::new(Rc::new(Sheet::default())),
            cursor: RefCell::default(),
            view,
            title,
            help,
            preferences,
            cut,
            menu,
            ink,
            displayed: RefCell::default(),
            last_visual: Cell::new(0),
            markers: RefCell::default(),
            insert,
            remove,
            playhead: Cell::new(None),
            listened: RefCell::default(),
            captions,
            status,
            status_box,
            progress_box,
            progress_bar,
            spinner,
            mic,
            mic_icon,
            mic_label,
            generate,
            transcribe,
            remove_silences,
            more,
            restore,
            programmatic: Cell::new(false),
            placement_queued: Cell::new(false),
            own_change: Cell::new(false),
            outside_click_bound: Cell::new(false),
            rendered: Cell::new(0),
            take: RefCell::default(),
            cancel: RefCell::default(),
        });
        let weak = Rc::downgrade(&pane);
        pane.cut.connect_clicked(move |_| {
            if let Some(p) = weak.upgrade() {
                p.action(Action::Cut);
            }
        });
        writing::install(&pane);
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
                if p.take.borrow().is_some() {
                    recording::toggle(&p);
                } else {
                    review::open(&p)
                }
            }
        });
        let weak = Rc::downgrade(&pane);
        popup.connect_show(move |popup| {
            while let Some(row) = voices.first_child() {
                voices.remove(&row);
            }
            let Some(p) = weak.upgrade() else { return };
            for (id, title) in added_voices(&p.doc.borrow(), p.fr()) {
                let row = button(&title);
                let (weak, popup) = (Rc::downgrade(&p), popup.downgrade());
                row.connect_clicked(move |_| {
                    if let Some(popup) = popup.upgrade() {
                        popup.popdown();
                    }
                    if let Some(p) = weak.upgrade() {
                        p.action(Action::RemoveVoice(id.clone()));
                    }
                });
                voices.append(&row);
            }
        });
        let weak = Rc::downgrade(&pane);
        pane.mic.connect_clicked(move |_| {
            if let Some(p) = weak.upgrade() {
                if p.cursor.borrow().taking() {
                    recording::cancel(&p);
                } else {
                    recording::toggle(&p);
                }
            }
        });
        let weak = Rc::downgrade(&pane);
        pane.transcribe.connect_clicked(move |_| {
            if let Some(p) = weak.upgrade() {
                transcribe::start(&p)
            }
        });
        let weak = Rc::downgrade(&pane);
        pane.remove_silences.connect_clicked(move |_| {
            let Some(p) = weak.upgrade() else {
                return;
            };
            if p.locked() {
                return;
            }
            let outcome = p.history.borrow_mut().apply(
                &mut p.doc.borrow_mut(),
                DocumentCommand::RemoveAllTranscriptSilences,
            );
            match outcome {
                Ok(_) => {
                    p.cursor.borrow_mut().after_history();
                    p.commit();
                }
                Err(err) => p.message(&err.to_string()),
            }
        });
        review::install(&pane);
        pane.connect_input();
        let weak = Rc::downgrade(&pane);
        pane.ink.set_draw_func(move |_, ctx, width, _| {
            if let Some(p) = weak.upgrade() {
                writing::paint(&p, ctx, width)
            }
        });
        let weak = Rc::downgrade(&pane);
        scroll.vadjustment().connect_value_changed(move |_| {
            if let Some(p) = weak.upgrade() {
                p.ink.queue_draw();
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

    /// The microphone shortcut. It starts at the playhead, then finishes the take.
    pub fn record_voice(&self) {
        if !self.ui.locked() {
            self.ui.cursor.borrow_mut().blur();
        }
        recording::toggle(&self.ui);
    }

    /// Every other key waits, so the take always fits the text it started in.
    pub fn take_key(&self, key: gdk::Key, again: bool) -> bool {
        use gdk::Key;
        if !self.ui.cursor.borrow().taking() {
            return false;
        }
        if key == Key::Escape {
            recording::cancel(&self.ui);
        } else if again || matches!(key, Key::Return | Key::KP_Enter | Key::space) {
            recording::toggle(&self.ui);
        }
        true
    }

    pub fn floating_menu(&self) -> &gtk4::Box {
        &self.ui.menu
    }

    pub fn help_button(&self) -> &gtk4::MenuButton {
        &self.ui.help.button
    }

    pub fn insert_button(&self) -> &gtk4::Button {
        &self.ui.insert
    }

    pub fn remove_button(&self) -> &gtk4::Button {
        &self.ui.remove
    }

    pub fn cut_button(&self) -> &gtk4::Button {
        &self.ui.cut
    }

    pub fn remove_silences_button(&self) -> &gtk4::Button {
        &self.ui.remove_silences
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
            self.ui.playhead.set(Some(n.place(&s, clamped, true)));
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
        let cat = p.catalog.borrow().clone();
        let fr = cat.locale.starts_with("fr");
        let fa = cat.locale.starts_with("fa");
        let choose = |french: &'static str, persian: &'static str, english: &'static str| {
            if fr {
                french
            } else if fa {
                persian
            } else {
                english
            }
        };
        let help_tip = cat.t_or("settings.panes.help", choose("Aide sur l’édition de la transcription", "راهنما", "Transcript editing help"));
        let help_title = cat.t_or("settings.transcript.title", "Transcript");
        let help_body = cat.t_or(
            "settings.transcript.help",
            if fr {
                "Écrivez dans le temps disponible. Clic droit pour insérer un clip, sélectionnez du texte pour couper la vidéo. Ctrl+Z annule la dernière modification."
            } else {
                "Type within the available time. Right-click to insert a clip or select text to cut video. Ctrl+Z undoes the last edit."
            },
        );
        p.help.set_content(&help_tip, &help_title, &help_body);
        p.more.set_tooltip_text(Some(choose("Autres options", "گزینه‌های بیشتر", "More options")));
        p.restore.set_label(choose(
            "Restaurer les originaux…",
            "بازگرداندن نسخه‌های اصلی…",
            "Restore originals…",
        ));
        p.preferences.set_label(choose(
            "Voix et synchronisation labiale",
            "صدا و همگام‌سازی لب",
            "Voice & Lip-Sync",
        ));
        p.title.set_text(&cat.t_or("settings.transcript.title", "Transcript"));
        p.captions.set_label("CC");
        p.captions.set_tooltip_text(Some(&cat.t_or(
            "settings.captions.show",
            choose(
                "Afficher les sous-titres dans la vidéo",
                "نمایش زیرنویس",
                "Show captions on video",
            ),
        )));
        let transcribe_lbl = cat.t_or(
            "settings.transcript.transcribeNow",
            choose(
                "Transcrire avec Whisper en local",
                "تبدیل گفتار به متن",
                "Transcribe with local Whisper",
            ),
        );
        p.transcribe.set_label(&transcribe_lbl);
        p.insert
            .set_label(choose("Insérer un clip", "درج کلیپ", "Insert clip"));
        p.cut
            .set_label(choose("Couper la vidéo", "برش ویدیو", "Cut video"));
        p.insert.set_tooltip_text(Some(choose(
            "Ajouter du temps sur une image fixe",
            "افزودن زمان روی فریم ثابت",
            "Add time on a still frame",
        )));
        p.generate.set_label(&p.generate_label());
        p.mic_label.set_text(&p.mic_text());
        p.remove.set_label(choose(
            "Supprimer le clip inséré",
            "حذف کلیپ درج‌شده",
            "Delete inserted clip",
        ));
        p.progress_bar.set_text(Some(&cat.t_or(
            "settings.transcript.transcribing",
            choose("Transcription…", "در حال تبدیل گفتار به متن…", "Transcribing…"),
        )));
        p.transcribe.set_tooltip_text(Some(&transcribe_lbl));
        p.preferences.set_tooltip_text(Some(choose(
            "Voix et synchronisation labiale",
            "صدا و همگام‌سازی لب",
            "Voice & Lip-Sync",
        )));
        p.cut
            .set_tooltip_text(Some(choose("Couper la vidéo", "برش ویدیو", "Cut video")));
        p.mic.set_tooltip_text(Some(&cat.t_or(
            "timeline.audio.record",
            choose("Enregistrer votre voix", "ضبط گویندگی", "Record your voice"),
        )));
        p.remove.set_tooltip_text(Some(choose(
            "Retirer ce clip et son temps",
            "حذف این کلیپ و زمان آن",
            "Remove this clip and its time",
        )));
        p.generate.set_tooltip_text(Some(choose(
            "Vérifier les médias à générer",
            "بررسی رسانه‌ها برای تولید",
            "Review media to generate",
        )));
        p.ink.queue_draw();
        p.update_silence_button();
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
        p.playhead.set(Some(sec));
        p.follow_time();
        p.ink.queue_draw();
        if !p.view.is_mapped() || !p.cursor.borrow().selection().is_empty() {
            return;
        }
        let offset = p.snapshot().at_time(sec);
        let (_, y, h) = p.position(offset);
        if y < 0 || y + h > p.view.height() {
            let mut iter = p
                .view
                .buffer()
                .iter_at_offset(p.displayed.borrow().visual(offset) as i32);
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
    fn generate_label(&self) -> String {
        let cat = self.catalog.borrow();
        if self.cursor.borrow().generating() {
            return cat.t_or("common.actions.cancel", "Cancel");
        }
        if self.cursor.borrow().recording.is_some() {
            return cat.t_or("common.actions.done", "Done");
        }
        cat.t_or("editor.transcript.generate", "✧ Generate…")
    }
    fn mic_text(&self) -> String {
        let cat = self.catalog.borrow();
        if self.cursor.borrow().taking() {
            cat.t_or("common.actions.cancel", "Cancel")
        } else {
            cat.t_or("editor.topbar.modes.rec", "Record")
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
        review::invalidate(self, &d);
        let s = Rc::new(Sheet::new(&d));
        self.markers.borrow_mut().clear();
        writing::render(&self.view, &self.displayed, &s, &d);
        drop(d);
        let b = self.view.buffer();
        let mut n = self.cursor.borrow_mut();
        if !local {
            n.after_history();
        }
        n.caret = n.caret.min(s.text.len());
        n.anchor = n.anchor.min(s.text.len());
        let to_iter = |i| b.iter_at_offset(self.displayed.borrow().visual(i) as i32);
        self.last_visual
            .set(self.displayed.borrow().visual(n.caret));
        b.select_range(&to_iter(n.caret), &to_iter(n.anchor));
        drop(n);
        self.sheet.replace(s);
        self.offer_transcription();
        self.generate.set_label(&self.generate_label());
        self.ink.queue_draw();
        if !local || self.locked() {
            self.menu.set_visible(false);
        }
        self.programmatic.set(false);
        if local {
            self.view.scroll_mark_onscreen(&b.get_insert());
            self.show_menu();
        }
    }
    /// The timeline moved: the caret goes with it, in our state and in GTK's.
    fn follow_time(&self) {
        let Some(sec) = self.playhead.get().filter(|_| !self.locked()) else {
            return;
        };
        let mut n = self.cursor.borrow_mut();
        let before = n.caret;
        n.follow_time(&self.snapshot(), sec);
        if n.caret != before {
            let visual = self.displayed.borrow().visual(n.caret);
            let b = self.view.buffer();
            self.last_visual.set(visual);
            let was = self.programmatic.replace(true);
            b.place_cursor(&b.iter_at_offset(visual as i32));
            self.programmatic.set(was);
        }
    }
    fn position(&self, offset: usize) -> (i32, i32, i32) {
        self.buffer_position(self.displayed.borrow().visual(offset))
    }
    fn buffer_position(&self, offset: usize) -> (i32, i32, i32) {
        let rect = self
            .view
            .iter_location(&self.view.buffer().iter_at_offset(offset as i32));
        let (x, y) =
            self.view
                .buffer_to_window_coords(gtk4::TextWindowType::Widget, rect.x(), rect.y());
        (x, y, rect.height())
    }
    fn locked(&self) -> bool {
        self.cancel.borrow().is_some() || self.cursor.borrow().taking()
    }
    fn transcribing(&self) -> bool {
        self.locked() && !self.cursor.borrow().generating() && !self.cursor.borrow().taking()
    }
    fn offer_transcription(&self) {
        let offered = self.snapshot().untranscribed(&self.doc.borrow()).is_some();
        self.transcribe.set_visible(offered && !self.locked());
        self.update_silence_button();
    }
    fn update_silence_button(&self) {
        let count = openscreen_core::transcript_ops::count_transcript_silences(&self.doc.borrow());
        let visible = count > 0 && !self.locked();
        if visible {
            let cat = self.catalog.borrow();
            let label = cat
                .t_or(
                    "settings.transcript.removeAllSilences",
                    "Remove all silences ({{n}})",
                )
                .replace("{{n}}", &count.to_string());
            let hint = cat.t_or(
                "settings.transcript.removeAllSilencesHint",
                "Cut every [silence] pill out of the film in one step. Ctrl+Z brings them back.",
            );
            self.remove_silences.set_label(&label);
            self.remove_silences.set_tooltip_text(Some(&hint));
        }
        self.remove_silences.set_visible(visible);
    }
    fn update_controls(&self) {
        let (busy, transcribing) = (self.locked(), self.transcribing());
        let generating = busy && !transcribing;
        let recording = self.cursor.borrow().recording.is_some();
        let taking = self.cursor.borrow().taking();
        self.more.set_sensitive(!busy);
        self.progress_box.set_visible(busy);
        self.spinner.set_visible(busy && !recording);
        self.spinner.set_spinning(busy && !recording);
        self.progress_bar.set_visible(transcribing || recording);
        self.mic.set_sensitive(!busy || taking);
        self.mic_icon.set_visible(!taking);
        self.mic.set_has_tooltip(!taking);
        self.generate.set_visible(!taking || recording);
        self.mic_label.set_text(&self.mic_text());
        if transcribing {
            let text = self
                .catalog
                .borrow()
                .t_or("settings.transcript.transcribing", "Transcribing…");
            self.progress_bar.set_text(Some(&text));
            self.progress_bar.pulse();
        }
        self.captions.set_sensitive(!generating);
        self.generate.set_sensitive(!transcribing);
        self.view.set_sensitive(!generating);
        self.menu.set_visible(false);
        self.offer_transcription();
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
        self.insert.set_visible(false);
        self.remove.set_visible(false);
        self.cut.set_visible(!range.is_empty());
        if range.is_empty() {
            self.menu.set_visible(false);
            return;
        }
        self.position_menu(n.caret);
    }
    fn position_menu(&self, caret: usize) {
        if !self.view.is_mapped() {
            self.menu.set_visible(false);
            return;
        }
        let (x, y, h) = self.position(caret);
        let overlay_w = self.menu.parent().map_or(0, |p| p.width());
        let overlay_h = self.menu.parent().map_or(0, |p| p.height());
        let pane_w = if overlay_w > 0 {
            self.view.width().min(overlay_w)
        } else {
            self.view.width()
        };
        let pane_h = if overlay_h > 0 {
            self.view.height().min(overlay_h)
        } else {
            self.view.height()
        };
        if y + h < 0 || y >= pane_h || pane_w <= 0 {
            self.menu.set_visible(false);
            return;
        }
        // Make the menu visible BEFORE measuring: in GTK4, `gtk_widget_measure()`
        // returns 0 for hidden widgets, which previously bypassed right-edge clamping
        // and let `[Insert clip | Delete inserted clip]` overflow behind the Inspector rail.
        self.menu.set_orientation(gtk4::Orientation::Horizontal);
        self.menu.set_visible(true);
        let (min_w, nat_w, _, _) = self.menu.measure(gtk4::Orientation::Horizontal, -1);
        let mut menu_w = nat_w.max(min_w);
        if pane_w > 12 && menu_w > pane_w - 12 {
            self.menu.set_orientation(gtk4::Orientation::Vertical);
            let (vmin_w, vnat_w, _, _) = self.menu.measure(gtk4::Orientation::Horizontal, -1);
            menu_w = vnat_w.max(vmin_w);
        }
        let (min_h, nat_h, _, _) = self.menu.measure(gtk4::Orientation::Vertical, -1);
        let menu_h = nat_h.max(min_h).max(36);
        let (margin_start, margin_top) =
            clamp_transcript_menu_position(x, y, h, menu_w, menu_h, pane_w, pane_h);
        self.menu.set_margin_start(margin_start);
        self.menu.set_margin_top(margin_top);
    }
    fn place_from_buffer(&self) {
        if self.locked() || self.programmatic.get() {
            return;
        }
        let b = self.view.buffer();
        let caret = b.iter_at_mark(&b.get_insert()).offset() as usize;
        let anchor = b.iter_at_mark(&b.selection_bound()).offset() as usize;
        let projection = self.displayed.borrow();
        let visual = if caret == anchor {
            projection.inside(caret).map_or(caret, |cut| {
                if self.last_visual.get() <= cut.shown.start {
                    cut.shown.end
                } else {
                    cut.shown.start
                }
            })
        } else {
            caret
        };
        if visual != caret {
            self.programmatic.set(true);
            b.place_cursor(&b.iter_at_offset(visual as i32));
            self.programmatic.set(false);
        }
        self.last_visual.set(visual);
        let (caret, anchor) = (projection.logical(caret), projection.logical(anchor));
        drop(projection);
        let s = self.snapshot();
        let mut n = self.cursor.borrow_mut();
        if self.view.has_focus() {
            n.focused = true;
        }
        n.anchor = anchor;
        let at = n.place(&s, caret, true);
        drop(n);
        self.playhead.set(Some(at));
        self.audio.set_playing(false, at);
        (self.seek)(at);
        self.show_menu();
    }
    /// Where a click lands. To the right of a line, its last position.
    fn iter_at(&self, x: i32, y: i32) -> gtk4::TextIter {
        self.view.iter_at_location(x, y).unwrap_or_else(|| {
            let mut end = self.view.iter_at_location(0, y).unwrap_or_else(|| self.view.buffer().end_iter());
            if !self.view.starts_display_line(&end) || !end.ends_line() {
                self.view.forward_display_line_end(&mut end);
            }
            end
        })
    }
    fn move_to(&self, to: usize, extend: bool) {
        let b = self.view.buffer();
        let iter = b.iter_at_offset(self.displayed.borrow().visual(to) as i32);
        let was = self.programmatic.replace(true);
        if extend {
            b.move_mark(&b.get_insert(), &iter);
        } else {
            b.place_cursor(&iter);
        }
        self.programmatic.set(was);
        self.place_from_buffer();
        self.view.scroll_mark_onscreen(&b.get_insert());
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
    /// The sound says where the silences are. Look once per recording, off the interface thread.
    fn find_silences(self: &Rc<Self>) {
        let doc = self.doc.borrow().clone();
        let mut spoken = vec![doc.project.id.clone()];
        spoken.extend(doc.transcripts.iter().filter(|t| !t.words.is_empty()).map(|t| t.asset_id.clone()));
        if self.listened.replace(spoken.clone()) == spoken {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(openscreen_app::local_stt::voices(
                &openscreen_app::settings_store::default_app_config_dir(),
                &doc,
            ));
        });
        let weak = Rc::downgrade(self);
        glib::timeout_add_local(Duration::from_millis(80), move || {
            let Some(p) = weak.upgrade().filter(|p| p.doc.borrow().project.id == spoken[0]) else {
                return glib::ControlFlow::Break;
            };
            // A take only fits the text it started in.
            if p.locked() {
                return glib::ControlFlow::Continue;
            }
            match rx.try_recv() {
                Ok(found) => {
                    let mut doc = p.doc.borrow_mut();
                    let moved = openscreen_core::stt::learn(&mut doc, found);
                    drop(doc);
                    if moved {
                        p.commit();
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => return glib::ControlFlow::Continue,
                Err(_) => {}
            }
            glib::ControlFlow::Break
        });
    }
    fn schedule_holds(self: &Rc<Self>) {
        self.find_silences();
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
        self.follow_time();
        let sheet = self.snapshot();
        let (res, changed, at, status) = {
            let mut d = self.doc.borrow_mut();
            let mut n = self.cursor.borrow_mut();
            let mut h = self.history.borrow_mut();
            let locale = self.catalog.borrow();
            let mut tx = Session::new(&mut d, &mut n, &locale.locale);
            tx.timeline_sec = self.playhead.get().unwrap_or_else(|| sheet.at(tx.narration.caret));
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
                    self.playhead.set(Some(at));
                    self.commit();
                    (self.seek)(at);
                }
                self.message(&status);
            }
        }
    }
    fn action(self: &Rc<Self>, a: Action) {
        let keep_open = matches!(a, Action::Cut);
        self.edit(|tx, s| {
            if matches!(a, Action::Cut) {
                if tx.narration.selection().is_empty() {
                    return Ok(());
                }
                tx.narration_erase(true, true)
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
        self.edit(|tx, _| tx.write_script(text));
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
            let in_mic = inside(p.mic.upcast_ref::<gtk4::Widget>());
            if should_dismiss_menu_on_click(in_view, in_menu) && !in_mic {
                p.cursor.borrow_mut().blur();
                p.menu.set_visible(false);
            }
        });
        win.add_controller(outside);
    }
    fn marker(&self, x: f64, y: f64) -> Option<Marker> {
        self.markers
            .borrow()
            .iter()
            .find(|m| (x - m.x).abs() <= CUT_RADIUS + 1.5 && (y - m.y).abs() <= CUT_RADIUS + 2.0)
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
        gesture.connect_pressed(move |g, presses, x, y| {
            if let Some(p) = weak.upgrade() {
                if let Some(m) = p.marker(x, y) {
                    g.set_state(gtk4::EventSequenceState::Claimed);
                    p.action(m.action);
                } else if x < f64::from(p.view.left_margin()) {
                    g.set_state(gtk4::EventSequenceState::Claimed);
                } else {
                    p.cursor.borrow_mut().menu_dismissed = false;
                    p.menu.set_visible(false);
                    if presses == 2 && !p.locked() {
                        g.set_state(gtk4::EventSequenceState::Claimed);
                        let (x, y) = p.view.window_to_buffer_coords(gtk4::TextWindowType::Widget, x as i32, y as i32);
                        let at = p.displayed.borrow().logical(p.iter_at(x, y).offset() as usize);
                        let unit = p.snapshot().unit(at);
                        p.move_to(unit.start, false);
                        p.move_to(unit.end, true);
                    }
                }
            }
        });
        let weak = Rc::downgrade(self);
        gesture.connect_released(move |g, _, x, _| {
            if let Some(p) = weak.upgrade() {
                if x >= f64::from(p.view.left_margin()) && g.current_button() == 1 {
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

        // Only cut markers intercept text clicks.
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
                        p.view.left_margin(),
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
        // (clicking a selection action keeps focus in `view` and keeps the menu open).
        let focus_ctrl = gtk4::EventControllerFocus::new();
        {
            let weak = Rc::downgrade(self);
            focus_ctrl.connect_enter(move |_| {
                if let Some(p) = weak.upgrade() {
                    p.cursor.borrow_mut().focused = true;
                    p.follow_time();
                    p.ink.queue_draw();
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
                        p.ink.queue_draw();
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
        key.connect_key_pressed(move |_, k, _, mods| {
            use gdk::Key;
            use glib::Propagation::{Proceed, Stop};
            let Some(p) = weak.upgrade() else {
                return Proceed;
            };
            let ctrl = mods.contains(gdk::ModifierType::CONTROL_MASK);
            let shift = mods.contains(gdk::ModifierType::SHIFT_MASK);
            match k {
                // The app delegates undo to focused text inputs. Our buffer is a
                // projection, so undo the document command, never the displayed text.
                Key::z | Key::Z | Key::y | Key::Y if ctrl && !p.locked() => {
                    let changed = {
                        let mut doc = p.doc.borrow_mut();
                        let mut history = p.history.borrow_mut();
                        if shift || matches!(k, Key::y | Key::Y) {
                            history.redo(&mut doc)
                        } else {
                            history.undo(&mut doc)
                        }
                    };
                    if changed.is_some() {
                        let sheet = Sheet::new(&p.doc.borrow());
                        let at = p.playhead.get().unwrap_or_default();
                        p.cursor.borrow_mut().after_history();
                        p.cursor.borrow_mut().place(&sheet, sheet.at_time(at), false);
                        p.commit();
                    }
                }
                Key::Return | Key::KP_Enter if ctrl && !p.locked() => review::open(&p),
                Key::Return | Key::KP_Enter => p.type_text("\n"),
                Key::Left | Key::KP_Left | Key::Right | Key::KP_Right if ctrl && !p.locked() => {
                    let back = matches!(k, Key::Left | Key::KP_Left);
                    let (caret, r) = {
                        let n = p.cursor.borrow();
                        (n.caret, n.selection())
                    };
                    let to = match (shift || r.is_empty(), back) {
                        (true, _) => p.snapshot().jump(caret, back),
                        (_, true) => r.start,
                        (_, false) => r.end,
                    };
                    p.move_to(to, shift);
                }
                Key::BackSpace | Key::Delete | Key::KP_Delete => p.edit(|tx, sheet| {
                    let back = k == Key::BackSpace;
                    if ctrl && tx.narration.selection().is_empty() {
                        let word = sheet.word_deletion(tx.narration.caret, back);
                        if word.is_empty() {
                            return Ok(());
                        }
                        tx.narration.anchor = word.start;
                        tx.narration.caret = word.end;
                    }
                    tx.erase_script(back)
                }),
                Key::Insert if !ctrl && p.cursor.borrow().mode == Mode::Insert => {
                    p.cursor.borrow_mut().switch(Mode::Overtype);
                    p.message("");
                    p.ink.queue_draw();
                }
                Key::Insert if !ctrl => writing::insert_clip(&p),
                Key::i | Key::I if ctrl => writing::insert_clip(&p),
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
                Key::x | Key::X | Key::c | Key::C if ctrl => {
                    let r = p.cursor.borrow().selection();
                    if !r.is_empty() {
                        p.view.clipboard().set_text(&p.snapshot().copied(r));
                        if matches!(k, Key::x | Key::X) {
                            p.edit(|tx, _| tx.erase_script(true));
                        }
                    }
                }
                Key::space if ctrl && !p.locked() => {
                    let (heard, playing) = p.audio.read_heard_state();
                    p.audio.set_playing(!playing, if playing { heard } else { p.playhead.get().unwrap_or(heard) });
                }
                Key::Escape if p.transcribing() => transcribe::cancel(&p),
                Key::Escape if p.menu.is_visible() => {
                    p.cursor.borrow_mut().menu_dismissed = true;
                    p.menu.set_visible(false);
                }
                Key::Escape => {
                    if p.cursor.borrow().mode == Mode::Insert {
                        p.message("");
                    }
                    p.cursor.borrow_mut().blur();
                    if let Some(root) = p.view.root() {
                        root.set_focus(gtk4::Widget::NONE);
                    }
                    p.ink.queue_draw();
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
    use super::{changed_span, clamp_transcript_menu_position, Editor, Mode, Sheet};
    use openscreen_core::document::{create_empty_document, AxcutClip, RegionOrigin};

    #[test]
    fn transcript_menu_position_clamps_within_pane_width_and_flips_vertically() {
        // Right-clicking near the right edge of a 360px Transcript pane with a 250px
        // `[Insert clip | Delete inserted clip]` menu must clamp strictly inside [6 .. 354].
        let (mx, my) = clamp_transcript_menu_position(335, 120, 22, 250, 38, 360, 520);
        assert_eq!(mx, 104);
        assert!(mx + 250 <= 360 - 6);
        assert_eq!(my, 147);

        // Right-clicking near the left edge respects the left gutter padding.
        let (lx, _) = clamp_transcript_menu_position(8, 80, 20, 220, 38, 360, 520);
        assert_eq!(lx, 6);

        // Clicking in the middle positions near caret minus offset.
        let (cx, _) = clamp_transcript_menu_position(90, 80, 20, 140, 38, 360, 520);
        assert_eq!(cx, 78);

        // Menu wider than pane never yields negative margin_start.
        let (wx, _) = clamp_transcript_menu_position(200, 80, 20, 300, 38, 260, 520);
        assert_eq!(wx, 6);

        // Near bottom edge flips above the caret line without going negative.
        let (_, by) = clamp_transcript_menu_position(120, 490, 22, 200, 40, 360, 520);
        assert_eq!(by, 445);
        assert!(by + 40 <= 520 - 6);
    }

    #[test]
    fn placement_always_defaults_to_overtype() {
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
            sound: None,
        });
        let sheet = Sheet::new(&doc);
        let end = sheet.text.len();
        let writing = sheet.writing_text();
        assert_eq!(writing.chars().count(), end);
        // Lines wrap between the seconds of a silence, never inside one.
        assert_eq!(writing.chars().filter(|c| *c == ' ').count(), sheet.pieces.len());
        assert!(writing.chars().all(|c| c == ' ' || c == '\u{a0}'));
        let start = sheet.pieces.last().unwrap().range.start;
        let mut editor: Editor = Editor::default();
        assert_eq!(editor.place(&sheet, start, false), 3.0);
        assert_eq!(editor.mode, Mode::Overtype);
        assert_eq!(editor.place(&sheet, end, false), 4.0);
        assert_eq!(editor.mode, Mode::Overtype);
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
