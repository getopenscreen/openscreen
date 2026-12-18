//! `FloatingInspector` matching v2.5.0 right panel + 6-icon rail:
//! 1. Composition (`Effects`): Background tabs (Image / Gradient / Color), Animation, Blur, Frame, Padding, Roundness, Shadow, Aspect Ratio
//! 2. Camera (`Layout`): Layout preset, Anchor, Size, Roundness, Mirror webcam, Background Cutout (ONNX segmentation)
//! 3. Audio (`Audio`): Output level, Mute recording, Voice Enhance, Reset audio. Voice creation lives in Transcript.
//! 4. Cursor (`Cursor`): Show cursor, Cursor theme (`CURSOR_THEME_IDS`), Size, Smooth motion, Click bounce, Auto-zoom from `.cursor.json`
//! 5. Transcript (`TranscriptPaneWidget`)
//! 6. Captions: Enable captions, Style preset, Position, Font size
//! + Dynamic Selection pane including **Edit Clip** crop/trim controls.

use std::cell::RefCell;
use std::rc::Rc;

use gtk4::prelude::*;
use openscreen_app::lucide_data::VectorIcon;
use openscreen_app::settings_store::{onnx_segmentation_ready, PersistedNativeSettings, CURSOR_THEME_IDS};
use openscreen_core::document::{AxcutClipCropRegion, AxcutDocument};

use crate::widgets::timeline::{Tool, ToolCallback};
use crate::gpu_surface::resolve_wallpaper_path;
use crate::i18n::LocaleCatalog;
use crate::icons::{cursor_sprite_image, lucide_image};
use crate::ui_state::{
    display_crop, is_recording_muted, set_clip_crop_region, set_legacy_editor_field, InspectorFacet,
    TimelineSelection, FULL_FRAME,
};
use crate::widgets::transcript::TranscriptPaneWidget;

struct CursorControls {
    show_sw: gtk4::Switch,
    auto_hide_sw: gtk4::Switch,
    model3d_sw: gtk4::Switch,
    impact_sw: gtk4::Switch,
    theme_buttons: Vec<(&'static str, gtk4::ToggleButton)>,
    bounce_buttons: Vec<(f64, gtk4::ToggleButton)>,
    size_scale: gtk4::Scale,
    smooth_scale: gtk4::Scale,
    blur_scale: gtk4::Scale,
}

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
    recording_mute: gtk4::Switch,
    cursor_controls: CursorControls,
    pub facet_buttons: Vec<(InspectorFacet, gtk4::ToggleButton)>,
    pub active_facet: Rc<RefCell<InspectorFacet>>,
    doc: Rc<RefCell<AxcutDocument>>,
    locale: Rc<RefCell<LocaleCatalog>>,
    on_doc_changed: Rc<dyn Fn()>,
}

impl FloatingInspectorWidget {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        locale: Rc<RefCell<LocaleCatalog>>,
        doc: Rc<RefCell<AxcutDocument>>,
        settings: Rc<RefCell<PersistedNativeSettings>>,
        on_tool: ToolCallback,
        transcript_pane: TranscriptPaneWidget,
        on_facet_selected: Rc<dyn Fn(InspectorFacet)>,
        on_clear_selection: Rc<dyn Fn()>,
        on_doc_changed: Rc<dyn Fn()>,
        on_toggle_mute: Rc<dyn Fn()>,
    ) -> Self {
        let catalog = &locale.borrow();
        // Exact v2.5.0 geometry: 316px card + 10px gap + 52px rail, anchored top-right (margin_top=19, margin_end=20)
        let root = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
        root.set_margin_top(19);
        root.set_margin_bottom(18);
        root.set_margin_end(20);
        root.set_valign(gtk4::Align::Fill);

        // The card follows the preview height. A fixed height would push
        // the lowest timeline track below the screen on small displays.
        let card_frame = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        card_frame.add_css_class("openscreen-panel");
        card_frame.set_width_request(316);
        card_frame.set_hexpand(true);
        card_frame.set_valign(gtk4::Align::Fill);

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

        // Facet 3: Audio
        let (audio_page, recording_mute) = build_audio_page(
            catalog,
            Rc::clone(&doc),
            Rc::clone(&settings),
            Rc::clone(&on_doc_changed),
            on_toggle_mute,
        );
        stack.add_named(&wrap_scroll(&audio_page), Some(InspectorFacet::Audio.id()));

        // Facet 4: Cursor + Auto-zoom
        let (cursor_page, cursor_controls) =
            build_cursor_page(catalog, Rc::clone(&doc), Rc::clone(&on_doc_changed), on_tool);
        stack.add_named(&wrap_scroll(&cursor_page), Some(InspectorFacet::Cursor.id()));

        // The transcript owns its scroller so that its toolbar stays visible.
        stack.add_named(
            &transcript_pane.root,
            Some(InspectorFacet::Transcript.id()),
        );

        // Facet 6: Captions
        let captions_page = build_captions_page(&transcript_pane, Rc::clone(&doc), Rc::clone(&on_doc_changed), &catalog.locale);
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
                        card_ref.set_width_request(if facet == InspectorFacet::Transcript {
                            456
                        } else {
                            316
                        });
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
            recording_mute,
            cursor_controls,
            facet_buttons,
            active_facet,
            locale: Rc::clone(&locale),
            doc,
            on_doc_changed,
        }
    }

    pub fn scroll_effects_to(&self, fraction: f64) {
        let adj = self.effects_scroll.vadjustment();
        let max_v = (adj.upper() - adj.page_size()).max(0.0);
        adj.set_value(max_v * fraction.clamp(0.0, 1.0));
    }

    pub fn sync_recording_mute(&self, doc: &AxcutDocument) {
        self.recording_mute.set_active(is_recording_muted(doc));
        self.sync_cursor_controls(doc);
    }

    pub fn sync_cursor_controls(&self, doc: &AxcutDocument) {
        let le = doc.legacy_editor.as_ref().and_then(|v| v.as_object());
        let show = le.and_then(|m| m.get("cursorShow")).and_then(|v| v.as_bool()).unwrap_or(true);
        let auto_hide = le.and_then(|m| m.get("cursorAutoHide")).and_then(|v| v.as_bool()).unwrap_or(false);
        let model3d = le
            .and_then(|m| m.get("cursorModel3d").or_else(|| m.get("cursor3d")))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let impact = le.and_then(|m| m.get("cursorClickImpact")).and_then(|v| v.as_bool()).unwrap_or(false);
        let theme = le.and_then(|m| m.get("cursorTheme")).and_then(|v| v.as_str()).unwrap_or("default");
        let size = le.and_then(|m| m.get("cursorSize")).and_then(|v| v.as_f64()).unwrap_or(3.6).clamp(1.5, 6.0);
        let smooth = le
            .and_then(|m| m.get("cursorSmoothing"))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.3)
            .clamp(0.0, 1.0);
        let blur = le
            .and_then(|m| m.get("cursorMotionBlur"))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.35)
            .clamp(0.0, 1.0);
        let bounce = le
            .and_then(|m| m.get("cursorClickBounce"))
            .and_then(|v| v.as_f64().or_else(|| v.as_bool().map(|b| if b { 1.0 } else { 0.0 })))
            .unwrap_or(1.0);

        if self.cursor_controls.show_sw.is_active() != show {
            self.cursor_controls.show_sw.set_active(show);
        }
        if self.cursor_controls.auto_hide_sw.is_active() != auto_hide {
            self.cursor_controls.auto_hide_sw.set_active(auto_hide);
        }
        if self.cursor_controls.model3d_sw.is_active() != model3d {
            self.cursor_controls.model3d_sw.set_active(model3d);
        }
        if self.cursor_controls.impact_sw.is_active() != impact {
            self.cursor_controls.impact_sw.set_active(impact);
        }
        let norm_theme = CURSOR_THEME_IDS
            .iter()
            .find(|(id, _)| *id == theme)
            .map(|(id, _)| *id)
            .unwrap_or("default");
        for &(id, ref btn) in &self.cursor_controls.theme_buttons {
            if id == norm_theme && !btn.is_active() {
                btn.set_active(true);
            }
        }
        for &(lvl, ref btn) in &self.cursor_controls.bounce_buttons {
            if (bounce - lvl).abs() < 0.05 && !btn.is_active() {
                btn.set_active(true);
            }
        }
        if (self.cursor_controls.size_scale.value() - size).abs() > 0.01 {
            self.cursor_controls.size_scale.set_value(size);
        }
        if (self.cursor_controls.smooth_scale.value() - smooth * 100.0).abs() > 0.5 {
            self.cursor_controls.smooth_scale.set_value(smooth * 100.0);
        }
        if (self.cursor_controls.blur_scale.value() - blur * 100.0).abs() > 0.5 {
            self.cursor_controls.blur_scale.set_value(blur * 100.0);
        }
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
        if *self.active_facet.borrow() == InspectorFacet::Transcript {
            self.stack.set_visible_child_name(InspectorFacet::Transcript.id());
            return;
        }
        self.selection_label.set_tooltip_text(None);
        if let Some(sel) = selection {
            match sel {
                TimelineSelection::Clip(clip_id) => {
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
        let (crop, turned) = {
            let doc = self.doc.borrow();
            let Some(clip) = doc.timeline.clips.iter().find(|c| c.id == clip_id) else {
                return;
            };
            (display_crop(clip), clip.rotation == Some(180))
        };
        let fr = self.locale.borrow().locale.starts_with("fr");
        self.selection_label.set_text(if fr { "Modifier le clip" } else { "Edit clip" });
        self.selection_label.set_tooltip_text(Some(clip_id));

        let turn_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let label = gtk4::Label::new(Some("Rotation"));
        label.set_hexpand(true);
        label.set_xalign(0.0);
        let upright = gtk4::ToggleButton::with_label("0°");
        let half_turn = gtk4::ToggleButton::with_label("180°");
        half_turn.set_group(Some(&upright));
        half_turn.set_tooltip_text(Some(if fr {
            "Retourner l’image en conservant la zone recadrée"
        } else {
            "Turn the picture upside down and keep the same crop"
        }));
        upright.set_active(!turned);
        half_turn.set_active(turned);
        turn_row.append(&label);
        turn_row.append(&upright);
        turn_row.append(&half_turn);
        self.selection_body.append(&turn_row);

        let grid = gtk4::Grid::builder()
            .column_homogeneous(true)
            .column_spacing(14)
            .row_spacing(6)
            .build();
        let labels = if fr {
            ["Gauche", "Haut", "Largeur", "Hauteur"]
        } else {
            ["Left", "Top", "Width", "Height"]
        };
        let fields = [crop.x, crop.y, crop.width, crop.height];
        let scales: [gtk4::Scale; 4] = std::array::from_fn(|i| {
            let value = fields[i];
            let (row, scale) = make_labeled_scale_unit(
                labels[i], if i < 2 { 0.0 } else { 1.0 }, if i < 2 { 99.0 } else { 100.0 },
                value * 100.0, "%",
            );
            row.set_hexpand(true);
            grid.attach(&row, (i % 2) as i32, (i / 2) as i32, 1, 1);
            scale
        });
        // A left/top inset on a full frame shortens the visible area. Keep
        // width and height in bounds before rotating or committing the draft.
        for (start, size) in [(0, 2), (1, 3)] {
            let extent = scales[size].clone();
            extent.set_range(1.0, 100.0 - scales[start].value());
            scales[start].connect_value_changed(move |offset| {
                extent.set_range(1.0, 100.0 - offset.value());
            });
        }
        self.selection_body.append(&grid);

        let read = {
            let scales = scales.clone();
            move || {
                let [x, y, width, height] = scales.each_ref().map(|s| s.value() / 100.0);
                AxcutClipCropRegion { x, y, width, height }
            }
        };
        let write = move |r: AxcutClipCropRegion| {
            for (s, n) in scales.iter().zip([r.x, r.y, r.width, r.height]) {
                s.set_value(n * 100.0);
            }
        };
        let on_rotate = read.clone();
        let refresh = write.clone();
        half_turn.connect_toggled(move |_| refresh(on_rotate().rotated(180)));

        let apply = gtk4::Button::with_label(if fr { "Appliquer" } else { "Apply crop" });
        apply.add_css_class("suggested-action");
        let reset = gtk4::Button::with_label(if fr { "Réinitialiser" } else { "Reset crop" });
        let save = {
            let doc = Rc::clone(&self.doc);
            let cid = clip_id.to_string();
            let changed = Rc::clone(&self.on_doc_changed);
            move |region: AxcutClipCropRegion| {
                let turned = half_turn.is_active();
                let applied = set_clip_crop_region(&mut doc.borrow_mut(), &cid, region, turned);
                if applied {
                    write(region.rotated(0));
                    changed();
                }
            }
        };
        let reset_crop = save.clone();
        reset.connect_clicked(move |_| reset_crop(FULL_FRAME));
        apply.connect_clicked(move |_| save(read()));
        let btn_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        btn_row.append(&apply);
        btn_row.append(&reset);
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
        for (idx, (lbl, depth_val)) in [("1.5×", 2u8), ("1.8×", 3), ("2.2×", 4), ("3.5×", 5)]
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

fn make_labeled_scale_decimal(
    label: &str,
    min: f64,
    max: f64,
    initial: f64,
    step: f64,
    unit: &'static str,
) -> (gtk4::Box, gtk4::Scale) {
    let row = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    let hdr = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    let lbl = gtk4::Label::new(Some(label));
    lbl.add_css_class("heading");
    lbl.set_xalign(0.0);
    lbl.set_hexpand(true);
    let val_lbl = gtk4::Label::new(Some(&format!("{initial:.2}{unit}")));
    val_lbl.add_css_class("caption");
    val_lbl.add_css_class("openscreen-muted");
    hdr.append(&lbl);
    hdr.append(&val_lbl);

    let scale = gtk4::Scale::with_range(gtk4::Orientation::Horizontal, min, max, step);
    scale.set_value(initial);
    {
        let vl = val_lbl.clone();
        scale.connect_value_changed(move |s| {
            vl.set_text(&format!("{:.2}{unit}", s.value()));
        });
    }
    row.append(&hdr);
    row.append(&scale);
    (row, scale)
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
        .unwrap_or(openscreen_core::scene::DEFAULT_WALLPAPER)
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

/// Facet 3: Audio (`13_inspector_audio.png`).
fn build_audio_page(
    _catalog: &LocaleCatalog,
    doc: Rc<RefCell<AxcutDocument>>,
    settings: Rc<RefCell<PersistedNativeSettings>>,
    on_doc_changed: Rc<dyn Fn()>,
    on_toggle_mute: Rc<dyn Fn()>,
) -> (gtk4::Box, gtk4::Switch) {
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
        mute_sw.connect_state_set(move |_sw, requested| {
            // Undo, redo and project switches also update the widget.
            let current = is_recording_muted(&doc.borrow());
            if requested != current {
                cb();
            }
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


    (page, mute_sw)
}

fn build_cursor_page(
    _catalog: &LocaleCatalog,
    doc: Rc<RefCell<AxcutDocument>>,
    on_doc_changed: Rc<dyn Fn()>,
    on_tool: ToolCallback,
) -> (gtk4::Box, CursorControls) {
    let page = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    page.append(&make_facet_header(VectorIcon::MousePointerClick, "Cursor"));
    page.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

    let (init_show, init_ah, init_theme, init_3d, init_size, init_smooth, init_blur, init_bounce, init_impact) = {
        let d = doc.borrow();
        let le = d.legacy_editor.as_ref().and_then(|v| v.as_object());
        (
            le.and_then(|m| m.get("cursorShow")).and_then(|v| v.as_bool()).unwrap_or(true),
            le.and_then(|m| m.get("cursorAutoHide")).and_then(|v| v.as_bool()).unwrap_or(false),
            le.and_then(|m| m.get("cursorTheme")).and_then(|v| v.as_str()).unwrap_or("default").to_string(),
            le.and_then(|m| m.get("cursorModel3d").or_else(|| m.get("cursor3d"))).and_then(|v| v.as_bool()).unwrap_or(false),
            le.and_then(|m| m.get("cursorSize")).and_then(|v| v.as_f64()).unwrap_or(3.6).clamp(1.5, 6.0),
            le.and_then(|m| m.get("cursorSmoothing")).and_then(|v| v.as_f64()).unwrap_or(0.3).clamp(0.0, 1.0),
            le.and_then(|m| m.get("cursorMotionBlur")).and_then(|v| v.as_f64()).unwrap_or(0.35).clamp(0.0, 1.0),
            le.and_then(|m| m.get("cursorClickBounce"))
                .and_then(|v| v.as_f64().or_else(|| v.as_bool().map(|b| if b { 1.0 } else { 0.0 })))
                .unwrap_or(1.0),
            le.and_then(|m| m.get("cursorClickImpact")).and_then(|v| v.as_bool()).unwrap_or(false),
        )
    };
    let active_theme = CURSOR_THEME_IDS
        .iter()
        .find(|(id, _)| *id == init_theme.as_str())
        .map(|(id, _)| *id)
        .unwrap_or("default");

    let show_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let show_lbl = gtk4::Label::new(Some("Show cursor"));
    show_lbl.add_css_class("heading");
    show_lbl.set_hexpand(true);
    show_lbl.set_xalign(0.0);
    let show_sw = gtk4::Switch::new();
    show_sw.set_active(init_show);
    {
        let d_ref = Rc::clone(&doc);
        let ch = Rc::clone(&on_doc_changed);
        show_sw.connect_state_set(move |_sw, active| {
            let cur = d_ref
                .borrow()
                .legacy_editor
                .as_ref()
                .and_then(|v| v.get("cursorShow"))
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            if active != cur {
                set_legacy_editor_field(
                    &mut d_ref.borrow_mut(),
                    "cursorShow",
                    serde_json::json!(active),
                );
                ch();
            }
            gtk4::glib::Propagation::Proceed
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
    ah_sw.set_active(init_ah);
    {
        let d_ref = Rc::clone(&doc);
        let ch = Rc::clone(&on_doc_changed);
        ah_sw.connect_state_set(move |_sw, active| {
            let cur = d_ref
                .borrow()
                .legacy_editor
                .as_ref()
                .and_then(|v| v.get("cursorAutoHide"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if active != cur {
                set_legacy_editor_field(
                    &mut d_ref.borrow_mut(),
                    "cursorAutoHide",
                    serde_json::json!(active),
                );
                ch();
            }
            gtk4::glib::Propagation::Proceed
        });
    }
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
    let mut theme_buttons = Vec::new();
    for (idx, &(id, lbl)) in CURSOR_THEME_IDS.iter().enumerate() {
        let b = gtk4::ToggleButton::new();
        b.add_css_class("openscreen-seg-btn");
        b.set_size_request(46, 38);
        if let Some(sprite_img) = cursor_sprite_image(id, "arrow", 22) {
            b.set_child(Some(&sprite_img));
        } else {
            b.set_child(Some(&lucide_image(
                VectorIcon::MousePointer2,
                18,
                "#ffffff",
                "input-mouse-symbolic",
            )));
        }
        b.set_tooltip_text(Some(lbl));
        if let Some(f) = &first_ct {
            b.set_group(Some(f));
        } else {
            first_ct = Some(b.clone());
        }
        if id == active_theme {
            b.set_active(true);
        }
        let d_ref = Rc::clone(&doc);
        let ch = Rc::clone(&on_doc_changed);
        b.connect_toggled(move |btn| {
            if btn.is_active() {
                let cur = d_ref
                    .borrow()
                    .legacy_editor
                    .as_ref()
                    .and_then(|v| v.get("cursorTheme"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("default")
                    .to_string();
                if cur != id {
                    set_legacy_editor_field(
                        &mut d_ref.borrow_mut(),
                        "cursorTheme",
                        serde_json::json!(id),
                    );
                    ch();
                }
            }
        });
        theme_grid.attach(&b, (idx % 5) as i32, (idx / 5) as i32, 1, 1);
        theme_buttons.push((id, b));
    }
    page.append(&theme_grid);

    let c3_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let c3_lbl = gtk4::Label::new(Some("3D cursor"));
    c3_lbl.add_css_class("heading");
    c3_lbl.set_hexpand(true);
    c3_lbl.set_xalign(0.0);
    let c3_sw = gtk4::Switch::new();
    c3_sw.set_active(init_3d);
    {
        let d_ref = Rc::clone(&doc);
        let ch = Rc::clone(&on_doc_changed);
        c3_sw.connect_state_set(move |_sw, active| {
            let cur = d_ref
                .borrow()
                .legacy_editor
                .as_ref()
                .and_then(|v| v.get("cursorModel3d").or_else(|| v.get("cursor3d")))
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if active != cur {
                set_legacy_editor_field(&mut d_ref.borrow_mut(), "cursorModel3d", serde_json::json!(active));
                ch();
            }
            gtk4::glib::Propagation::Proceed
        });
    }
    c3_row.append(&c3_lbl);
    c3_row.append(&c3_sw);
    page.append(&c3_row);

    let (size_row, size_scale) = make_labeled_scale_decimal("Size", 1.5, 6.0, init_size, 0.1, "x");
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

    let (smooth_row, smooth_scale) = make_labeled_scale("Smoothing", 0.0, 100.0, init_smooth * 100.0);
    {
        let d_ref = Rc::clone(&doc);
        let ch = Rc::clone(&on_doc_changed);
        smooth_scale.connect_value_changed(move |s| {
            set_legacy_editor_field(
                &mut d_ref.borrow_mut(),
                "cursorSmoothing",
                serde_json::json!((s.value() / 100.0).clamp(0.0, 1.0)),
            );
            ch();
        });
    }
    page.append(&smooth_row);

    let (blur_row, blur_scale) = make_labeled_scale("Motion blur", 0.0, 100.0, init_blur * 100.0);
    {
        let d_ref = Rc::clone(&doc);
        let ch = Rc::clone(&on_doc_changed);
        blur_scale.connect_value_changed(move |s| {
            set_legacy_editor_field(
                &mut d_ref.borrow_mut(),
                "cursorMotionBlur",
                serde_json::json!((s.value() / 100.0).clamp(0.0, 1.0)),
            );
            ch();
        });
    }
    page.append(&blur_row);

    let bounce_lbl = gtk4::Label::new(Some("Click bounce"));
    bounce_lbl.add_css_class("heading");
    bounce_lbl.set_xalign(0.0);
    page.append(&bounce_lbl);
    let bounce_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    bounce_row.set_homogeneous(true);
    let mut first_bounce: Option<gtk4::ToggleButton> = None;
    let mut bounce_buttons = Vec::new();
    for (lvl, label) in [(0.0, "None"), (1.0, "Light"), (2.0, "Strong")] {
        let b = gtk4::ToggleButton::with_label(label);
        b.add_css_class("openscreen-seg-btn");
        if let Some(f) = &first_bounce {
            b.set_group(Some(f));
        } else {
            first_bounce = Some(b.clone());
        }
        if (init_bounce - lvl).abs() < 0.05 {
            b.set_active(true);
        }
        let d_ref = Rc::clone(&doc);
        let ch = Rc::clone(&on_doc_changed);
        b.connect_toggled(move |btn| {
            if btn.is_active() {
                set_legacy_editor_field(
                    &mut d_ref.borrow_mut(),
                    "cursorClickBounce",
                    serde_json::json!(lvl),
                );
                ch();
            }
        });
        bounce_row.append(&b);
        bounce_buttons.push((lvl, b));
    }
    page.append(&bounce_row);

    let impact_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let impact_lbl = gtk4::Label::new(Some("Click impact"));
    impact_lbl.add_css_class("heading");
    impact_lbl.set_hexpand(true);
    impact_lbl.set_xalign(0.0);
    let impact_sw = gtk4::Switch::new();
    impact_sw.set_active(init_impact);
    {
        let d_ref = Rc::clone(&doc);
        let ch = Rc::clone(&on_doc_changed);
        impact_sw.connect_state_set(move |_sw, active| {
            let cur = d_ref
                .borrow()
                .legacy_editor
                .as_ref()
                .and_then(|v| v.get("cursorClickImpact"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if active != cur {
                set_legacy_editor_field(
                    &mut d_ref.borrow_mut(),
                    "cursorClickImpact",
                    serde_json::json!(active),
                );
                ch();
            }
            gtk4::glib::Propagation::Proceed
        });
    }
    impact_row.append(&impact_lbl);
    impact_row.append(&impact_sw);
    page.append(&impact_row);

    let auto_zoom_btn = gtk4::Button::with_label("Generate Auto-Zoom from Cursor");
    auto_zoom_btn.add_css_class("openscreen-seg-btn");
    auto_zoom_btn.connect_clicked(move |_| on_tool(Tool::AutoZoom, 0.));
    page.append(&auto_zoom_btn);

    (
        page,
        CursorControls {
            show_sw,
            auto_hide_sw: ah_sw,
            model3d_sw: c3_sw,
            impact_sw,
            theme_buttons,
            bounce_buttons,
            size_scale,
            smooth_scale,
            blur_scale,
        },
    )
}

fn build_captions_page(
    transcript: &TranscriptPaneWidget,
    doc: Rc<RefCell<AxcutDocument>>,
    on_doc_changed: Rc<dyn Fn()>,
    locale: &str,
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
    transcript.bind_captions(&enable_sw);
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
                let mut settings = openscreen_core::captions::read_caption_settings(&d_ref.borrow());
                openscreen_core::captions::apply_named_caption_style(&mut settings, val);
                openscreen_core::captions::write_caption_settings(&mut d_ref.borrow_mut(), &settings);
                ch();
            }
        });
        style_grid.attach(&b, (idx % 2) as i32, (idx / 2) as i32, 1, 1);
    }
    page.append(&style_grid);

    // The shared translator requires an external LLM. This release has no
    // consent / credentials workflow for caption translation on Linux.
    let tr_hint = gtk4::Label::new(Some(if locale.starts_with("fr") {
        "La traduction des sous-titres est indisponible dans cette préversion Linux."
    } else {
        "Caption translation is unavailable in this Linux preview."
    }));
    tr_hint.add_css_class("caption");
    tr_hint.add_css_class("openscreen-muted");
    tr_hint.set_wrap(true);
    tr_hint.set_xalign(0.0);
    page.append(&tr_hint);
    page
}
