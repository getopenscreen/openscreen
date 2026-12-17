//! `TranscriptPane` backed directly by `openscreen_app::transcript_ops`:
//! - Main / Voiceover lane selector (`has_voiceover_lane`)
//! - Word-by-word Pango editor with active playhead cue highlight (`active_cue_word_id`)
//! - Inline edit (`set_word_text`) & revert (`revert_word_text`)
//! - Click-to-seek, cut/restore toggle (`toggle_trim_for_word`)
//! - One-click `Cut Fillers` (`cut_fillers`) & `Cut Silences` (`cut_silences`)
//! - Whisper STT transcription (`ensure_whisper_server_running` + `TcpWhisperTransport`).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;

use gtk4::prelude::*;
use openscreen_app::lucide_data::VectorIcon;
use openscreen_app::transcript_ops::{
    active_cue_word_id, build_transcript_words, cut_fillers, cut_silences,
    ensure_whisper_server_running, has_voiceover_lane, revert_word_text, set_word_text,
    toggle_trim_for_word, TranscriptWordItem as AppWordItem,
};
use openscreen_core::commands::CommandHistory;
use openscreen_core::document::{AxcutDocument, AxcutTranscript};

use crate::i18n::{configure_widget_pango_locale, LocaleCatalog};
use crate::icons::lucide_image;
use crate::stt_client::{default_whisper_transport, transcribe_wav_to_axcut};

pub struct TranscriptPaneWidget {
    pub root: gtk4::Box,
    pub content_stack: gtk4::Stack,
    pub lane_dropdown: gtk4::DropDown,
    pub preview_label: gtk4::Label,
    pub stt_status_label: gtk4::Label,
    pub transcribe_btn: gtk4::Button,
    pub cut_fillers_btn: gtk4::Button,
    pub cut_silences_btn: gtk4::Button,
    pub words_flow: gtk4::FlowBox,
    pub edit_entry: gtk4::Entry,
    pub selected_word: Rc<RefCell<Option<AppWordItem>>>,
    pub active_lane: Rc<RefCell<String>>,
    pub playhead_sec: Rc<RefCell<f64>>,
}

impl TranscriptPaneWidget {
    pub fn new(
        doc: Rc<RefCell<AxcutDocument>>,
        _history: Rc<RefCell<CommandHistory>>,
        catalog: Rc<RefCell<LocaleCatalog>>,
        config_dir: PathBuf,
        on_seek: Rc<dyn Fn(f64)>,
        on_doc_changed: Rc<dyn Fn()>,
    ) -> Self {
        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
        root.set_vexpand(true);

        // Header matching 15_inspector_transcript.png: [FileText] Transcript | [Captions] Captions | [?] [>]
        let top_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        top_row.append(&lucide_image(
            VectorIcon::FileText,
            15,
            "#8b95a3",
            "text-x-generic-symbolic",
        ));
        let title = gtk4::Label::new(Some("Transcript"));
        title.add_css_class("heading");
        title.set_xalign(0.0);
        title.set_hexpand(true);
        top_row.append(&title);

        let captions_pill = gtk4::Box::new(gtk4::Orientation::Horizontal, 5);
        captions_pill.add_css_class("openscreen-seg-btn");
        captions_pill.append(&lucide_image(
            VectorIcon::Captions,
            14,
            "#cbd5e1",
            "media-view-subtitles-symbolic",
        ));
        captions_pill.append(&gtk4::Label::new(Some("Captions")));
        top_row.append(&captions_pill);
        top_row.append(&lucide_image(
            VectorIcon::HelpCircle,
            15,
            "#64748b",
            "help-about-symbolic",
        ));
        top_row.append(&lucide_image(
            VectorIcon::ChevronRight,
            15,
            "#64748b",
            "go-next-symbolic",
        ));
        root.append(&top_row);
        root.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

        let content_stack = gtk4::Stack::new();
        content_stack.set_vexpand(true);
        content_stack.set_hexpand(true);

        // Empty state matching 15_inspector_transcript.png
        let empty_box = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
        empty_box.set_valign(gtk4::Align::Center);
        empty_box.set_halign(gtk4::Align::Center);
        empty_box.set_margin_top(24);
        empty_box.set_margin_bottom(20);
        empty_box.set_margin_start(12);
        empty_box.set_margin_end(12);
        empty_box.append(&lucide_image(
            VectorIcon::FileText,
            24,
            "#64748b",
            "text-x-generic-symbolic",
        ));
        let empty_title = gtk4::Label::new(Some("No transcript yet"));
        empty_title.add_css_class("heading");
        let empty_sub = gtk4::Label::new(Some(
            "Transcribe uses local Whisper — runs on your computer, no data leaves the device.",
        ));
        empty_sub.add_css_class("caption");
        empty_sub.add_css_class("openscreen-muted");
        empty_sub.set_wrap(true);
        empty_sub.set_justify(gtk4::Justification::Center);
        let transcribe_btn = gtk4::Button::with_label("Transcribe now");
        transcribe_btn.add_css_class("openscreen-export-btn");
        transcribe_btn.set_halign(gtk4::Align::Center);
        transcribe_btn.set_tooltip_text(Some("Transcribe primary media via whisper-stt-server"));
        empty_box.append(&empty_title);
        empty_box.append(&empty_sub);
        empty_box.append(&transcribe_btn);
        content_stack.add_named(&empty_box, Some("empty"));

        // Filled transcript editor box
        let filled_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        let tools_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        let cut_fillers_btn = gtk4::Button::with_label("Cut fillers");
        cut_fillers_btn.add_css_class("flat");
        let cut_silences_btn = gtk4::Button::with_label("Cut silences");
        cut_silences_btn.add_css_class("flat");
        let lane_dropdown = gtk4::DropDown::from_strings(&["Main", "Voiceover"]);
        lane_dropdown.set_visible(has_voiceover_lane(&doc.borrow()));
        tools_row.append(&cut_fillers_btn);
        tools_row.append(&cut_silences_btn);
        tools_row.append(&lane_dropdown);
        filled_box.append(&tools_row);

        let stt_status_label = gtk4::Label::new(None);
        stt_status_label.add_css_class("caption");
        stt_status_label.add_css_class("openscreen-muted");
        stt_status_label.set_xalign(0.0);
        stt_status_label.set_wrap(true);
        filled_box.append(&stt_status_label);

        let preview_label = gtk4::Label::new(None);
        preview_label.set_wrap(true);
        preview_label.set_xalign(0.0);
        preview_label.set_selectable(true);
        configure_widget_pango_locale(&preview_label, &catalog.borrow());
        filled_box.append(&preview_label);

        let scroller = gtk4::ScrolledWindow::new();
        scroller.set_vexpand(true);
        let words_flow = gtk4::FlowBox::new();
        words_flow.set_selection_mode(gtk4::SelectionMode::Single);
        words_flow.set_max_children_per_line(8);
        words_flow.set_row_spacing(4);
        words_flow.set_column_spacing(4);
        scroller.set_child(Some(&words_flow));
        filled_box.append(&scroller);

        // Word edit + revert + cut bar
        let edit_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        let edit_entry = gtk4::Entry::new();
        edit_entry.set_placeholder_text(Some("Edit selected word…"));
        edit_entry.set_hexpand(true);
        let apply_btn = gtk4::Button::with_label("Apply");
        let revert_btn = gtk4::Button::with_label("Revert");
        let cut_btn = gtk4::Button::with_label("Cut");
        edit_row.append(&edit_entry);
        edit_row.append(&apply_btn);
        edit_row.append(&revert_btn);
        edit_row.append(&cut_btn);
        filled_box.append(&edit_row);

        content_stack.add_named(&filled_box, Some("filled"));
        root.append(&content_stack);

        let selected_word: Rc<RefCell<Option<AppWordItem>>> = Rc::new(RefCell::new(None));
        let active_lane = Rc::new(RefCell::new("main".to_string()));
        let playhead_sec = Rc::new(RefCell::new(0.0_f64));

        let pane = Self {
            root,
            content_stack,
            lane_dropdown,
            preview_label,
            stt_status_label,
            transcribe_btn,
            cut_fillers_btn,
            cut_silences_btn,
            words_flow,
            edit_entry: edit_entry.clone(),
            selected_word: Rc::clone(&selected_word),
            active_lane: Rc::clone(&active_lane),
            playhead_sec: Rc::clone(&playhead_sec),
        };

        // Lane switcher
        {
            let doc_ref = Rc::clone(&doc);
            let cat_ref = Rc::clone(&catalog);
            let sel_ref = Rc::clone(&selected_word);
            let lane_ref = Rc::clone(&active_lane);
            let ph_ref = Rc::clone(&playhead_sec);
            let entry_ref = pane.edit_entry.clone();
            let flow_ref = pane.words_flow.clone();
            let preview_ref = pane.preview_label.clone();
            let seek_cb = Rc::clone(&on_seek);
            pane.lane_dropdown.connect_selected_notify(move |dd| {
                *lane_ref.borrow_mut() = if dd.selected() == 1 {
                    "voiceover".to_string()
                } else {
                    "main".to_string()
                };
                rebuild_word_widgets(
                    &flow_ref,
                    &preview_ref,
                    &doc_ref,
                    &cat_ref.borrow(),
                    &lane_ref.borrow(),
                    *ph_ref.borrow(),
                    &sel_ref,
                    &entry_ref,
                    &seek_cb,
                );
            });
        }

        // One-click Cut Fillers (`openscreen_app::transcript_ops::cut_fillers`)
        {
            let doc_ref = Rc::clone(&doc);
            let st_ref = pane.stt_status_label.clone();
            let changed_cb = Rc::clone(&on_doc_changed);
            pane.cut_fillers_btn.connect_clicked(move |_| {
                let n = cut_fillers(&mut doc_ref.borrow_mut());
                st_ref.set_text(&format!("Cut {n} filler word(s)."));
                if n > 0 {
                    changed_cb();
                }
            });
        }

        // One-click Cut Silences (`openscreen_app::transcript_ops::cut_silences`)
        {
            let doc_ref = Rc::clone(&doc);
            let st_ref = pane.stt_status_label.clone();
            let changed_cb = Rc::clone(&on_doc_changed);
            pane.cut_silences_btn.connect_clicked(move |_| {
                let n = cut_silences(&mut doc_ref.borrow_mut(), 0.75);
                st_ref.set_text(&format!("Cut {n} silence span(s) (>= 0.75s)."));
                if n > 0 {
                    changed_cb();
                }
            });
        }

        // Whisper STT transcription via `ensure_whisper_server_running` + `TcpWhisperTransport`
        {
            let doc_ref = Rc::clone(&doc);
            let cat_ref = Rc::clone(&catalog);
            let sel_ref = Rc::clone(&selected_word);
            let lane_ref = Rc::clone(&active_lane);
            let ph_ref = Rc::clone(&playhead_sec);
            let entry_ref = pane.edit_entry.clone();
            let flow_ref = pane.words_flow.clone();
            let preview_ref = pane.preview_label.clone();
            let st_ref = pane.stt_status_label.clone();
            let btn_ref = pane.transcribe_btn.clone();
            let seek_cb = Rc::clone(&on_seek);
            let changed_cb = Rc::clone(&on_doc_changed);
            let models_dir = config_dir.join("models");

            pane.transcribe_btn.connect_clicked(move |_| {
                let (asset_id, media_path, duration_sec, vocab) = {
                    let d = doc_ref.borrow();
                    let Some(asset) = d.assets.first() else {
                        st_ref.set_text("No media asset in project to transcribe.");
                        return;
                    };
                    (
                        asset.id.clone(),
                        asset.original_path.clone(),
                        asset.duration_sec,
                        d.project.vocabulary.clone(),
                    )
                };
                let wav_bytes = std::fs::read(&media_path).unwrap_or_default();
                let lang = cat_ref.borrow().locale.clone();
                btn_ref.set_sensitive(false);
                st_ref.set_text("Starting whisper-stt-server…");

                let m_dir = models_dir.clone();
                let (tx, rx) = mpsc::channel::<anyhow::Result<AxcutTranscript>>();
                std::thread::spawn(move || {
                    let mut managed_whisper = None;
                    let _ = ensure_whisper_server_running(&m_dir, &mut managed_whisper);
                    let transport = default_whisper_transport();
                    let res = transcribe_wav_to_axcut(
                        &transport,
                        &asset_id,
                        &wav_bytes,
                        &media_path,
                        Some(&lang),
                        vocab.as_deref(),
                        duration_sec,
                    );
                    let _ = tx.send(res);
                });

                let doc_poll = Rc::clone(&doc_ref);
                let cat_poll = Rc::clone(&cat_ref);
                let sel_poll = Rc::clone(&sel_ref);
                let lane_poll = Rc::clone(&lane_ref);
                let ph_poll = Rc::clone(&ph_ref);
                let entry_poll = entry_ref.clone();
                let flow_poll = flow_ref.clone();
                let preview_poll = preview_ref.clone();
                let st_poll = st_ref.clone();
                let btn_poll = btn_ref.clone();
                let seek_poll = Rc::clone(&seek_cb);
                let changed_poll = Rc::clone(&changed_cb);

                gtk4::glib::timeout_add_local(Duration::from_millis(50), move || {
                    match rx.try_recv() {
                        Ok(Ok(transcript)) => {
                            let count = transcript.words.len();
                            doc_poll.borrow_mut().transcript = Some(transcript);
                            rebuild_word_widgets(
                                &flow_poll,
                                &preview_poll,
                                &doc_poll,
                                &cat_poll.borrow(),
                                &lane_poll.borrow(),
                                *ph_poll.borrow(),
                                &sel_poll,
                                &entry_poll,
                                &seek_poll,
                            );
                            st_poll.set_text(&format!("Transcribed {count} words via Whisper + VAD."));
                            changed_poll();
                            btn_poll.set_sensitive(true);
                            gtk4::glib::ControlFlow::Break
                        }
                        Ok(Err(err)) => {
                            st_poll.set_text(&format!("Whisper STT unavailable: {err}"));
                            btn_poll.set_sensitive(true);
                            gtk4::glib::ControlFlow::Break
                        }
                        Err(mpsc::TryRecvError::Empty) => gtk4::glib::ControlFlow::Continue,
                        Err(mpsc::TryRecvError::Disconnected) => {
                            btn_poll.set_sensitive(true);
                            gtk4::glib::ControlFlow::Break
                        }
                    }
                });
            });
        }

        // Apply inline word edit (`openscreen_app::transcript_ops::set_word_text`)
        {
            let doc_ref = Rc::clone(&doc);
            let sel_ref = Rc::clone(&selected_word);
            let entry_ref = edit_entry.clone();
            let changed_cb = Rc::clone(&on_doc_changed);
            apply_btn.connect_clicked(move |_| {
                let Some(word) = sel_ref.borrow().clone() else {
                    return;
                };
                let text = entry_ref.text().to_string();
                if set_word_text(&mut doc_ref.borrow_mut(), &word.asset_id, &word.word_id, &text) {
                    changed_cb();
                }
            });
        }

        // Revert edited word (`openscreen_app::transcript_ops::revert_word_text`)
        {
            let doc_ref = Rc::clone(&doc);
            let sel_ref = Rc::clone(&selected_word);
            let changed_cb = Rc::clone(&on_doc_changed);
            revert_btn.connect_clicked(move |_| {
                let Some(word) = sel_ref.borrow().clone() else {
                    return;
                };
                if revert_word_text(&mut doc_ref.borrow_mut(), &word.asset_id, &word.word_id) {
                    changed_cb();
                }
            });
        }

        // Cut / Restore word (`openscreen_app::transcript_ops::toggle_trim_for_word`)
        {
            let doc_ref = Rc::clone(&doc);
            let sel_ref = Rc::clone(&selected_word);
            let changed_cb = Rc::clone(&on_doc_changed);
            cut_btn.connect_clicked(move |_| {
                let Some(word) = sel_ref.borrow().clone() else {
                    return;
                };
                if toggle_trim_for_word(&mut doc_ref.borrow_mut(), &word) {
                    changed_cb();
                }
            });
        }

        pane.refresh(&doc, &catalog.borrow(), &on_seek);
        pane
    }

    pub fn set_playhead_sec(&self, sec: f64) {
        *self.playhead_sec.borrow_mut() = sec;
    }

    pub fn refresh(
        &self,
        doc: &Rc<RefCell<AxcutDocument>>,
        catalog: &LocaleCatalog,
        on_seek: &Rc<dyn Fn(f64)>,
    ) {
        self.lane_dropdown
            .set_visible(has_voiceover_lane(&doc.borrow()));
        let words = build_transcript_words(&doc.borrow(), &self.active_lane.borrow());
        self.content_stack
            .set_visible_child_name(if words.is_empty() { "empty" } else { "filled" });
        rebuild_word_widgets(
            &self.words_flow,
            &self.preview_label,
            doc,
            catalog,
            &self.active_lane.borrow(),
            *self.playhead_sec.borrow(),
            &self.selected_word,
            &self.edit_entry,
            on_seek,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn rebuild_word_widgets(
    flow: &gtk4::FlowBox,
    preview_label: &gtk4::Label,
    doc: &Rc<RefCell<AxcutDocument>>,
    catalog: &LocaleCatalog,
    lane: &str,
    playhead_sec: f64,
    selected_word: &Rc<RefCell<Option<AppWordItem>>>,
    edit_entry: &gtk4::Entry,
    on_seek: &Rc<dyn Fn(f64)>,
) {
    while let Some(child) = flow.first_child() {
        flow.remove(&child);
    }
    let mut words = build_transcript_words(&doc.borrow(), lane);
    if words.is_empty() && lane == "main" {
        let d = doc.borrow();
        if let Some(tr) = &d.transcript {
            for w in &tr.words {
                let mid = (w.start_sec + w.end_sec) * 0.5;
                let trimmed = d
                    .timeline
                    .trim_ranges
                    .iter()
                    .any(|r| mid >= r.start_sec && mid <= r.end_sec);
                words.push(AppWordItem {
                    word_id: w.id.clone(),
                    segment_id: w.segment_id.clone(),
                    asset_id: tr.asset_id.clone(),
                    clip_id: None,
                    text: w.text.clone(),
                    start_sec: w.start_sec,
                    end_sec: w.end_sec,
                    timeline_start_sec: w.start_sec,
                    timeline_end_sec: w.end_sec,
                    trimmed,
                    edited: w.original_text.as_deref().is_some_and(|o| o != w.text),
                    is_filler: false,
                    is_synth: false,
                });
            }
        }
    }
    let active_id = active_cue_word_id(&words, playhead_sec).map(str::to_string);

    let mut markup = String::new();
    for (idx, w) in words.iter().enumerate() {
        if idx > 0 {
            markup.push(' ');
        }
        let esc = gtk4::glib::markup_escape_text(&w.text);
        if w.trimmed {
            markup.push_str("<span strikethrough=\"true\" alpha=\"45%\">");
            markup.push_str(&esc);
            markup.push_str("</span>");
        } else if active_id.as_deref() == Some(w.word_id.as_str()) {
            markup.push_str("<span weight=\"bold\" foreground=\"#10b981\">");
            markup.push_str(&esc);
            markup.push_str("</span>");
        } else if w.edited {
            markup.push_str("<span underline=\"single\" foreground=\"#34d399\">");
            markup.push_str(&esc);
            markup.push_str("</span>");
        } else {
            markup.push_str(&esc);
        }
    }
    preview_label.set_markup(&markup);
    configure_widget_pango_locale(preview_label, catalog);

    for w in words {
        let btn = gtk4::Button::with_label(&w.text);
        if w.trimmed {
            btn.add_css_class("destructive-action");
        } else if w.edited || active_id.as_deref() == Some(w.word_id.as_str()) {
            btn.add_css_class("suggested-action");
        }
        let word_clone = w.clone();
        let sel_ref = Rc::clone(selected_word);
        let entry_ref = edit_entry.clone();
        let seek_cb = Rc::clone(on_seek);
        btn.connect_clicked(move |_| {
            let start = word_clone.start_sec;
            entry_ref.set_text(&word_clone.text);
            *sel_ref.borrow_mut() = Some(word_clone.clone());
            seek_cb(start);
        });
        flow.insert(&btn, -1);
    }
}
