//! `FloatingInspector` with 6 facets (`Effects`, `Layout`, `Audio`, `Cursor`,
//! `Transcript`, `Captions`) + dynamic `Selection` pane when a timeline pill or overlay is active.

use std::cell::RefCell;
use std::rc::Rc;

use gtk4::prelude::*;

use crate::i18n::LocaleCatalog;
use crate::ui_state::{InspectorFacet, TimelineSelection};
use crate::widgets::transcript::TranscriptPaneWidget;

pub struct FloatingInspectorWidget {
    pub root: gtk4::Box,
    pub body_box: gtk4::Box,
    pub stack: gtk4::Stack,
    pub selection_label: gtk4::Label,
    pub transcript_pane: TranscriptPaneWidget,
    pub facet_buttons: Vec<(InspectorFacet, gtk4::ToggleButton)>,
    pub active_facet: Rc<RefCell<InspectorFacet>>,
}

impl FloatingInspectorWidget {
    pub fn new(
        catalog: &LocaleCatalog,
        transcript_pane: TranscriptPaneWidget,
        on_facet_selected: Rc<dyn Fn(InspectorFacet)>,
        on_clear_selection: Rc<dyn Fn()>,
    ) -> Self {
        let root = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        root.add_css_class("openscreen-panel");
        root.set_width_request(368);

        let body_box = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        body_box.set_hexpand(true);
        body_box.set_margin_top(12);
        body_box.set_margin_bottom(12);
        body_box.set_margin_start(12);
        body_box.set_margin_end(12);

        let stack = gtk4::Stack::new();
        stack.set_vexpand(true);
        stack.set_hexpand(true);

        // Facet 1: Composition / Effects
        let effects_page = build_effects_page(catalog);
        stack.add_named(&effects_page, Some(InspectorFacet::Effects.id()));

        // Facet 2: Camera Layout
        let layout_page = build_layout_page(catalog);
        stack.add_named(&layout_page, Some(InspectorFacet::Layout.id()));

        // Facet 3: Audio
        let audio_page = build_audio_page(catalog);
        stack.add_named(&audio_page, Some(InspectorFacet::Audio.id()));

        // Facet 4: Cursor
        let cursor_page = build_cursor_page(catalog);
        stack.add_named(&cursor_page, Some(InspectorFacet::Cursor.id()));

        // Facet 5: Transcript
        stack.add_named(&transcript_pane.root, Some(InspectorFacet::Transcript.id()));

        // Facet 6: Captions
        let captions_page = build_captions_page(catalog);
        stack.add_named(&captions_page, Some(InspectorFacet::Captions.id()));

        // Dynamic Selection Pane
        let selection_box = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
        let sel_header = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let selection_label = gtk4::Label::new(Some("Selection"));
        selection_label.add_css_class("heading");
        selection_label.set_hexpand(true);
        selection_label.set_xalign(0.0);
        let close_sel_btn = gtk4::Button::from_icon_name("window-close-symbolic");
        {
            let cb = Rc::clone(&on_clear_selection);
            close_sel_btn.connect_clicked(move |_| cb());
        }
        sel_header.append(&selection_label);
        sel_header.append(&close_sel_btn);
        selection_box.append(&sel_header);
        selection_box.append(&gtk4::Label::new(Some(
            "Adjust selected region timing, focus, or annotation properties.",
        )));
        stack.add_named(&selection_box, Some("selection"));

        stack.set_visible_child_name(InspectorFacet::Effects.id());
        body_box.append(&stack);

        // Right-edge 6-facet vertical rail
        let rail = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        rail.add_css_class("openscreen-rail");
        let active_facet = Rc::new(RefCell::new(InspectorFacet::Effects));
        let mut facet_buttons = Vec::new();
        let mut first_btn: Option<gtk4::ToggleButton> = None;

        for facet in InspectorFacet::ALL {
            let btn = gtk4::ToggleButton::new();
            btn.set_icon_name(facet.icon_name());
            btn.set_tooltip_text(Some(&catalog.t(facet.title_key())));
            if let Some(first) = &first_btn {
                btn.set_group(Some(first));
            } else {
                btn.set_active(true);
                first_btn = Some(btn.clone());
            }
            {
                let stack_ref = stack.clone();
                let af_ref = Rc::clone(&active_facet);
                let cb = Rc::clone(&on_facet_selected);
                btn.connect_toggled(move |b| {
                    if b.is_active() {
                        *af_ref.borrow_mut() = facet;
                        stack_ref.set_visible_child_name(facet.id());
                        cb(facet);
                    }
                });
            }
            rail.append(&btn);
            facet_buttons.push((facet, btn));
        }

        root.append(&body_box);
        root.append(&rail);

        Self {
            root,
            body_box,
            stack,
            selection_label,
            transcript_pane,
            facet_buttons,
            active_facet,
        }
    }

    pub fn show_selection(&self, selection: Option<&TimelineSelection>) {
        if let Some(sel) = selection {
            self.selection_label.set_text(&format!("{sel:?}"));
            self.stack.set_visible_child_name("selection");
        } else {
            let facet = *self.active_facet.borrow();
            self.stack.set_visible_child_name(facet.id());
        }
    }
}

fn build_effects_page(catalog: &LocaleCatalog) -> gtk4::Box {
    let page = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    let heading = gtk4::Label::new(Some(&catalog.t("settings.effects.title")));
    heading.add_css_class("title-4");
    heading.set_xalign(0.0);
    page.append(&heading);

    for label in ["Padding", "Roundness", "Shadow", "Background blur"] {
        let row = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        let lbl = gtk4::Label::new(Some(label));
        lbl.set_xalign(0.0);
        let scale = gtk4::Scale::with_range(gtk4::Orientation::Horizontal, 0.0, 100.0, 1.0);
        scale.set_value(40.0);
        row.append(&lbl);
        row.append(&scale);
        page.append(&row);
    }
    page
}

fn build_layout_page(catalog: &LocaleCatalog) -> gtk4::Box {
    let page = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    let heading = gtk4::Label::new(Some(&catalog.t("settings.layout.title")));
    heading.add_css_class("title-4");
    heading.set_xalign(0.0);
    page.append(&heading);

    let preset_dd = gtk4::DropDown::from_strings(&[
        "Picture in picture",
        "Vertical stack",
        "Dual frame",
        "Fullscreen webcam",
    ]);
    page.append(&preset_dd);

    let mirror_switch = gtk4::Switch::new();
    let mirror_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let mirror_lbl = gtk4::Label::new(Some("Mirror webcam"));
    mirror_lbl.set_hexpand(true);
    mirror_lbl.set_xalign(0.0);
    mirror_row.append(&mirror_lbl);
    mirror_row.append(&mirror_switch);
    page.append(&mirror_row);
    page
}

fn build_audio_page(catalog: &LocaleCatalog) -> gtk4::Box {
    let page = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    let heading = gtk4::Label::new(Some(&catalog.t("settings.audio.title")));
    heading.add_css_class("title-4");
    heading.set_xalign(0.0);
    page.append(&heading);

    let gain = gtk4::Scale::with_range(gtk4::Orientation::Horizontal, 0.0, 200.0, 1.0);
    gain.set_value(100.0);
    page.append(&gtk4::Label::new(Some("Output level (%)")));
    page.append(&gain);
    page
}

fn build_cursor_page(catalog: &LocaleCatalog) -> gtk4::Box {
    let page = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    let heading = gtk4::Label::new(Some(&catalog.t("settings.cursor.title")));
    heading.add_css_class("title-4");
    heading.set_xalign(0.0);
    page.append(&heading);

    let size_scale = gtk4::Scale::with_range(gtk4::Orientation::Horizontal, 1.0, 8.0, 0.1);
    size_scale.set_value(3.6);
    page.append(&gtk4::Label::new(Some("Cursor size")));
    page.append(&size_scale);
    page
}

fn build_captions_page(catalog: &LocaleCatalog) -> gtk4::Box {
    let page = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    let heading = gtk4::Label::new(Some(&catalog.t("settings.captions.title")));
    heading.add_css_class("title-4");
    heading.set_xalign(0.0);
    page.append(&heading);

    let style_dd = gtk4::DropDown::from_strings(&["Classic", "Bold", "Minimal", "Light"]);
    page.append(&style_dd);
    page
}
