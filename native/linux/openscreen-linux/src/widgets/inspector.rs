//! `FloatingInspector` matching v2.5.0 right panel + 6-icon rail:
//! 1. Composition (`Effects`): Background tabs (Image / Gradient / Color), Animation, Blur, Frame, Padding, Roundness, Shadow, Aspect Ratio
//! 2. Camera (`Layout`): Layout preset, Anchor, Size, Roundness, Mirror webcam, Background Cutout (ONNX segmentation)
//! 3. Audio (`Audio`): Output level, Mute recording, Voice Enhance, Reset audio, AND **T-002 Audio AI / TTS / HeyGen** voiceover synthesis
//! 4. Cursor (`Cursor`): Show cursor, Cursor theme (`CURSOR_THEME_IDS`), Size, Smooth motion, Click bounce, Auto-zoom from `.cursor.json`
//! 5. Transcript (`TranscriptPaneWidget`)
//! 6. Captions: Enable captions, Style preset, Position, Font size
//! + Dynamic Selection pane including **Edit Clip** crop/trim controls.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use gtk4::prelude::*;
use openscreen_app::auto_zoom::plan_auto_zooms_from_cursor_json;
use openscreen_app::lucide_data::VectorIcon;
use openscreen_app::settings_store::{
    onnx_segmentation_ready, probe_local_tts_runtime, resolve_tts_api_key, synthesize_tts_take,
    PersistedNativeSettings, CURSOR_THEME_IDS, TTS_PROVIDER_SPECS,
};
use openscreen_core::document::{
    AssetKind, AudioTrackKind, AxcutAsset, AxcutAudioTrack, AxcutDocument, RegionOrigin,
};
use openscreen_core::store::next_unique_id;

use crate::capture::cursor_sidecar_path_for;
use crate::i18n::LocaleCatalog;
use crate::icons::lucide_image;
use crate::secrets_linux::LinuxSecretServiceStore;
use crate::ui_state::{
    is_recording_muted, set_clip_crop_region, set_legacy_editor_field, InspectorFacet,
    TimelineSelection,
};
use crate::widgets::transcript::TranscriptPaneWidget;

pub struct FloatingInspectorWidget {
    pub root: gtk4::Box,
    pub body_box: gtk4::Box,
    pub stack: gtk4::Stack,
    pub selection_label: gtk4::Label,
    pub selection_body: gtk4::Box,
    pub transcript_pane: TranscriptPaneWidget,
    pub facet_buttons: Vec<(InspectorFacet, gtk4::ToggleButton)>,
    pub active_facet: Rc<RefCell<InspectorFacet>>,
    doc: Rc<RefCell<AxcutDocument>>,
    on_doc_changed: Rc<dyn Fn()>,
}

impl FloatingInspectorWidget {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        catalog: &LocaleCatalog,
        doc: Rc<RefCell<AxcutDocument>>,
        vault: Rc<LinuxSecretServiceStore>,
        settings: Rc<RefCell<PersistedNativeSettings>>,
        config_dir: PathBuf,
        transcript_pane: TranscriptPaneWidget,
        on_facet_selected: Rc<dyn Fn(InspectorFacet)>,
        on_clear_selection: Rc<dyn Fn()>,
        on_doc_changed: Rc<dyn Fn()>,
        on_toggle_mute: Rc<dyn Fn()>,
    ) -> Self {
        let root = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        root.set_margin_top(8);
        root.set_margin_bottom(8);
        root.set_margin_end(8);

        // Floating rounded card (316px wide matching ThemeTokens::inspector_w)
        let card_frame = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        card_frame.add_css_class("openscreen-panel");
        card_frame.set_width_request(316);

        let body_box = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        body_box.set_hexpand(true);
        body_box.set_vexpand(true);
        body_box.set_margin_top(12);
        body_box.set_margin_bottom(12);
        body_box.set_margin_start(12);
        body_box.set_margin_end(12);

        let stack = gtk4::Stack::new();
        stack.set_vexpand(true);
        stack.set_hexpand(true);

        // Facet 1: Composition / Effects
        let effects_page = build_effects_page(catalog, Rc::clone(&doc), Rc::clone(&on_doc_changed));
        stack.add_named(&wrap_scroll(&effects_page), Some(InspectorFacet::Effects.id()));

        // Facet 2: Camera Layout & Cutout
        let layout_page = build_layout_page(catalog, Rc::clone(&doc), Rc::clone(&on_doc_changed));
        stack.add_named(&wrap_scroll(&layout_page), Some(InspectorFacet::Layout.id()));

        // Facet 3: Audio + T-002 Audio AI / TTS / HeyGen
        let audio_page = build_audio_page(
            catalog,
            Rc::clone(&doc),
            Rc::clone(&vault),
            Rc::clone(&settings),
            config_dir,
            Rc::clone(&on_doc_changed),
            on_toggle_mute,
        );
        stack.add_named(&wrap_scroll(&audio_page), Some(InspectorFacet::Audio.id()));

        // Facet 4: Cursor + Auto-zoom
        let cursor_page = build_cursor_page(catalog, Rc::clone(&doc), Rc::clone(&on_doc_changed));
        stack.add_named(&wrap_scroll(&cursor_page), Some(InspectorFacet::Cursor.id()));

        // Facet 5: Transcript
        stack.add_named(&transcript_pane.root, Some(InspectorFacet::Transcript.id()));

        // Facet 6: Captions
        let captions_page = build_captions_page(catalog, Rc::clone(&doc), Rc::clone(&on_doc_changed));
        stack.add_named(&wrap_scroll(&captions_page), Some(InspectorFacet::Captions.id()));

        // Dynamic Selection Pane (including Edit Clip crop/trim & Zoom/Annotation controls)
        let selection_box = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
        let sel_header = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let selection_label = gtk4::Label::new(Some("Selection"));
        selection_label.add_css_class("heading");
        selection_label.set_hexpand(true);
        selection_label.set_xalign(0.0);
        let close_sel_btn = gtk4::Button::from_icon_name("window-close-symbolic");
        close_sel_btn.add_css_class("flat");
        {
            let cb = Rc::clone(&on_clear_selection);
            close_sel_btn.connect_clicked(move |_| cb());
        }
        sel_header.append(&selection_label);
        sel_header.append(&close_sel_btn);
        selection_box.append(&sel_header);

        let selection_body = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        selection_box.append(&selection_body);
        stack.add_named(&wrap_scroll(&selection_box), Some("selection"));

        stack.set_visible_child_name(InspectorFacet::Effects.id());
        body_box.append(&stack);
        card_frame.append(&body_box);

        // Right-edge 6-facet vertical rail (`52px` wide matching 02_editor_dark.png)
        let rail = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        rail.add_css_class("openscreen-rail");
        rail.set_valign(gtk4::Align::Start);
        let active_facet = Rc::new(RefCell::new(InspectorFacet::Effects));
        let mut facet_buttons = Vec::new();
        let mut first_btn: Option<gtk4::ToggleButton> = None;

        for facet in InspectorFacet::ALL {
            let btn = gtk4::ToggleButton::new();
            let vicon = match facet {
                InspectorFacet::Effects => VectorIcon::SlidersHorizontal,
                InspectorFacet::Layout => VectorIcon::Camera,
                InspectorFacet::Audio => VectorIcon::AudioLines,
                InspectorFacet::Cursor => VectorIcon::MousePointer2,
                InspectorFacet::Transcript => VectorIcon::FileText,
                InspectorFacet::Captions => VectorIcon::Pencil,
            };
            btn.set_child(Some(&lucide_image(vicon, 17, "#8b95a3", facet.icon_name())));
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

        root.append(&card_frame);
        root.append(&rail);

        Self {
            root,
            body_box,
            stack,
            selection_label,
            selection_body,
            transcript_pane,
            facet_buttons,
            active_facet,
            doc,
            on_doc_changed,
        }
    }

    pub fn show_selection(&self, selection: Option<&TimelineSelection>) {
        while let Some(ch) = self.selection_body.first_child() {
            self.selection_body.remove(&ch);
        }
        if let Some(sel) = selection {
            match sel {
                TimelineSelection::Clip(clip_id) => {
                    self.selection_label.set_text("Edit Clip");
                    self.populate_edit_clip_controls(clip_id);
                }
                TimelineSelection::Zoom(zoom_id) => {
                    self.selection_label.set_text("Zoom Region");
                    self.populate_zoom_controls(zoom_id);
                }
                TimelineSelection::Annotation(ann_id) => {
                    self.selection_label.set_text("Annotation");
                    self.populate_annotation_controls(ann_id);
                }
                other => {
                    self.selection_label.set_text(&format!("{other:?}"));
                    let hint = gtk4::Label::new(Some(
                        "Adjust region timing on the timeline or delete this segment.",
                    ));
                    hint.set_wrap(true);
                    hint.set_xalign(0.0);
                    hint.add_css_class("openscreen-muted");
                    self.selection_body.append(&hint);
                }
            }
            self.stack.set_visible_child_name("selection");
        } else {
            let facet = *self.active_facet.borrow();
            self.stack.set_visible_child_name(facet.id());
        }
    }

    fn populate_edit_clip_controls(&self, clip_id: &str) {
        let current_crop = self
            .doc
            .borrow()
            .timeline
            .clips
            .iter()
            .find(|c| c.id == clip_id)
            .and_then(|c| c.crop_region)
            .unwrap_or(openscreen_core::document::AxcutClipCropRegion {
                x: 0.0,
                y: 0.0,
                width: 1.0,
                height: 1.0,
            });

        let lbl = gtk4::Label::new(Some(&format!("Clip ID: {clip_id}")));
        lbl.add_css_class("caption");
        lbl.add_css_class("openscreen-muted");
        lbl.set_xalign(0.0);
        self.selection_body.append(&lbl);

        let crop_x = make_labeled_scale("Crop Left (%)", 0.0, 45.0, current_crop.x * 100.0);
        let crop_y = make_labeled_scale("Crop Top (%)", 0.0, 45.0, current_crop.y * 100.0);
        let crop_w = make_labeled_scale("Crop Width (%)", 20.0, 100.0, current_crop.width * 100.0);
        let crop_h = make_labeled_scale("Crop Height (%)", 20.0, 100.0, current_crop.height * 100.0);

        self.selection_body.append(&crop_x.0);
        self.selection_body.append(&crop_y.0);
        self.selection_body.append(&crop_w.0);
        self.selection_body.append(&crop_h.0);

        let apply_crop_btn = gtk4::Button::with_label("Apply Crop");
        apply_crop_btn.add_css_class("suggested-action");
        {
            let doc_ref = Rc::clone(&self.doc);
            let cid = clip_id.to_string();
            let changed = Rc::clone(&self.on_doc_changed);
            let sx = crop_x.1.clone();
            let sy = crop_y.1.clone();
            let sw = crop_w.1.clone();
            let sh = crop_h.1.clone();
            apply_crop_btn.connect_clicked(move |_| {
                if set_clip_crop_region(
                    &mut doc_ref.borrow_mut(),
                    &cid,
                    sx.value() / 100.0,
                    sy.value() / 100.0,
                    sw.value() / 100.0,
                    sh.value() / 100.0,
                ) {
                    changed();
                }
            });
        }

        let reset_crop_btn = gtk4::Button::with_label("Reset Crop");
        {
            let doc_ref = Rc::clone(&self.doc);
            let cid = clip_id.to_string();
            let changed = Rc::clone(&self.on_doc_changed);
            reset_crop_btn.connect_clicked(move |_| {
                if let Some(c) = doc_ref
                    .borrow_mut()
                    .timeline
                    .clips
                    .iter_mut()
                    .find(|c| c.id == cid)
                {
                    c.crop_region = None;
                }
                changed();
            });
        }

        let btn_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        btn_row.append(&apply_crop_btn);
        btn_row.append(&reset_crop_btn);
        self.selection_body.append(&btn_row);
    }

    fn populate_zoom_controls(&self, zoom_id: &str) {
        let cur_depth = self
            .doc
            .borrow()
            .zoom_ranges
            .iter()
            .find(|z| z.id == zoom_id)
            .map(|z| z.depth)
            .unwrap_or(2);
        let depth_dd = gtk4::DropDown::from_strings(&["1.25x", "1.50x", "2.00x", "2.50x", "3.00x"]);
        depth_dd.set_selected((cur_depth.saturating_sub(1)).min(4) as u32);
        {
            let doc_ref = Rc::clone(&self.doc);
            let zid = zoom_id.to_string();
            let changed = Rc::clone(&self.on_doc_changed);
            depth_dd.connect_selected_notify(move |dd| {
                let d = (dd.selected() + 1).clamp(1, 5) as u8;
                if let Some(z) = doc_ref
                    .borrow_mut()
                    .zoom_ranges
                    .iter_mut()
                    .find(|z| z.id == zid)
                {
                    z.depth = d;
                    changed();
                }
            });
        }
        self.selection_body.append(&gtk4::Label::new(Some("Zoom level")));
        self.selection_body.append(&depth_dd);

        let reset_focus = gtk4::Button::with_label("Reset focus point");
        {
            let doc_ref = Rc::clone(&self.doc);
            let zid = zoom_id.to_string();
            let changed = Rc::clone(&self.on_doc_changed);
            reset_focus.connect_clicked(move |_| {
                if let Some(z) = doc_ref
                    .borrow_mut()
                    .zoom_ranges
                    .iter_mut()
                    .find(|z| z.id == zid)
                {
                    z.focus.cx = 0.5;
                    z.focus.cy = 0.5;
                    changed();
                }
            });
        }
        self.selection_body.append(&reset_focus);
    }

    fn populate_annotation_controls(&self, ann_id: &str) {
        let cur_text = self
            .doc
            .borrow()
            .annotations
            .iter()
            .find(|a| a.id == ann_id)
            .and_then(|a| a.text_content.clone().or_else(|| Some(a.content.clone())))
            .unwrap_or_default();
        let entry = gtk4::Entry::new();
        entry.set_text(&cur_text);
        let apply = gtk4::Button::with_label("Update text");
        apply.add_css_class("suggested-action");
        {
            let doc_ref = Rc::clone(&self.doc);
            let aid = ann_id.to_string();
            let entry_ref = entry.clone();
            let changed = Rc::clone(&self.on_doc_changed);
            apply.connect_clicked(move |_| {
                let t = entry_ref.text().to_string();
                if let Some(a) = doc_ref
                    .borrow_mut()
                    .annotations
                    .iter_mut()
                    .find(|a| a.id == aid)
                {
                    a.content = t.clone();
                    a.text_content = Some(t);
                    changed();
                }
            });
        }
        self.selection_body.append(&gtk4::Label::new(Some("Callout text")));
        self.selection_body.append(&entry);
        self.selection_body.append(&apply);
    }
}

fn wrap_scroll(child: &impl IsA<gtk4::Widget>) -> gtk4::ScrolledWindow {
    let sc = gtk4::ScrolledWindow::new();
    sc.set_vexpand(true);
    sc.set_hexpand(true);
    sc.set_hscrollbar_policy(gtk4::PolicyType::Never);
    sc.set_child(Some(child));
    sc
}

fn make_labeled_scale(label: &str, min: f64, max: f64, initial: f64) -> (gtk4::Box, gtk4::Scale) {
    let row = gtk4::Box::new(gtk4::Orientation::Vertical, 3);
    let hdr = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    let lbl = gtk4::Label::new(Some(label));
    lbl.set_xalign(0.0);
    lbl.set_hexpand(true);
    let val_lbl = gtk4::Label::new(Some(&format!("{initial:.0}")));
    val_lbl.add_css_class("caption");
    val_lbl.add_css_class("openscreen-muted");
    hdr.append(&lbl);
    hdr.append(&val_lbl);

    let scale = gtk4::Scale::with_range(gtk4::Orientation::Horizontal, min, max, 1.0);
    scale.set_value(initial);
    {
        let vl = val_lbl.clone();
        scale.connect_value_changed(move |s| {
            vl.set_text(&format!("{:.0}", s.value()));
        });
    }
    row.append(&hdr);
    row.append(&scale);
    (row, scale)
}

fn build_effects_page(
    catalog: &LocaleCatalog,
    doc: Rc<RefCell<AxcutDocument>>,
    on_doc_changed: Rc<dyn Fn()>,
) -> gtk4::Box {
    let page = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    let heading = gtk4::Label::new(Some(&catalog.t("settings.effects.title")));
    heading.add_css_class("title-4");
    heading.set_xalign(0.0);
    page.append(&heading);

    // Background mode tabs: Image | Gradient | Color
    let bg_lbl = gtk4::Label::new(Some("Background"));
    bg_lbl.add_css_class("heading");
    bg_lbl.set_xalign(0.0);
    page.append(&bg_lbl);

    let bg_tabs = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
    bg_tabs.add_css_class("openscreen-mode-pill");
    let tab_img = gtk4::ToggleButton::with_label("Image");
    let tab_grad = gtk4::ToggleButton::with_label("Gradient");
    let tab_col = gtk4::ToggleButton::with_label("Color");
    tab_grad.set_group(Some(&tab_img));
    tab_col.set_group(Some(&tab_img));
    tab_img.set_active(true);
    tab_img.set_hexpand(true);
    tab_grad.set_hexpand(true);
    tab_col.set_hexpand(true);
    bg_tabs.append(&tab_img);
    bg_tabs.append(&tab_grad);
    bg_tabs.append(&tab_col);
    page.append(&bg_tabs);

    // Wallpaper / Gradient / Color presets strip
    let swatch_flow = gtk4::FlowBox::new();
    swatch_flow.set_max_children_per_line(5);
    swatch_flow.set_row_spacing(4);
    swatch_flow.set_column_spacing(4);
    swatch_flow.set_selection_mode(gtk4::SelectionMode::None);
    for (name, val) in [
        ("Sunset", "/wallpapers/wallpaper1.jpg"),
        ("Aurora", "/wallpapers/wallpaper9.jpg"),
        ("Ocean", "linear-gradient(135deg, #3b82f6, #8b5cf6)"),
        ("Emerald", "linear-gradient(135deg, #10b981, #06b6d4)"),
        ("Slate", "#18181b"),
    ] {
        let btn = gtk4::Button::with_label(name);
        btn.add_css_class("openscreen-swatch");
        let d_ref = Rc::clone(&doc);
        let ch = Rc::clone(&on_doc_changed);
        btn.connect_clicked(move |_| {
            set_legacy_editor_field(&mut d_ref.borrow_mut(), "wallpaper", serde_json::json!(val));
            ch();
        });
        swatch_flow.insert(&btn, -1);
    }
    page.append(&swatch_flow);

    // Animation: None | Drift | Aurora | Waves
    let anim_lbl = gtk4::Label::new(Some("Animation"));
    anim_lbl.set_xalign(0.0);
    page.append(&anim_lbl);
    let anim_dd = gtk4::DropDown::from_strings(&["None", "Drift", "Aurora", "Waves"]);
    {
        let d_ref = Rc::clone(&doc);
        let ch = Rc::clone(&on_doc_changed);
        anim_dd.connect_selected_notify(move |dd| {
            let v = ["none", "drift", "aurora", "waves"]
                .get(dd.selected() as usize)
                .copied()
                .unwrap_or("none");
            set_legacy_editor_field(
                &mut d_ref.borrow_mut(),
                "wallpaperMotion",
                serde_json::json!(v),
            );
            ch();
        });
    }
    page.append(&anim_dd);

    // Frame style & Aspect ratio
    let frame_dd = gtk4::DropDown::from_strings(&["None", "Window", "Browser", "Laptop", "Phone"]);
    {
        let d_ref = Rc::clone(&doc);
        let ch = Rc::clone(&on_doc_changed);
        frame_dd.connect_selected_notify(move |dd| {
            let v = ["none", "window", "browser", "laptop", "phone"]
                .get(dd.selected() as usize)
                .copied()
                .unwrap_or("none");
            set_legacy_editor_field(&mut d_ref.borrow_mut(), "frameStyle", serde_json::json!(v));
            ch();
        });
    }
    page.append(&gtk4::Label::new(Some("Frame")));
    page.append(&frame_dd);

    let ratio_dd = gtk4::DropDown::from_strings(&["16:9", "9:16", "1:1", "4:3", "16:10", "21:9"]);
    {
        let d_ref = Rc::clone(&doc);
        let ch = Rc::clone(&on_doc_changed);
        ratio_dd.connect_selected_notify(move |dd| {
            let v = ["16:9", "9:16", "1:1", "4:3", "16:10", "21:9"]
                .get(dd.selected() as usize)
                .copied()
                .unwrap_or("16:9");
            set_legacy_editor_field(&mut d_ref.borrow_mut(), "aspectRatio", serde_json::json!(v));
            ch();
        });
    }
    page.append(&gtk4::Label::new(Some("Aspect ratio")));
    page.append(&ratio_dd);

    for (label, key, default_val) in [
        ("Blur background (%)", "backgroundBlur", 0.0),
        ("Padding (%)", "padding", 48.0),
        ("Roundness (px)", "borderRadius", 16.0),
        ("Shadow", "shadowIntensity", 50.0),
    ] {
        let (row, scale) = make_labeled_scale(label, 0.0, 100.0, default_val);
        let d_ref = Rc::clone(&doc);
        let ch = Rc::clone(&on_doc_changed);
        scale.connect_value_changed(move |s| {
            set_legacy_editor_field(&mut d_ref.borrow_mut(), key, serde_json::json!(s.value()));
            ch();
        });
        page.append(&row);
    }
    page
}

fn build_layout_page(
    catalog: &LocaleCatalog,
    doc: Rc<RefCell<AxcutDocument>>,
    on_doc_changed: Rc<dyn Fn()>,
) -> gtk4::Box {
    let page = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    let heading = gtk4::Label::new(Some(&catalog.t("settings.layout.title")));
    heading.add_css_class("title-4");
    heading.set_xalign(0.0);
    page.append(&heading);

    let preset_dd = gtk4::DropDown::from_strings(&[
        "Picture in picture",
        "Dual frame",
        "Vertical stack",
        "Camera only",
        "Hidden",
    ]);
    {
        let d_ref = Rc::clone(&doc);
        let ch = Rc::clone(&on_doc_changed);
        preset_dd.connect_selected_notify(move |dd| {
            let v = [
                "picture-in-picture",
                "dual-frame",
                "vertical-stack",
                "camera-only",
                "no-webcam",
            ]
            .get(dd.selected() as usize)
            .copied()
            .unwrap_or("picture-in-picture");
            set_legacy_editor_field(&mut d_ref.borrow_mut(), "cameraPreset", serde_json::json!(v));
            ch();
        });
    }
    page.append(&gtk4::Label::new(Some("Camera layout")));
    page.append(&preset_dd);

    let anchor_dd = gtk4::DropDown::from_strings(&[
        "Bottom right",
        "Bottom left",
        "Top right",
        "Top left",
    ]);
    {
        let d_ref = Rc::clone(&doc);
        let ch = Rc::clone(&on_doc_changed);
        anchor_dd.connect_selected_notify(move |dd| {
            let v = ["bottom-right", "bottom-left", "top-right", "top-left"]
                .get(dd.selected() as usize)
                .copied()
                .unwrap_or("bottom-right");
            set_legacy_editor_field(&mut d_ref.borrow_mut(), "cameraAnchor", serde_json::json!(v));
            ch();
        });
    }
    page.append(&gtk4::Label::new(Some("Camera position")));
    page.append(&anchor_dd);

    let (size_row, size_scale) = make_labeled_scale("Camera size (%)", 10.0, 50.0, 22.0);
    {
        let d_ref = Rc::clone(&doc);
        let ch = Rc::clone(&on_doc_changed);
        size_scale.connect_value_changed(move |s| {
            set_legacy_editor_field(
                &mut d_ref.borrow_mut(),
                "cameraSize",
                serde_json::json!(s.value()),
            );
            ch();
        });
    }
    page.append(&size_row);

    let mirror_switch = gtk4::Switch::new();
    let mirror_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let mirror_lbl = gtk4::Label::new(Some("Mirror webcam"));
    mirror_lbl.set_hexpand(true);
    mirror_lbl.set_xalign(0.0);
    mirror_row.append(&mirror_lbl);
    mirror_row.append(&mirror_switch);
    {
        let d_ref = Rc::clone(&doc);
        let ch = Rc::clone(&on_doc_changed);
        mirror_switch.connect_active_notify(move |sw| {
            set_legacy_editor_field(
                &mut d_ref.borrow_mut(),
                "cameraMirror",
                serde_json::json!(sw.is_active()),
            );
            ch();
        });
    }
    page.append(&mirror_row);

    // Background Cutout / Framing (ONNX segmentation)
    let cutout_lbl = gtk4::Label::new(Some("Background cutout"));
    cutout_lbl.add_css_class("heading");
    cutout_lbl.set_xalign(0.0);
    page.append(&cutout_lbl);

    let cutout_dd = gtk4::DropDown::from_strings(&["Original", "Blur background", "Remove background"]);
    {
        let d_ref = Rc::clone(&doc);
        let ch = Rc::clone(&on_doc_changed);
        cutout_dd.connect_selected_notify(move |dd| {
            let v = ["none", "blur", "transparent"]
                .get(dd.selected() as usize)
                .copied()
                .unwrap_or("none");
            set_legacy_editor_field(
                &mut d_ref.borrow_mut(),
                "cameraBackgroundMode",
                serde_json::json!(v),
            );
            ch();
        });
    }
    page.append(&cutout_dd);

    let onnx_badge = gtk4::Label::new(Some(if onnx_segmentation_ready() {
        "ONNX Selfie Segmentation: Ready"
    } else {
        "ONNX runtime optional (uses software mask fallback)"
    }));
    onnx_badge.add_css_class("caption");
    onnx_badge.add_css_class("openscreen-muted");
    onnx_badge.set_xalign(0.0);
    onnx_badge.set_wrap(true);
    page.append(&onnx_badge);

    page
}

/// Facet 3: Audio + **T-002** Audio AI / TTS / HeyGen panel parity.
fn build_audio_page(
    catalog: &LocaleCatalog,
    doc: Rc<RefCell<AxcutDocument>>,
    vault: Rc<LinuxSecretServiceStore>,
    settings: Rc<RefCell<PersistedNativeSettings>>,
    config_dir: PathBuf,
    on_doc_changed: Rc<dyn Fn()>,
    on_toggle_mute: Rc<dyn Fn()>,
) -> gtk4::Box {
    let page = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    let heading = gtk4::Label::new(Some(&catalog.t("settings.audio.title")));
    heading.add_css_class("title-4");
    heading.set_xalign(0.0);
    page.append(&heading);

    let (gain_row, gain_scale) = make_labeled_scale("Output level (%)", 0.0, 200.0, 100.0);
    {
        let d_ref = Rc::clone(&doc);
        let ch = Rc::clone(&on_doc_changed);
        gain_scale.connect_value_changed(move |s| {
            set_legacy_editor_field(
                &mut d_ref.borrow_mut(),
                "audioOutputLevel",
                serde_json::json!(s.value()),
            );
            ch();
        });
    }
    page.append(&gain_row);

    let mute_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let mute_lbl = gtk4::Label::new(Some("Mute recording"));
    mute_lbl.set_hexpand(true);
    mute_lbl.set_xalign(0.0);
    let mute_sw = gtk4::Switch::new();
    mute_sw.set_active(is_recording_muted(&doc.borrow()));
    {
        let cb = Rc::clone(&on_toggle_mute);
        mute_sw.connect_state_set(move |_sw, _| {
            cb();
            gtk4::glib::Propagation::Proceed
        });
    }
    mute_row.append(&mute_lbl);
    mute_row.append(&mute_sw);
    page.append(&mute_row);

    let enh_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let enh_lbl = gtk4::Label::new(Some("Voice enhance"));
    enh_lbl.set_hexpand(true);
    enh_lbl.set_xalign(0.0);
    let enh_sw = gtk4::Switch::new();
    enh_sw.set_active(settings.borrow().tts_audio_config.voice_enhance_enabled);
    {
        let s_ref = Rc::clone(&settings);
        enh_sw.connect_active_notify(move |sw| {
            s_ref.borrow_mut().tts_audio_config.voice_enhance_enabled = sw.is_active();
        });
    }
    enh_row.append(&enh_lbl);
    enh_row.append(&enh_sw);
    page.append(&enh_row);

    let reset_btn = gtk4::Button::with_label("Reset audio");
    {
        let sc = gain_scale.clone();
        reset_btn.connect_clicked(move |_| {
            sc.set_value(100.0);
        });
    }
    page.append(&reset_btn);

    // T-002: Audio AI / TTS / HeyGen Voiceover Synthesis section
    page.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
    let ai_audio_hdr = gtk4::Label::new(Some("Audio AI · TTS & HeyGen"));
    ai_audio_hdr.add_css_class("heading");
    ai_audio_hdr.set_xalign(0.0);
    page.append(&ai_audio_hdr);

    let tts_labels: Vec<&str> = TTS_PROVIDER_SPECS.iter().map(|&(_, lbl, _, _)| lbl).collect();
    let tts_dd = gtk4::DropDown::from_strings(&tts_labels);
    let active_tts = settings.borrow().tts_audio_config.tts_provider.clone();
    if let Some(idx) = TTS_PROVIDER_SPECS.iter().position(|&(id, _, _, _)| id == active_tts) {
        tts_dd.set_selected(idx as u32);
    }
    page.append(&tts_dd);

    let voice_entry = gtk4::Entry::new();
    voice_entry.set_placeholder_text(Some("Voice / Avatar ID (e.g. Kore)"));
    voice_entry.set_text(&settings.borrow().tts_audio_config.tts_voice);
    page.append(&voice_entry);

    let script_entry = gtk4::Entry::new();
    script_entry.set_placeholder_text(Some("Voiceover script to synthesize…"));
    page.append(&script_entry);

    let tts_status = gtk4::Label::new(None);
    tts_status.add_css_class("caption");
    tts_status.add_css_class("openscreen-muted");
    tts_status.set_xalign(0.0);
    tts_status.set_wrap(true);

    {
        let s_ref = Rc::clone(&settings);
        let v_ref = voice_entry.clone();
        let st_ref = tts_status.clone();
        tts_dd.connect_selected_notify(move |dd| {
            if let Some(&(id, _, def_voice, is_local)) = TTS_PROVIDER_SPECS.get(dd.selected() as usize)
            {
                let mut s = s_ref.borrow_mut();
                s.tts_audio_config.tts_provider = id.to_string();
                s.tts_audio_config.tts_voice = def_voice.to_string();
                v_ref.set_text(def_voice);
                if is_local {
                    let (_ok, msg) = probe_local_tts_runtime(id);
                    st_ref.set_text(&msg);
                } else {
                    st_ref.set_text(&format!("Provider: {id} (configure API key in AI Settings)"));
                }
            }
        });
    }

    let synth_btn = gtk4::Button::with_label("Generate AI Voiceover");
    synth_btn.add_css_class("suggested-action");
    {
        let doc_ref = Rc::clone(&doc);
        let vault_ref = Rc::clone(&vault);
        let tts_ref = tts_dd.clone();
        let voice_ref = voice_entry.clone();
        let script_ref = script_entry.clone();
        let st_ref = tts_status.clone();
        let dir_ref = config_dir;
        let ch = Rc::clone(&on_doc_changed);
        synth_btn.connect_clicked(move |_| {
            let script = script_ref.text().to_string();
            if script.trim().is_empty() {
                st_ref.set_text("Enter a voiceover script first.");
                return;
            }
            let &(pid, _, def_voice, _) = TTS_PROVIDER_SPECS
                .get(tts_ref.selected() as usize)
                .unwrap_or(&TTS_PROVIDER_SPECS[0]);
            let voice = voice_ref.text().to_string();
            let voice_eff = if voice.trim().is_empty() {
                def_voice
            } else {
                voice.trim()
            };
            let api_key_str = resolve_tts_api_key(vault_ref.as_ref(), pid)
                .ok()
                .and_then(|(k, _)| k)
                .map(|s| s.expose().to_string())
                .unwrap_or_default();
            match synthesize_tts_take(&dir_ref, pid, voice_eff, script.trim(), &api_key_str) {
                Ok(res) => {
                    let asset_id = next_unique_id("tts_asset");
                    let track_id = next_unique_id("vo");
                    let mut d = doc_ref.borrow_mut();
                    d.assets.push(AxcutAsset {
                        id: asset_id.clone(),
                        kind: AssetKind::Audio,
                        label: format!("AI Voiceover ({pid})"),
                        original_path: res.file_path.display().to_string(),
                        proxy_path: None,
                        waveform_path: None,
                        duration_sec: Some(res.duration_sec),
                        size_bytes: std::fs::metadata(&res.file_path).ok().map(|m| m.len()),
                        video: None,
                        audio: None,
                        transcription_failure: None,
                        camera_track: None,
                    });
                    d.audio_tracks.push(AxcutAudioTrack {
                        id: track_id,
                        track_id: None,
                        asset_id,
                        clip_id: None,
                        source_start_sec: Some(0.0),
                        source_end_sec: Some(res.duration_sec),
                        start_ms: 0.0,
                        end_ms: res.duration_sec * 1000.0,
                        kind: AudioTrackKind::Voiceover,
                        duration_sec: res.duration_sec,
                        offset_ms: 0,
                        gain_db: 0.0,
                        loop_enabled: false,
                        fade_in_ms: 0,
                        fade_out_ms: 0,
                        end_overflow_ms: None,
                        muted: false,
                        label: format!("AI VO ({voice_eff})"),
                        origin: RegionOrigin::Agent,
                    });
                    drop(d);
                    st_ref.set_text(&format!(
                        "Added {:.1}s voiceover: {}",
                        res.duration_sec, res.summary
                    ));
                    ch();
                }
                Err(err) => {
                    st_ref.set_text(&format!("TTS error: {err}"));
                }
            }
        });
    }
    page.append(&synth_btn);
    page.append(&tts_status);

    page
}

fn build_cursor_page(
    catalog: &LocaleCatalog,
    doc: Rc<RefCell<AxcutDocument>>,
    on_doc_changed: Rc<dyn Fn()>,
) -> gtk4::Box {
    let page = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    let heading = gtk4::Label::new(Some(&catalog.t("settings.cursor.title")));
    heading.add_css_class("title-4");
    heading.set_xalign(0.0);
    page.append(&heading);

    let theme_labels: Vec<&str> = CURSOR_THEME_IDS.iter().map(|&(_, lbl)| lbl).collect();
    let theme_dd = gtk4::DropDown::from_strings(&theme_labels);
    {
        let d_ref = Rc::clone(&doc);
        let ch = Rc::clone(&on_doc_changed);
        theme_dd.connect_selected_notify(move |dd| {
            if let Some(&(id, _)) = CURSOR_THEME_IDS.get(dd.selected() as usize) {
                set_legacy_editor_field(
                    &mut d_ref.borrow_mut(),
                    "cursorTheme",
                    serde_json::json!(id),
                );
                ch();
            }
        });
    }
    page.append(&gtk4::Label::new(Some("Cursor theme")));
    page.append(&theme_dd);

    let (size_row, size_scale) = make_labeled_scale("Cursor size", 1.0, 8.0, 3.6);
    {
        let d_ref = Rc::clone(&doc);
        let ch = Rc::clone(&on_doc_changed);
        size_scale.connect_value_changed(move |s| {
            set_legacy_editor_field(
                &mut d_ref.borrow_mut(),
                "cursorSize",
                serde_json::json!(s.value()),
            );
            ch();
        });
    }
    page.append(&size_row);

    let smooth_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let smooth_lbl = gtk4::Label::new(Some("Smooth cursor motion"));
    smooth_lbl.set_hexpand(true);
    smooth_lbl.set_xalign(0.0);
    let smooth_sw = gtk4::Switch::new();
    smooth_sw.set_active(true);
    {
        let d_ref = Rc::clone(&doc);
        let ch = Rc::clone(&on_doc_changed);
        smooth_sw.connect_active_notify(move |sw| {
            set_legacy_editor_field(
                &mut d_ref.borrow_mut(),
                "cursorSmooth",
                serde_json::json!(sw.is_active()),
            );
            ch();
        });
    }
    smooth_row.append(&smooth_lbl);
    smooth_row.append(&smooth_sw);
    page.append(&smooth_row);

    let az_status = gtk4::Label::new(None);
    az_status.add_css_class("caption");
    az_status.add_css_class("openscreen-muted");
    az_status.set_xalign(0.0);
    az_status.set_wrap(true);

    let auto_zoom_btn = gtk4::Button::with_label("Generate Auto-Zoom from Cursor");
    auto_zoom_btn.add_css_class("suggested-action");
    {
        let d_ref = Rc::clone(&doc);
        let st_ref = az_status.clone();
        let ch = Rc::clone(&on_doc_changed);
        auto_zoom_btn.connect_clicked(move |_| {
            let plan_target = {
                let d = d_ref.borrow();
                d.timeline.clips.first().and_then(|c| {
                    let asset = d.assets.iter().find(|a| a.id == c.asset_id)?;
                    Some((
                        cursor_sidecar_path_for(std::path::Path::new(&asset.original_path)),
                        (c.timeline_end_sec - c.timeline_start_sec) * 1000.0,
                        c.id.clone(),
                        c.timeline_start_sec,
                        c.source_start_sec,
                    ))
                })
            };
            if let Some((path, dur_ms, cid, tl_s, src_s)) = plan_target {
                let zooms = plan_auto_zooms_from_cursor_json(&path, dur_ms, &cid, tl_s, src_s);
                let count = zooms.len();
                if count > 0 {
                    d_ref.borrow_mut().zoom_ranges.extend(zooms);
                    st_ref.set_text(&format!("Added {count} auto-zoom region(s) from cursor telemetry."));
                    ch();
                } else {
                    st_ref.set_text("No click clusters found in cursor sidecar.");
                }
            }
        });
    }
    page.append(&auto_zoom_btn);
    page.append(&az_status);
    page
}

fn build_captions_page(
    catalog: &LocaleCatalog,
    doc: Rc<RefCell<AxcutDocument>>,
    on_doc_changed: Rc<dyn Fn()>,
) -> gtk4::Box {
    let page = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    let heading = gtk4::Label::new(Some(&catalog.t("settings.captions.title")));
    heading.add_css_class("title-4");
    heading.set_xalign(0.0);
    page.append(&heading);

    let enable_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let enable_lbl = gtk4::Label::new(Some("Show captions"));
    enable_lbl.set_hexpand(true);
    enable_lbl.set_xalign(0.0);
    let enable_sw = gtk4::Switch::new();
    {
        let d_ref = Rc::clone(&doc);
        let ch = Rc::clone(&on_doc_changed);
        enable_sw.connect_active_notify(move |sw| {
            set_legacy_editor_field(
                &mut d_ref.borrow_mut(),
                "captionsEnabled",
                serde_json::json!(sw.is_active()),
            );
            ch();
        });
    }
    enable_row.append(&enable_lbl);
    enable_row.append(&enable_sw);
    page.append(&enable_row);

    let style_dd = gtk4::DropDown::from_strings(&["Classic", "Bold", "Minimal", "Light"]);
    {
        let d_ref = Rc::clone(&doc);
        let ch = Rc::clone(&on_doc_changed);
        style_dd.connect_selected_notify(move |dd| {
            let v = ["classic", "bold", "minimal", "light"]
                .get(dd.selected() as usize)
                .copied()
                .unwrap_or("classic");
            set_legacy_editor_field(
                &mut d_ref.borrow_mut(),
                "captionStyle",
                serde_json::json!(v),
            );
            ch();
        });
    }
    page.append(&gtk4::Label::new(Some("Caption style")));
    page.append(&style_dd);

    let pos_dd = gtk4::DropDown::from_strings(&["Bottom", "Center", "Top"]);
    {
        let d_ref = Rc::clone(&doc);
        let ch = Rc::clone(&on_doc_changed);
        pos_dd.connect_selected_notify(move |dd| {
            let v = ["bottom", "center", "top"]
                .get(dd.selected() as usize)
                .copied()
                .unwrap_or("bottom");
            set_legacy_editor_field(
                &mut d_ref.borrow_mut(),
                "captionPosition",
                serde_json::json!(v),
            );
            ch();
        });
    }
    page.append(&gtk4::Label::new(Some("Position")));
    page.append(&pos_dd);
    page
}
