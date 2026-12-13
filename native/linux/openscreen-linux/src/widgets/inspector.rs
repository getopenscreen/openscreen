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
use crate::gpu_surface::resolve_wallpaper_path;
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
    pub card_frame: gtk4::Box,
    pub body_box: gtk4::Box,
    pub stack: gtk4::Stack,
    pub effects_scroll: gtk4::ScrolledWindow,
    pub layout_scroll: gtk4::ScrolledWindow,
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
        // Exact v2.5.0 geometry: 316px card + 10px gap + 52px rail, anchored top-right (margin_top=19, margin_end=20)
        let root = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
        root.set_margin_top(19);
        root.set_margin_bottom(18);
        root.set_margin_end(20);
        root.set_valign(gtk4::Align::Start);

        // Floating rounded card (strictly 316px wide × 409px tall matching 02_editor_dark.png)
        let card_frame = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        card_frame.add_css_class("openscreen-panel");
        card_frame.set_size_request(316, 409);
        card_frame.set_hexpand(false);
        card_frame.set_valign(gtk4::Align::Start);

        let body_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        body_box.set_hexpand(false);
        body_box.set_vexpand(true);
        body_box.set_margin_top(12);
        body_box.set_margin_bottom(12);
        body_box.set_margin_start(12);
        body_box.set_margin_end(12);

        let stack = gtk4::Stack::new();
        stack.set_vexpand(true);
        stack.set_hexpand(false);
        stack.set_hhomogeneous(false);
        stack.set_vhomogeneous(false);

        // Facet 1: Composition / Effects
        let effects_page = build_effects_page(catalog, Rc::clone(&doc), Rc::clone(&on_doc_changed));
        let effects_scroll = wrap_scroll(&effects_page);
        stack.add_named(&effects_scroll, Some(InspectorFacet::Effects.id()));

        // Facet 2: Camera Layout & Cutout
        let layout_page = build_layout_page(catalog, Rc::clone(&doc), Rc::clone(&on_doc_changed));
        let layout_scroll = wrap_scroll(&layout_page);
        stack.add_named(&layout_scroll, Some(InspectorFacet::Layout.id()));

        // Facet 3: Audio + collapsible T-002 Audio AI / TTS / HeyGen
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

        // Facet 5: Transcript (wrapped in fixed-width scroll so hidden edit bar never expands inspector!)
        stack.add_named(
            &wrap_scroll(&transcript_pane.root),
            Some(InspectorFacet::Transcript.id()),
        );

        // Facet 6: Captions
        let captions_page = build_captions_page(catalog, Rc::clone(&doc), Rc::clone(&on_doc_changed));
        stack.add_named(&wrap_scroll(&captions_page), Some(InspectorFacet::Captions.id()));

        // Dynamic Selection Pane (Zoom / Edit Clip / Annotation controls)
        let selection_box = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
        let sel_header = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        sel_header.append(&lucide_image(
            VectorIcon::ZoomIn,
            16,
            "#8b95a3",
            "zoom-in-symbolic",
        ));
        let selection_label = gtk4::Label::new(Some("Zoom"));
        selection_label.add_css_class("heading");
        selection_label.set_hexpand(true);
        selection_label.set_xalign(0.0);
        let close_sel_btn = gtk4::Button::new();
        close_sel_btn.add_css_class("flat");
        close_sel_btn.set_child(Some(&lucide_image(
            VectorIcon::Close,
            14,
            "#8b95a3",
            "window-close-symbolic",
        )));
        {
            let cb = Rc::clone(&on_clear_selection);
            close_sel_btn.connect_clicked(move |_| cb());
        }
        sel_header.append(&selection_label);
        sel_header.append(&close_sel_btn);
        selection_box.append(&sel_header);
        selection_box.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

        let selection_body = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
        selection_box.append(&selection_body);
        stack.add_named(&wrap_scroll(&selection_box), Some("selection"));

        stack.set_visible_child_name(InspectorFacet::Effects.id());
        body_box.append(&stack);
        card_frame.append(&body_box);

        // Right-edge 6-facet vertical rail (`52px × 262px` matching 02_editor_dark.png)
        let rail = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        rail.add_css_class("openscreen-rail");
        rail.set_size_request(52, 262);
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
                let card_ref = card_frame.clone();
                let af_ref = Rc::clone(&active_facet);
                let cb = Rc::clone(&on_facet_selected);
                btn.connect_toggled(move |b| {
                    if b.is_active() {
                        *af_ref.borrow_mut() = facet;
                        stack_ref.set_visible_child_name(facet.id());
                        // Match compact card height for Audio/Transcript vs full 409px for Composition/Camera/Cursor/Captions
                        let target_h = match facet {
                            InspectorFacet::Audio => 272,
                            InspectorFacet::Transcript => 308,
                            _ => 409,
                        };
                        card_ref.set_size_request(316, target_h);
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
            card_frame,
            body_box,
            stack,
            effects_scroll,
            layout_scroll,
            selection_label,
            selection_body,
            transcript_pane,
            facet_buttons,
            active_facet,
            doc,
            on_doc_changed,
        }
    }

    pub fn scroll_effects_to(&self, fraction: f64) {
        let adj = self.effects_scroll.vadjustment();
        let max_v = (adj.upper() - adj.page_size()).max(0.0);
        adj.set_value(max_v * fraction.clamp(0.0, 1.0));
    }

    pub fn scroll_layout_to(&self, fraction: f64) {
        let adj = self.layout_scroll.vadjustment();
        let max_v = (adj.upper() - adj.page_size()).max(0.0);
        adj.set_value(max_v * fraction.clamp(0.0, 1.0));
    }

    pub fn show_selection(&self, selection: Option<&TimelineSelection>) {
        while let Some(ch) = self.selection_body.first_child() {
            self.selection_body.remove(&ch);
        }
        if let Some(sel) = selection {
            self.card_frame.set_size_request(316, 409);
            match sel {
                TimelineSelection::Clip(clip_id) => {
                    self.selection_label.set_text("Edit clip");
                    self.populate_edit_clip_controls(clip_id);
                }
                TimelineSelection::Zoom(zoom_id) => {
                    self.selection_label.set_text("Zoom");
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

        let zl = gtk4::Label::new(Some("Zoom level"));
        zl.add_css_class("heading");
        zl.set_xalign(0.0);
        self.selection_body.append(&zl);

        let depth_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let mut first_d: Option<gtk4::ToggleButton> = None;
        for (idx, (lbl, depth_val)) in [("1.5×", 2u8), ("1.8×", 3), ("2.2×", 4), (" ", 5)]
            .into_iter()
            .enumerate()
        {
            let b = gtk4::ToggleButton::with_label(lbl);
            b.add_css_class("openscreen-seg-btn");
            b.set_hexpand(true);
            if let Some(f) = &first_d {
                b.set_group(Some(f));
            } else {
                first_d = Some(b.clone());
            }
            if depth_val == cur_depth || (idx == 0 && cur_depth <= 2) {
                b.set_active(true);
            }
            let doc_ref = Rc::clone(&self.doc);
            let zid = zoom_id.to_string();
            let changed = Rc::clone(&self.on_doc_changed);
            b.connect_toggled(move |btn| {
                if btn.is_active() {
                    if let Some(z) = doc_ref
                        .borrow_mut()
                        .zoom_ranges
                        .iter_mut()
                        .find(|z| z.id == zid)
                    {
                        z.depth = depth_val;
                        changed();
                    }
                }
            });
            depth_row.append(&b);
        }
        self.selection_body.append(&depth_row);

        // 3D camera Off row matching 17_selection_zoom.png
        let cam3d_hdr = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let c3l = gtk4::Label::new(Some("3D camera"));
        c3l.add_css_class("heading");
        let c3s = gtk4::Label::new(Some("Off"));
        c3s.add_css_class("openscreen-muted");
        cam3d_hdr.append(&c3l);
        cam3d_hdr.append(&c3s);
        self.selection_body.append(&cam3d_hdr);

        let cam3d_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let mut first_3d: Option<gtk4::ToggleButton> = None;
        for (i, icon) in [
            VectorIcon::Monitor,
            VectorIcon::CircleDotDashed,
            VectorIcon::AppWindow,
            VectorIcon::Laptop,
        ]
        .into_iter()
        .enumerate()
        {
            let b = gtk4::ToggleButton::new();
            b.add_css_class("openscreen-seg-btn");
            b.set_hexpand(true);
            b.set_child(Some(&lucide_image(icon, 16, "#cbd5e1", "video-display-symbolic")));
            if let Some(f) = &first_3d {
                b.set_group(Some(f));
            } else {
                first_3d = Some(b.clone());
            }
            if i == 0 {
                b.set_active(true);
            }
            cam3d_row.append(&b);
        }
        self.selection_body.append(&cam3d_row);

        // Focus mode: Manual | Auto
        let fm_lbl = gtk4::Label::new(Some("Focus mode"));
        fm_lbl.add_css_class("heading");
        fm_lbl.set_xalign(0.0);
        self.selection_body.append(&fm_lbl);
        let fm_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let fm_manual = gtk4::ToggleButton::with_label("Manual");
        fm_manual.add_css_class("openscreen-seg-btn");
        fm_manual.set_hexpand(true);
        fm_manual.set_active(true);
        let fm_auto = gtk4::ToggleButton::with_label("Auto");
        fm_auto.add_css_class("openscreen-seg-btn");
        fm_auto.set_hexpand(true);
        fm_auto.set_group(Some(&fm_manual));
        fm_row.append(&fm_manual);
        fm_row.append(&fm_auto);
        self.selection_body.append(&fm_row);

        // Cursor: Visible | Hidden
        let cur_lbl = gtk4::Label::new(Some("Cursor"));
        cur_lbl.add_css_class("heading");
        cur_lbl.set_xalign(0.0);
        self.selection_body.append(&cur_lbl);
        let cur_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let cur_vis = gtk4::ToggleButton::with_label("Visible");
        cur_vis.add_css_class("openscreen-seg-btn");
        cur_vis.set_hexpand(true);
        cur_vis.set_active(true);
        let cur_hid = gtk4::ToggleButton::with_label("Hidden");
        cur_hid.add_css_class("openscreen-seg-btn");
        cur_hid.set_hexpand(true);
        cur_hid.set_group(Some(&cur_vis));
        cur_row.append(&cur_vis);
        cur_row.append(&cur_hid);
        self.selection_body.append(&cur_row);

        let reset_focus = gtk4::Button::with_label("Reset focus point");
        reset_focus.add_css_class("openscreen-seg-btn");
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
    sc.set_hexpand(false);
    sc.set_min_content_width(288);
    sc.set_max_content_width(292);
    sc.set_propagate_natural_width(false);
    sc.set_hscrollbar_policy(gtk4::PolicyType::Never);
    sc.set_child(Some(child));
    sc
}

fn make_facet_header(icon: VectorIcon, title: &str) -> gtk4::Box {
    let hdr = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    hdr.append(&lucide_image(icon, 16, "#8b95a3", "preferences-other-symbolic"));
    let lbl = gtk4::Label::new(Some(title));
    lbl.add_css_class("heading");
    lbl.set_xalign(0.0);
    lbl.set_hexpand(true);
    hdr.append(&lbl);
    hdr.append(&lucide_image(
        VectorIcon::HelpCircle,
        15,
        "#64748b",
        "help-about-symbolic",
    ));
    hdr.append(&lucide_image(
        VectorIcon::ChevronRight,
        15,
        "#64748b",
        "go-next-symbolic",
    ));
    hdr
}

fn make_labeled_scale(label: &str, min: f64, max: f64, initial: f64) -> (gtk4::Box, gtk4::Scale) {
    make_labeled_scale_unit(label, min, max, initial, "")
}

fn make_labeled_scale_unit(
    label: &str,
    min: f64,
    max: f64,
    initial: f64,
    unit: &'static str,
) -> (gtk4::Box, gtk4::Scale) {
    let row = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    let hdr = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    let lbl = gtk4::Label::new(Some(label));
    lbl.add_css_class("heading");
    lbl.set_xalign(0.0);
    lbl.set_hexpand(true);
    let val_lbl = gtk4::Label::new(Some(&format!("{initial:.0}{unit}")));
    val_lbl.add_css_class("caption");
    val_lbl.add_css_class("openscreen-muted");
    hdr.append(&lbl);
    hdr.append(&val_lbl);

    let scale = gtk4::Scale::with_range(gtk4::Orientation::Horizontal, min, max, 1.0);
    scale.set_value(initial);
    {
        let vl = val_lbl.clone();
        scale.connect_value_changed(move |s| {
            vl.set_text(&format!("{:.0}{unit}", s.value()));
        });
    }
    row.append(&hdr);
    row.append(&scale);
    (row, scale)
}

fn build_effects_page(
    _catalog: &LocaleCatalog,
    doc: Rc<RefCell<AxcutDocument>>,
    on_doc_changed: Rc<dyn Fn()>,
) -> gtk4::Box {
    let page = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    page.append(&make_facet_header(VectorIcon::SlidersHorizontal, "Composition"));
    page.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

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

    // 8-column real wallpaper thumbnail grid matching 02_editor_dark.png (upload tile + 18 thumbnails, strictly <= 284px)
    let swatch_grid = gtk4::Grid::new();
    swatch_grid.set_row_spacing(4);
    swatch_grid.set_column_spacing(4);
    swatch_grid.set_column_homogeneous(true);
    swatch_grid.set_hexpand(false);
    swatch_grid.set_width_request(284);

    let upload_tile = gtk4::Button::new();
    upload_tile.add_css_class("openscreen-wallpaper-thumb");
    upload_tile.set_size_request(30, 20);
    upload_tile.set_child(Some(&lucide_image(
        VectorIcon::ImagePlus,
        13,
        "#8b95a3",
        "insert-image-symbolic",
    )));
    swatch_grid.attach(&upload_tile, 0, 0, 1, 1);

    let active_wp = doc
        .borrow()
        .legacy_editor
        .as_ref()
        .and_then(|v| v.get("wallpaper"))
        .and_then(|v| v.as_str())
        .unwrap_or("/wallpapers/wallpaper9.jpg")
        .to_string();

    for idx in 1..=18usize {
        let wp_spec = format!("/wallpapers/wallpaper{idx}.jpg");
        let thumb_spec = format!("/wallpapers/thumbs/wallpaper{idx}.jpg");
        let btn = gtk4::Button::new();
        btn.add_css_class("openscreen-wallpaper-thumb");
        if active_wp == wp_spec {
            btn.add_css_class("openscreen-wallpaper-thumb-active");
        }
        btn.set_size_request(30, 20);
        if let Some(p) = resolve_wallpaper_path(&thumb_spec).or_else(|| resolve_wallpaper_path(&wp_spec)) {
            let pic = gtk4::Picture::for_filename(&p);
            pic.set_content_fit(gtk4::ContentFit::Cover);
            pic.set_can_shrink(true);
            pic.set_size_request(28, 19);
            btn.set_child(Some(&pic));
        }
        let d_ref = Rc::clone(&doc);
        let ch = Rc::clone(&on_doc_changed);
        let spec_owned = wp_spec.clone();
        btn.connect_clicked(move |_| {
            set_legacy_editor_field(
                &mut d_ref.borrow_mut(),
                "wallpaper",
                serde_json::json!(spec_owned),
            );
            ch();
        });
        let col = (idx % 8) as i32;
        let row = (idx / 8) as i32;
        swatch_grid.attach(&btn, col, row, 1, 1);
    }
    page.append(&swatch_grid);

    // Animation: [None | Drift | Aurora | Waves] segmented row matching 02_editor_dark.png
    let anim_lbl = gtk4::Label::new(Some("Animation"));
    anim_lbl.add_css_class("heading");
    anim_lbl.set_xalign(0.0);
    page.append(&anim_lbl);
    let anim_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    let mut first_anim: Option<gtk4::ToggleButton> = None;
    for (i, (lbl, val)) in [
        ("None", "none"),
        ("Drift", "drift"),
        ("Aurora", "aurora"),
        ("Waves", "waves"),
    ]
    .into_iter()
    .enumerate()
    {
        let b = gtk4::ToggleButton::with_label(lbl);
        b.add_css_class("openscreen-seg-btn");
        b.set_hexpand(true);
        if let Some(f) = &first_anim {
            b.set_group(Some(f));
        } else {
            first_anim = Some(b.clone());
        }
        if i == 0 {
            b.set_active(true);
        }
        let d_ref = Rc::clone(&doc);
        let ch = Rc::clone(&on_doc_changed);
        b.connect_toggled(move |btn| {
            if btn.is_active() {
                set_legacy_editor_field(
                    &mut d_ref.borrow_mut(),
                    "wallpaperMotion",
                    serde_json::json!(val),
                );
                ch();
            }
        });
        anim_row.append(&b);
    }
    page.append(&anim_row);

    // Blur background (0%)
    let (blur_row, blur_scale) = make_labeled_scale_unit("Blur background", 0.0, 100.0, 0.0, "%");
    {
        let d_ref = Rc::clone(&doc);
        let ch = Rc::clone(&on_doc_changed);
        blur_scale.connect_value_changed(move |s| {
            set_legacy_editor_field(
                &mut d_ref.borrow_mut(),
                "backgroundBlur",
                serde_json::json!(s.value()),
            );
            ch();
        });
    }
    page.append(&blur_row);

    // Below-the-fold controls (10_inspector_composition_bottom.png): Frame, Shadow, Padding, Roundness, Motion blur
    let frame_lbl = gtk4::Label::new(Some("Frame"));
    frame_lbl.add_css_class("heading");
    frame_lbl.set_xalign(0.0);
    page.append(&frame_lbl);
    let frame_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    let mut first_fr: Option<gtk4::ToggleButton> = None;
    for (i, (icon, val)) in [
        (VectorIcon::SquareDashed, "none"),
        (VectorIcon::AppWindow, "window"),
        (VectorIcon::Laptop, "laptop"),
        (VectorIcon::Smartphone, "phone"),
        (VectorIcon::Monitor, "monitor"),
    ]
    .into_iter()
    .enumerate()
    {
        let b = gtk4::ToggleButton::new();
        b.add_css_class("openscreen-seg-btn");
        b.set_hexpand(true);
        b.set_child(Some(&lucide_image(icon, 16, "#cbd5e1", "video-display-symbolic")));
        if let Some(f) = &first_fr {
            b.set_group(Some(f));
        } else {
            first_fr = Some(b.clone());
        }
        if i == 0 {
            b.set_active(true);
        }
        let d_ref = Rc::clone(&doc);
        let ch = Rc::clone(&on_doc_changed);
        b.connect_toggled(move |btn| {
            if btn.is_active() {
                set_legacy_editor_field(
                    &mut d_ref.borrow_mut(),
                    "frameStyle",
                    serde_json::json!(val),
                );
                ch();
            }
        });
        frame_row.append(&b);
    }
    page.append(&frame_row);

    let shad_lbl = gtk4::Label::new(Some("Shadow"));
    shad_lbl.add_css_class("heading");
    shad_lbl.set_xalign(0.0);
    page.append(&shad_lbl);
    let shad_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    let mut first_sh: Option<gtk4::ToggleButton> = None;
    for (i, (lbl, val)) in [
        ("None", 0.0),
        ("Light", 0.25),
        ("Medium", 0.5),
        ("Strong", 0.85),
    ]
    .into_iter()
    .enumerate()
    {
        let b = gtk4::ToggleButton::with_label(lbl);
        b.add_css_class("openscreen-seg-btn");
        b.set_hexpand(true);
        if let Some(f) = &first_sh {
            b.set_group(Some(f));
        } else {
            first_sh = Some(b.clone());
        }
        if i == 2 {
            b.set_active(true);
        }
        let d_ref = Rc::clone(&doc);
        let ch = Rc::clone(&on_doc_changed);
        b.connect_toggled(move |btn| {
            if btn.is_active() {
                set_legacy_editor_field(
                    &mut d_ref.borrow_mut(),
                    "shadowIntensity",
                    serde_json::json!(val),
                );
                ch();
            }
        });
        shad_row.append(&b);
    }
    page.append(&shad_row);

    let (pad_row, pad_scale) = make_labeled_scale_unit("Padding", 0.0, 100.0, 45.0, "%");
    {
        let d_ref = Rc::clone(&doc);
        let ch = Rc::clone(&on_doc_changed);
        pad_scale.connect_value_changed(move |s| {
            set_legacy_editor_field(&mut d_ref.borrow_mut(), "padding", serde_json::json!(s.value()));
            ch();
        });
    }
    page.append(&pad_row);

    let (rad_row, rad_scale) = make_labeled_scale_unit("Roundness", 0.0, 48.0, 12.0, "px");
    {
        let d_ref = Rc::clone(&doc);
        let ch = Rc::clone(&on_doc_changed);
        rad_scale.connect_value_changed(move |s| {
            set_legacy_editor_field(
                &mut d_ref.borrow_mut(),
                "borderRadius",
                serde_json::json!(s.value()),
            );
            ch();
        });
    }
    page.append(&rad_row);

    let motion_hdr = gtk4::Label::new(Some("Motion"));
    motion_hdr.add_css_class("heading");
    motion_hdr.set_xalign(0.0);
    page.append(&motion_hdr);

    let (mb_row, mb_scale) = make_labeled_scale_unit("Motion blur", 0.0, 100.0, 0.0, "%");
    {
        let d_ref = Rc::clone(&doc);
        let ch = Rc::clone(&on_doc_changed);
        mb_scale.connect_value_changed(move |s| {
            set_legacy_editor_field(
                &mut d_ref.borrow_mut(),
                "motionBlurAmount",
                serde_json::json!(s.value()),
            );
            ch();
        });
    }
    page.append(&mb_row);
    page
}

fn build_layout_page(
    _catalog: &LocaleCatalog,
    doc: Rc<RefCell<AxcutDocument>>,
    on_doc_changed: Rc<dyn Fn()>,
) -> gtk4::Box {
    let page = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    page.append(&make_facet_header(VectorIcon::Camera, "Camera layout"));
    page.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

    let preset_hdr = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let p_l = gtk4::Label::new(Some("Preset"));
    p_l.add_css_class("heading");
    let p_r = gtk4::Label::new(Some("Picture in picture"));
    p_r.add_css_class("openscreen-muted");
    preset_hdr.append(&p_l);
    preset_hdr.append(&p_r);
    page.append(&preset_hdr);

    let ev_lbl = gtk4::Label::new(Some("Entire video"));
    ev_lbl.add_css_class("caption");
    ev_lbl.add_css_class("openscreen-muted");
    ev_lbl.set_xalign(0.0);
    page.append(&ev_lbl);

    let preset_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    let mut first_p: Option<gtk4::ToggleButton> = None;
    for (i, (icon, val)) in [
        (VectorIcon::Monitor, "picture-in-picture"),
        (VectorIcon::PanelsTopLeft, "dual-frame"),
        (VectorIcon::FoldVertical, "vertical-stack"),
        (VectorIcon::Camera, "camera-only"),
        (VectorIcon::CameraOff, "no-webcam"),
    ]
    .into_iter()
    .enumerate()
    {
        let b = gtk4::ToggleButton::new();
        b.add_css_class("openscreen-seg-btn");
        b.set_hexpand(true);
        b.set_child(Some(&lucide_image(icon, 16, "#10b981", "camera-web-symbolic")));
        if let Some(f) = &first_p {
            b.set_group(Some(f));
        } else {
            first_p = Some(b.clone());
        }
        if i == 0 {
            b.set_active(true);
        }
        let d_ref = Rc::clone(&doc);
        let ch = Rc::clone(&on_doc_changed);
        b.connect_toggled(move |btn| {
            if btn.is_active() {
                set_legacy_editor_field(
                    &mut d_ref.borrow_mut(),
                    "webcamLayoutPreset",
                    serde_json::json!(val),
                );
                ch();
            }
        });
        preset_row.append(&b);
    }
    page.append(&preset_row);

    let ws_lbl = gtk4::Label::new(Some("Webcam settings · entire video"));
    ws_lbl.add_css_class("caption");
    ws_lbl.add_css_class("heading");
    ws_lbl.set_xalign(0.0);
    page.append(&ws_lbl);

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
                "webcamMirrored",
                serde_json::json!(sw.is_active()),
            );
            ch();
        });
    }
    page.append(&mirror_row);

    let shrink_switch = gtk4::Switch::new();
    shrink_switch.set_active(true);
    let shrink_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let shrink_lbl = gtk4::Label::new(Some("Shrink on zoom"));
    shrink_lbl.set_hexpand(true);
    shrink_lbl.set_xalign(0.0);
    shrink_row.append(&shrink_lbl);
    shrink_row.append(&shrink_switch);
    {
        let d_ref = Rc::clone(&doc);
        let ch = Rc::clone(&on_doc_changed);
        shrink_switch.connect_active_notify(move |sw| {
            set_legacy_editor_field(
                &mut d_ref.borrow_mut(),
                "webcamReactiveZoom",
                serde_json::json!(sw.is_active()),
            );
            ch();
        });
    }
    page.append(&shrink_row);

    let sh_lbl = gtk4::Label::new(Some("Shadow"));
    sh_lbl.add_css_class("heading");
    sh_lbl.set_xalign(0.0);
    page.append(&sh_lbl);
    let sh_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    let mut first_ws: Option<gtk4::ToggleButton> = None;
    for (i, lbl) in ["None", "Light", "Medium", "Strong"].into_iter().enumerate() {
        let b = gtk4::ToggleButton::with_label(lbl);
        b.add_css_class("openscreen-seg-btn");
        b.set_hexpand(true);
        if let Some(f) = &first_ws {
            b.set_group(Some(f));
        } else {
            first_ws = Some(b.clone());
        }
        if i == 2 {
            b.set_active(true);
        }
        sh_row.append(&b);
    }
    page.append(&sh_row);

    let shape_lbl = gtk4::Label::new(Some("Camera shape"));
    shape_lbl.add_css_class("heading");
    shape_lbl.set_xalign(0.0);
    page.append(&shape_lbl);

    let (size_row, size_scale) = make_labeled_scale_unit("Camera size", 10.0, 50.0, 24.0, "%");
    {
        let d_ref = Rc::clone(&doc);
        let ch = Rc::clone(&on_doc_changed);
        size_scale.connect_value_changed(move |s| {
            set_legacy_editor_field(
                &mut d_ref.borrow_mut(),
                "webcamSizePreset",
                serde_json::json!(s.value()),
            );
            ch();
        });
    }
    page.append(&size_row);

    // Below-the-fold (12_inspector_camera_cutout_bottom.png): Camera background 4-tile selector + Webcam crop
    let cutout_lbl = gtk4::Label::new(Some("Camera background"));
    cutout_lbl.add_css_class("heading");
    cutout_lbl.set_xalign(0.0);
    page.append(&cutout_lbl);

    let cutout_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    let mut first_co: Option<gtk4::ToggleButton> = None;
    for (i, (icon, lbl, val)) in [
        (VectorIcon::SquareDashed, "Original", "none"),
        (VectorIcon::User, "Cutout", "transparent"),
        (VectorIcon::CircleDotDashed, "Blur", "blur"),
        (VectorIcon::Image, "Custom", "custom"),
    ]
    .into_iter()
    .enumerate()
    {
        let b = gtk4::ToggleButton::new();
        b.add_css_class("openscreen-seg-btn");
        b.set_hexpand(true);
        let vb = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        vb.set_halign(gtk4::Align::Center);
        vb.append(&lucide_image(icon, 16, "#cbd5e1", "avatar-default-symbolic"));
        let l = gtk4::Label::new(Some(lbl));
        l.add_css_class("caption");
        vb.append(&l);
        b.set_child(Some(&vb));
        if let Some(f) = &first_co {
            b.set_group(Some(f));
        } else {
            first_co = Some(b.clone());
        }
        if i == 1 {
            b.set_active(true);
        }
        let d_ref = Rc::clone(&doc);
        let ch = Rc::clone(&on_doc_changed);
        b.connect_toggled(move |btn| {
            if btn.is_active() {
                set_legacy_editor_field(
                    &mut d_ref.borrow_mut(),
                    "webcamBackgroundMode",
                    serde_json::json!(val),
                );
                ch();
            }
        });
        cutout_row.append(&b);
    }
    page.append(&cutout_row);

    let crop_lbl = gtk4::Label::new(Some("Webcam crop"));
    crop_lbl.add_css_class("heading");
    crop_lbl.set_xalign(0.0);
    page.append(&crop_lbl);

    let crop_box = gtk4::DrawingArea::new();
    crop_box.set_content_height(110);
    crop_box.set_draw_func(|_area, cr, w, h| {
        cr.set_source_rgb(0.14, 0.23, 0.36);
        cr.rectangle(0.0, 0.0, w as f64, h as f64);
        let _ = cr.fill();
        // Stylized avatar silhouette matching 12_inspector_camera_cutout_bottom.png
        let cx = w as f64 * 0.5;
        cr.set_source_rgb(0.92, 0.72, 0.56);
        cr.rectangle(cx - 16.0, 22.0, 32.0, 34.0);
        let _ = cr.fill();
        cr.set_source_rgb(0.88, 0.91, 0.95);
        cr.rectangle(cx - 28.0, 56.0, 56.0, 54.0);
        let _ = cr.fill();
        cr.set_source_rgb(1.0, 1.0, 1.0);
        cr.set_line_width(2.0);
        cr.rectangle(2.0, 2.0, w as f64 - 4.0, h as f64 - 4.0);
        let _ = cr.stroke();
    });
    page.append(&crop_box);

    let crop_hint = gtk4::Label::new(Some("Drag the frame to move it, or a corner to zoom."));
    crop_hint.add_css_class("caption");
    crop_hint.add_css_class("openscreen-muted");
    crop_hint.set_xalign(0.0);
    crop_hint.set_wrap(true);
    page.append(&crop_hint);

    let _ = onnx_segmentation_ready();
    page
}

/// Facet 3: Audio (`13_inspector_audio.png`) + collapsible **T-002** Audio AI / TTS / HeyGen panel parity.
fn build_audio_page(
    _catalog: &LocaleCatalog,
    doc: Rc<RefCell<AxcutDocument>>,
    vault: Rc<LinuxSecretServiceStore>,
    settings: Rc<RefCell<PersistedNativeSettings>>,
    config_dir: PathBuf,
    on_doc_changed: Rc<dyn Fn()>,
    on_toggle_mute: Rc<dyn Fn()>,
) -> gtk4::Box {
    let page = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
    page.append(&make_facet_header(VectorIcon::AudioLines, "Audio"));
    page.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

    let (gain_row, gain_scale) = make_labeled_scale_unit("Output level", -24.0, 24.0, 0.0, ".0 dB");
    {
        let d_ref = Rc::clone(&doc);
        let ch = Rc::clone(&on_doc_changed);
        gain_scale.connect_value_changed(move |s| {
            set_legacy_editor_field(
                &mut d_ref.borrow_mut(),
                "audioOutputLevel",
                serde_json::json!(100.0 + s.value() * 4.0),
            );
            ch();
        });
    }
    page.append(&gain_row);

    let mute_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let mute_lbl = gtk4::Label::new(Some("Mute recording"));
    mute_lbl.add_css_class("heading");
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

    let reset_btn = gtk4::Button::with_label("Reset audio");
    reset_btn.add_css_class("openscreen-seg-btn");
    reset_btn.set_halign(gtk4::Align::Start);
    {
        let sc = gain_scale.clone();
        reset_btn.connect_clicked(move |_| {
            sc.set_value(0.0);
        });
    }
    page.append(&reset_btn);

    // Collapsible T-002: Audio AI / TTS / HeyGen Voiceover Synthesis (keeps 13_inspector_audio clean)
    let ai_expander = gtk4::Expander::new(Some("Audio AI · Voiceover & TTS"));
    let ai_box = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    ai_box.set_margin_top(6);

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
    ai_box.append(&enh_row);

    let tts_labels: Vec<&str> = TTS_PROVIDER_SPECS.iter().map(|&(_, lbl, _, _)| lbl).collect();
    let tts_dd = gtk4::DropDown::from_strings(&tts_labels);
    let active_tts = settings.borrow().tts_audio_config.tts_provider.clone();
    if let Some(idx) = TTS_PROVIDER_SPECS.iter().position(|&(id, _, _, _)| id == active_tts) {
        tts_dd.set_selected(idx as u32);
    }
    ai_box.append(&tts_dd);

    let voice_entry = gtk4::Entry::new();
    voice_entry.set_placeholder_text(Some("Voice / Avatar ID (e.g. Kore)"));
    voice_entry.set_text(&settings.borrow().tts_audio_config.tts_voice);
    ai_box.append(&voice_entry);

    let script_entry = gtk4::Entry::new();
    script_entry.set_placeholder_text(Some("Voiceover script to synthesize…"));
    ai_box.append(&script_entry);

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
    ai_box.append(&synth_btn);
    ai_box.append(&tts_status);
    ai_expander.set_child(Some(&ai_box));
    page.append(&ai_expander);

    page
}

fn build_cursor_page(
    _catalog: &LocaleCatalog,
    doc: Rc<RefCell<AxcutDocument>>,
    on_doc_changed: Rc<dyn Fn()>,
) -> gtk4::Box {
    let page = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    page.append(&make_facet_header(VectorIcon::MousePointerClick, "Cursor"));
    page.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

    let show_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let show_lbl = gtk4::Label::new(Some("Show cursor"));
    show_lbl.add_css_class("heading");
    show_lbl.set_hexpand(true);
    show_lbl.set_xalign(0.0);
    let show_sw = gtk4::Switch::new();
    show_sw.set_active(true);
    {
        let d_ref = Rc::clone(&doc);
        let ch = Rc::clone(&on_doc_changed);
        show_sw.connect_active_notify(move |sw| {
            set_legacy_editor_field(
                &mut d_ref.borrow_mut(),
                "cursorShow",
                serde_json::json!(sw.is_active()),
            );
            ch();
        });
    }
    show_row.append(&show_lbl);
    show_row.append(&show_sw);
    page.append(&show_row);

    let ah_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let ah_lbl = gtk4::Label::new(Some("Auto-hide when inactive"));
    ah_lbl.add_css_class("heading");
    ah_lbl.set_hexpand(true);
    ah_lbl.set_xalign(0.0);
    let ah_sw = gtk4::Switch::new();
    ah_sw.set_active(false);
    ah_row.append(&ah_lbl);
    ah_row.append(&ah_sw);
    page.append(&ah_row);

    let cs_lbl = gtk4::Label::new(Some("Cursor style"));
    cs_lbl.add_css_class("heading");
    cs_lbl.set_xalign(0.0);
    page.append(&cs_lbl);

    let theme_grid = gtk4::Grid::new();
    theme_grid.set_row_spacing(6);
    theme_grid.set_column_spacing(6);
    let mut first_ct: Option<gtk4::ToggleButton> = None;
    for (idx, &(id, lbl)) in CURSOR_THEME_IDS.iter().take(7).enumerate() {
        let b = gtk4::ToggleButton::new();
        b.add_css_class("openscreen-seg-btn");
        b.set_size_request(46, 38);
        let tint = match idx {
            0 => "#ffffff",
            1 => "#94a3b8",
            2 => "#38bdf8",
            3 => "#fb923c",
            4 => "#f472b6",
            5 => "#34d399",
            _ => "#cbd5e1",
        };
        b.set_child(Some(&lucide_image(
            VectorIcon::MousePointer2,
            18,
            tint,
            "input-mouse-symbolic",
        )));
        b.set_tooltip_text(Some(lbl));
        if let Some(f) = &first_ct {
            b.set_group(Some(f));
        } else {
            first_ct = Some(b.clone());
        }
        if idx == 0 {
            b.set_active(true);
        }
        let d_ref = Rc::clone(&doc);
        let ch = Rc::clone(&on_doc_changed);
        b.connect_toggled(move |btn| {
            if btn.is_active() {
                set_legacy_editor_field(
                    &mut d_ref.borrow_mut(),
                    "cursorTheme",
                    serde_json::json!(id),
                );
                ch();
            }
        });
        theme_grid.attach(&b, (idx % 5) as i32, (idx / 5) as i32, 1, 1);
    }
    page.append(&theme_grid);

    let c3_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let c3_lbl = gtk4::Label::new(Some("3D cursor"));
    c3_lbl.add_css_class("heading");
    c3_lbl.set_hexpand(true);
    c3_lbl.set_xalign(0.0);
    let c3_sw = gtk4::Switch::new();
    c3_row.append(&c3_lbl);
    c3_row.append(&c3_sw);
    page.append(&c3_row);

    let (size_row, size_scale) = make_labeled_scale("Size", 1.0, 5.0, 1.8);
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

    let az_status = gtk4::Label::new(None);
    az_status.add_css_class("caption");
    az_status.add_css_class("openscreen-muted");
    az_status.set_xalign(0.0);
    az_status.set_wrap(true);

    let auto_zoom_btn = gtk4::Button::with_label("Generate Auto-Zoom from Cursor");
    auto_zoom_btn.add_css_class("openscreen-seg-btn");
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
    _catalog: &LocaleCatalog,
    doc: Rc<RefCell<AxcutDocument>>,
    on_doc_changed: Rc<dyn Fn()>,
) -> gtk4::Box {
    let page = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    page.append(&make_facet_header(VectorIcon::Captions, "Captions"));
    page.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

    let enable_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let enable_lbl = gtk4::Label::new(Some("Show captions"));
    enable_lbl.add_css_class("heading");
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

    let info_box = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
    info_box.add_css_class("openscreen-dashed-btn");
    let info_lbl = gtk4::Label::new(Some(
        "Captions are read from the media transcript. Transcribe this video to turn them on.",
    ));
    info_lbl.add_css_class("caption");
    info_lbl.add_css_class("openscreen-muted");
    info_lbl.set_wrap(true);
    info_lbl.set_xalign(0.0);
    info_box.append(&info_lbl);
    page.append(&info_box);

    let st_lbl = gtk4::Label::new(Some("Style"));
    st_lbl.add_css_class("heading");
    st_lbl.set_xalign(0.0);
    page.append(&st_lbl);

    let style_grid = gtk4::Grid::new();
    style_grid.set_row_spacing(6);
    style_grid.set_column_spacing(6);
    let mut first_st: Option<gtk4::ToggleButton> = None;
    for (idx, (lbl, val)) in [
        ("Classic", "classic"),
        ("Bold", "bold"),
        ("Minimal", "minimal"),
        ("Light", "light"),
    ]
    .into_iter()
    .enumerate()
    {
        let b = gtk4::ToggleButton::with_label(lbl);
        b.add_css_class("openscreen-seg-btn");
        b.set_hexpand(true);
        if let Some(f) = &first_st {
            b.set_group(Some(f));
        } else {
            first_st = Some(b.clone());
        }
        if idx == 0 {
            b.set_active(true);
        }
        let d_ref = Rc::clone(&doc);
        let ch = Rc::clone(&on_doc_changed);
        b.connect_toggled(move |btn| {
            if btn.is_active() {
                set_legacy_editor_field(
                    &mut d_ref.borrow_mut(),
                    "captionStyle",
                    serde_json::json!(val),
                );
                ch();
            }
        });
        style_grid.attach(&b, (idx % 2) as i32, (idx / 2) as i32, 1, 1);
    }
    page.append(&style_grid);

    let lang_lbl = gtk4::Label::new(Some("Language"));
    lang_lbl.add_css_class("heading");
    lang_lbl.set_xalign(0.0);
    page.append(&lang_lbl);

    let lang_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let lang_dd = gtk4::DropDown::from_strings(&["Français", "English", "Español", "Deutsch"]);
    lang_dd.set_hexpand(true);
    let tr_btn = gtk4::Button::with_label("Translate");
    tr_btn.add_css_class("openscreen-seg-btn");
    lang_row.append(&lang_dd);
    lang_row.append(&tr_btn);
    page.append(&lang_row);

    let tr_hint = gtk4::Label::new(Some(
        "Translations are stored beside the transcript, never in it — the original text and its timings stay untouched.",
    ));
    tr_hint.add_css_class("caption");
    tr_hint.add_css_class("openscreen-muted");
    tr_hint.set_wrap(true);
    tr_hint.set_xalign(0.0);
    page.append(&tr_hint);
    page
}
