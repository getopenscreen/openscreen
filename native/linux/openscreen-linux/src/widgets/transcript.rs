//! `TranscriptPane`: word-by-word Pango editor with RTL/CJK direction shaping,
//! click-to-seek, cut/restore toggle, and word correction.

use std::cell::RefCell;
use std::rc::Rc;

use gtk4::prelude::*;
use openscreen_core::document::AxcutDocument;

use crate::i18n::{configure_widget_pango_locale, LocaleCatalog};
use crate::ui_state::{
    correct_transcript_word, extract_transcript_words, toggle_word_cut, transcript_to_pango_markup,
};

pub struct TranscriptPaneWidget {
    pub root: gtk4::Box,
    pub preview_label: gtk4::Label,
    pub words_flow: gtk4::FlowBox,
    pub edit_entry: gtk4::Entry,
    pub selected_word_id: Rc<RefCell<Option<String>>>,
}

impl TranscriptPaneWidget {
    pub fn new(
        doc: Rc<RefCell<AxcutDocument>>,
        catalog: Rc<RefCell<LocaleCatalog>>,
        on_seek: Rc<dyn Fn(f64)>,
        on_doc_changed: Rc<dyn Fn()>,
    ) -> Self {
        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        root.set_vexpand(true);

        let title = gtk4::Label::new(Some(&catalog.borrow().t("settings.transcript.title")));
        title.add_css_class("title-4");
        title.set_xalign(0.0);
        root.append(&title);

        let preview_label = gtk4::Label::new(None);
        preview_label.set_wrap(true);
        preview_label.set_xalign(0.0);
        preview_label.set_selectable(true);
        configure_widget_pango_locale(&preview_label, &catalog.borrow());
        root.append(&preview_label);

        let scroller = gtk4::ScrolledWindow::new();
        scroller.set_vexpand(true);
        let words_flow = gtk4::FlowBox::new();
        words_flow.set_selection_mode(gtk4::SelectionMode::Single);
        words_flow.set_max_children_per_line(8);
        words_flow.set_row_spacing(4);
        words_flow.set_column_spacing(4);
        scroller.set_child(Some(&words_flow));
        root.append(&scroller);

        // Word edit + cut bar
        let edit_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let edit_entry = gtk4::Entry::new();
        edit_entry.set_placeholder_text(Some("Edit selected word…"));
        edit_entry.set_hexpand(true);
        let apply_btn = gtk4::Button::with_label("Apply");
        let cut_btn = gtk4::Button::with_label("Cut/Restore");
        edit_row.append(&edit_entry);
        edit_row.append(&apply_btn);
        edit_row.append(&cut_btn);
        root.append(&edit_row);

        let selected_word_id: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));

        let pane = Self {
            root,
            preview_label,
            words_flow,
            edit_entry: edit_entry.clone(),
            selected_word_id: Rc::clone(&selected_word_id),
        };

        {
            let doc_ref = Rc::clone(&doc);
            let cat_ref = Rc::clone(&catalog);
            let sel_ref = Rc::clone(&selected_word_id);
            let entry_ref = edit_entry.clone();
            let flow_ref = pane.words_flow.clone();
            let preview_ref = pane.preview_label.clone();
            let seek_cb = Rc::clone(&on_seek);
            let changed_cb = Rc::clone(&on_doc_changed);

            apply_btn.connect_clicked(move |_| {
                let Some(wid) = sel_ref.borrow().clone() else {
                    return;
                };
                let text = entry_ref.text().to_string();
                let ok = correct_transcript_word(&mut doc_ref.borrow_mut(), &wid, &text);
                if ok {
                    rebuild_word_widgets(
                        &flow_ref,
                        &preview_ref,
                        &doc_ref,
                        &cat_ref.borrow(),
                        &sel_ref,
                        &entry_ref,
                        &seek_cb,
                    );
                    changed_cb();
                }
            });
        }

        {
            let doc_ref = Rc::clone(&doc);
            let cat_ref = Rc::clone(&catalog);
            let sel_ref = Rc::clone(&selected_word_id);
            let entry_ref = edit_entry.clone();
            let flow_ref = pane.words_flow.clone();
            let preview_ref = pane.preview_label.clone();
            let seek_cb = Rc::clone(&on_seek);
            let changed_cb = Rc::clone(&on_doc_changed);

            cut_btn.connect_clicked(move |_| {
                let Some(wid) = sel_ref.borrow().clone() else {
                    return;
                };
                if toggle_word_cut(&mut doc_ref.borrow_mut(), &wid) {
                    rebuild_word_widgets(
                        &flow_ref,
                        &preview_ref,
                        &doc_ref,
                        &cat_ref.borrow(),
                        &sel_ref,
                        &entry_ref,
                        &seek_cb,
                    );
                    changed_cb();
                }
            });
        }

        pane.refresh(&doc, &catalog.borrow(), &on_seek);
        pane
    }

    pub fn refresh(
        &self,
        doc: &Rc<RefCell<AxcutDocument>>,
        catalog: &LocaleCatalog,
        on_seek: &Rc<dyn Fn(f64)>,
    ) {
        rebuild_word_widgets(
            &self.words_flow,
            &self.preview_label,
            doc,
            catalog,
            &self.selected_word_id,
            &self.edit_entry,
            on_seek,
        );
    }
}

fn rebuild_word_widgets(
    flow: &gtk4::FlowBox,
    preview_label: &gtk4::Label,
    doc: &Rc<RefCell<AxcutDocument>>,
    catalog: &LocaleCatalog,
    selected_word_id: &Rc<RefCell<Option<String>>>,
    edit_entry: &gtk4::Entry,
    on_seek: &Rc<dyn Fn(f64)>,
) {
    while let Some(child) = flow.first_child() {
        flow.remove(&child);
    }
    let words = extract_transcript_words(&doc.borrow());
    let markup = transcript_to_pango_markup(&words);
    preview_label.set_markup(&markup);
    configure_widget_pango_locale(preview_label, catalog);

    for w in words {
        let btn = gtk4::Button::with_label(&w.text);
        if w.is_cut {
            btn.add_css_class("destructive-action");
        } else if w.is_corrected {
            btn.add_css_class("suggested-action");
        }
        let wid = w.id.clone();
        let wtext = w.text.clone();
        let start = w.start_sec;
        let sel_ref = Rc::clone(selected_word_id);
        let entry_ref = edit_entry.clone();
        let seek_cb = Rc::clone(on_seek);
        btn.connect_clicked(move |_| {
            *sel_ref.borrow_mut() = Some(wid.clone());
            entry_ref.set_text(&wtext);
            seek_cb(start);
        });
        flow.insert(&btn, -1);
    }
}
