//! Multi-track `V4Timeline` matching v2.5.0 (`02_editor_dark.png`):
//! - Top toolbar: Left editing tools (Auto-zoom, Split, Add Text, Add Audio, Add Speed, Add Zoom,
//!   Add Trim, Mute) | Center circular Play/Pause + `M:SS.d / M:SS.d` timecode | Right Pan/Zoom hint
//! - Multi-lane `GtkDrawingArea` with rounded track pills, labels, ruler ticks, and `#6c55ff` playhead
//! - Mouse click-to-select pill / click-to-seek / continuous drag scrubbing with zero main-thread stalls.

use std::cell::RefCell;
use std::rc::Rc;

use gtk4::prelude::*;
use openscreen_app::lucide_data::VectorIcon;
use openscreen_core::document::AxcutDocument;

use crate::icons::lucide_image;
use crate::theme::{RgbaColorGtkExt, ThemeTokens};
use crate::ui_state::{
    timeline_span_duration_sec, TimelineSelection, TimelineTrackLane, V4TimelineModel,
};

mod edit;
mod tools;
pub use edit::TimelineEdit;
pub use tools::{tool_callback, Tool, ToolCallback};
pub(super) use tools::attach_audio;

pub struct TimelineCallbacks {
    pub on_tool: ToolCallback,
    pub on_edit: Rc<dyn Fn(TimelineEdit)>,
    pub on_edit_clip: Rc<dyn Fn(String)>,
    pub on_seek: Rc<dyn Fn(f64)>,
    pub on_scrub_state: Rc<dyn Fn(bool)>,
    pub on_select: Rc<dyn Fn(Option<TimelineSelection>)>,
    pub on_toggle_play: Rc<dyn Fn()>,
    pub on_toggle_mute: Rc<dyn Fn()>,
    pub on_split_at: Rc<dyn Fn(f64)>,
    pub on_add_trim: Rc<dyn Fn(f64)>,
    pub on_add_zoom: Rc<dyn Fn(f64)>,
    pub on_add_annotation: Rc<dyn Fn(f64)>,
}

pub struct V4TimelineWidget {
    pub root: gtk4::Box,
    pub drawing_area: gtk4::DrawingArea,
    pub timecode_label: gtk4::Label,
    pub play_btn: gtk4::Button,
    pub mute_btn: gtk4::ToggleButton,
    pub split_btn: gtk4::Button,
    pub trim_btn: gtk4::Button,
    pub zoom_btn: gtk4::Button,
    pub annotate_btn: gtk4::Button,
    doc: Rc<RefCell<AxcutDocument>>,
}

impl V4TimelineWidget {
    pub fn new(
        doc: Rc<RefCell<AxcutDocument>>,
        timeline_sec: Rc<RefCell<f64>>,
        rtl: Rc<RefCell<bool>>,
        tokens: Rc<RefCell<ThemeTokens>>,
        callbacks: TimelineCallbacks,
    ) -> Self {
        let on_edit_clip = callbacks.on_edit_clip;
        let on_seek = callbacks.on_seek;
        let on_scrub_state = callbacks.on_scrub_state;
        let on_select = callbacks.on_select;
        let on_toggle_play = callbacks.on_toggle_play;
        let on_toggle_mute = callbacks.on_toggle_mute;
        let on_split_at = callbacks.on_split_at;
        let on_add_trim = callbacks.on_add_trim;
        let on_add_zoom = callbacks.on_add_zoom;
        let on_add_annotation = callbacks.on_add_annotation;

        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        root.add_css_class("openscreen-timeline");
        root.set_height_request(227);

        // Transport & editing toolbar matching 02_editor_dark.png (exact 50px height)
        let transport = gtk4::CenterBox::new();
        transport.set_height_request(50);
        transport.add_css_class("openscreen-timeline-toolbar");
        transport.set_margin_start(14);
        transport.set_margin_end(14);

        let left_tools = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
        left_tools.set_valign(gtk4::Align::Center);

        let make_tool_btn = |icon: VectorIcon, fallback: &str, tip: &str| {
            let b = gtk4::Button::new();
            b.add_css_class("openscreen-timeline-btn");
            b.set_child(Some(&lucide_image(icon, 16, "#8b95a3", fallback)));
            b.set_tooltip_text(Some(tip));
            b
        };

        let auto_zoom_btn = make_tool_btn(VectorIcon::Wand2, "tools-wizard-symbolic", "Auto-zoom");
        let split_btn = make_tool_btn(
            VectorIcon::Scissors,
            "edit-cut-symbolic",
            "Split clip at playhead",
        );
        {
            let sec_ref = Rc::clone(&timeline_sec);
            let cb = Rc::clone(&on_split_at);
            split_btn.connect_clicked(move |_| cb(*sec_ref.borrow()));
        }

        let annotate_btn = make_tool_btn(
            VectorIcon::MessageSquare,
            "insert-text-symbolic",
            "Add annotation (A)",
        );
        {
            let sec_ref = Rc::clone(&timeline_sec);
            let cb = Rc::clone(&on_add_annotation);
            annotate_btn.connect_clicked(move |_| cb(*sec_ref.borrow()));
        }

        let audio_btn = make_tool_btn(
            VectorIcon::AudioLines,
            "audio-x-generic-symbolic",
            "Import music or a sound effect (M)",
        );
        let speed_btn = make_tool_btn(
            VectorIcon::Clock,
            "preferences-system-time-symbolic",
            "Add speed (S)",
        );

        let zoom_btn = make_tool_btn(
            VectorIcon::ZoomIn,
            "zoom-in-symbolic",
            "Add zoom region (Z)",
        );
        {
            let sec_ref = Rc::clone(&timeline_sec);
            let cb = Rc::clone(&on_add_zoom);
            zoom_btn.connect_clicked(move |_| cb(*sec_ref.borrow()));
        }

        let focus_btn = make_tool_btn(
            VectorIcon::Crosshair,
            "find-location-symbolic",
            "Auto-focus all zooms",
        );
        let layout_btn = make_tool_btn(
            VectorIcon::PanelsTopLeft,
            "view-grid-symbolic",
            "Change layout here (C)",
        );

        for (button, tool) in [
            (&auto_zoom_btn, Tool::AutoZoom),
            (&audio_btn, Tool::Audio),
            (&speed_btn, Tool::Speed),
            (&focus_btn, Tool::AutoFocus),
            (&layout_btn, Tool::Layout),
        ] {
            let sec_ref = Rc::clone(&timeline_sec);
            let dispatch = Rc::clone(&callbacks.on_tool);
            button.connect_clicked(move |_| {
                let sec = *sec_ref.borrow();
                dispatch(tool, sec);
            });
        }

        let trim_btn = make_tool_btn(
            VectorIcon::Eraser,
            "edit-delete-symbolic",
            "Add trim cut (T)",
        );
        {
            let sec_ref = Rc::clone(&timeline_sec);
            let cb = Rc::clone(&on_add_trim);
            trim_btn.connect_clicked(move |_| cb(*sec_ref.borrow()));
        }

        let mute_btn = gtk4::ToggleButton::new();
        mute_btn.add_css_class("openscreen-timeline-btn");
        mute_btn.set_child(Some(&lucide_image(
            VectorIcon::VolumeX,
            15,
            "#8b95a3",
            "audio-volume-muted-symbolic",
        )));
        mute_btn.set_tooltip_text(Some("Mute Recording"));
        mute_btn.set_visible(false);
        {
            let cb = Rc::clone(&on_toggle_mute);
            mute_btn.connect_clicked(move |_| cb());
        }

        let sep1 = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        sep1.add_css_class("openscreen-hud-divider");
        let sep2 = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        sep2.add_css_class("openscreen-hud-divider");

        left_tools.append(&auto_zoom_btn);
        left_tools.append(&sep1);
        left_tools.append(&split_btn);
        left_tools.append(&annotate_btn);
        left_tools.append(&audio_btn);
        left_tools.append(&speed_btn);
        left_tools.append(&zoom_btn);
        left_tools.append(&focus_btn);
        left_tools.append(&layout_btn);
        left_tools.append(&sep2);
        left_tools.append(&trim_btn);
        left_tools.append(&mute_btn);
        transport.set_start_widget(Some(&left_tools));

        // Center: circular Play/Pause + Timecode / Duration
        let center_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 12);
        center_box.set_valign(gtk4::Align::Center);
        let play_btn = gtk4::Button::new();
        play_btn.add_css_class("openscreen-play-circle");
        play_btn.set_child(Some(&lucide_image(
            VectorIcon::Play,
            15,
            "#0a0d12",
            "media-playback-start-symbolic",
        )));
        play_btn.set_tooltip_text(Some("Play / Pause (Space)"));
        {
            let cb = Rc::clone(&on_toggle_play);
            play_btn.connect_clicked(move |_| cb());
        }
        let timecode_label = gtk4::Label::new(Some(&playback_label(&doc.borrow(), 0.)));
        timecode_label.add_css_class("monospace");
        timecode_label.add_css_class("openscreen-timecode");
        center_box.append(&play_btn);
        center_box.append(&timecode_label);
        transport.set_center_widget(Some(&center_box));

        // Right: Pan/Zoom hint matching 02_editor_dark.png
        let hint = gtk4::Label::new(None);
        hint.set_markup(
            "<b>Shift+Scroll</b> <span alpha='65%'>Pan</span>   <b>Ctrl+Scroll</b> <span alpha='65%'>Zoom</span>",
        );
        hint.add_css_class("caption");
        hint.set_valign(gtk4::Align::Center);
        transport.set_end_widget(Some(&hint));

        root.append(&transport);

        let drawing_area = gtk4::DrawingArea::new();
        drawing_area.set_hexpand(true);
        drawing_area.set_vexpand(true);
        drawing_area.set_content_height(177);
        drawing_area.set_focusable(true);
        let movement = Rc::new(RefCell::new(None::<edit::Drag>));
        let clip_selection = Rc::new(RefCell::new(None::<String>));

        {
            let doc_ref = Rc::clone(&doc);
            let sec_ref = Rc::clone(&timeline_sec);
            let rtl_ref = Rc::clone(&rtl);
            let tok_ref = Rc::clone(&tokens);
            let movement = Rc::clone(&movement);
            drawing_area.set_draw_func(move |_area, cr, width, height| {
                let tok = *tok_ref.borrow();
                let model = V4TimelineModel::build(
                    &doc_ref.borrow(),
                    *sec_ref.borrow(),
                    width as f64,
                    *rtl_ref.borrow(),
                    1.0,
                );
                draw_timeline_cairo(cr, width as f64, height as f64, &model, &tok);
                if let Some(drag) = movement.borrow().as_ref() {
                    drag.draw(&model, cr, width as f64);
                }
            });
        }

        // Click to select pill or seek playhead
        let click = gtk4::GestureClick::new();
        {
            let doc_ref = Rc::clone(&doc);
            let sec_ref = Rc::clone(&timeline_sec);
            let rtl_ref = Rc::clone(&rtl);
            let area_ref = drawing_area.clone();
            let tc_ref = timecode_label.clone();
            let seek_cb = Rc::clone(&on_seek);
            let edit_clip_cb = Rc::clone(&on_edit_clip);
            let selected = Rc::clone(&clip_selection);
            click.connect_pressed(move |_gesture, n_press, x, y| {
                area_ref.grab_focus();
                selected.replace(None);
                let width = area_ref.width() as f64;
                let doc_b = doc_ref.borrow();
                let mut model = V4TimelineModel::build(
                    &doc_b,
                    *sec_ref.borrow(),
                    width,
                    *rtl_ref.borrow(),
                    1.0,
                );
                fit_lanes(&mut model, f64::from(area_ref.height()));
                if let Some(pill) = model.hit_test_pill(x, y) {
                    let mut open_clip_modal: Option<String> = None;
                    let sel = match pill.lane {
                        TimelineTrackLane::Clip => {
                            selected.replace(Some(pill.id.clone()));
                            let hit_pencil = x >= pill.x + 8.0 && x <= pill.x + 40.0;
                            if n_press == 2 || hit_pencil {
                                open_clip_modal = Some(pill.id.clone());
                            }
                            TimelineSelection::Clip(pill.id.clone())
                        }
                        TimelineTrackLane::Zoom => TimelineSelection::Zoom(pill.id.clone()),
                        TimelineTrackLane::Trim => TimelineSelection::Trim(pill.id.clone()),
                        TimelineTrackLane::Speed => TimelineSelection::Speed(
                            pill.id
                                .trim_start_matches("speed_")
                                .parse()
                                .unwrap_or_default(),
                        ),
                        TimelineTrackLane::Annotation => {
                            TimelineSelection::Annotation(pill.id.clone())
                        }
                        TimelineTrackLane::AudioTrack => {
                            TimelineSelection::AudioTrack(pill.id.clone())
                        }
                        TimelineTrackLane::Layout => {
                            TimelineSelection::LayoutRegion(pill.id.clone())
                        }
                    };
                    drop(doc_b);
                    on_select(Some(sel));
                    if let Some(cid) = open_clip_modal {
                        edit_clip_cb(cid);
                    }
                } else {
                    let next_sec = model.sec_from_x(x, width);
                    drop(doc_b);
                    *sec_ref.borrow_mut() = next_sec;
                    tc_ref.set_text(&playback_label(&doc_ref.borrow(), next_sec));
                    on_select(None);
                    seek_cb(next_sec);
                }
                area_ref.queue_draw();
            });
        }
        drawing_area.add_controller(click);
        let key = gtk4::EventControllerKey::new();
        {
            let selected = Rc::clone(&clip_selection);
            let edit = Rc::clone(&callbacks.on_edit);
            key.connect_key_pressed(move |_, key, _, mods| {
                use gtk4::{gdk, glib::Propagation};
                let Some(id) = selected.borrow().clone() else {
                    return Propagation::Proceed;
                };
                match key {
                    gdk::Key::Delete | gdk::Key::KP_Delete => {
                        selected.replace(None);
                        edit(TimelineEdit::Delete(id));
                    }
                    gdk::Key::d | gdk::Key::D if mods.contains(gdk::ModifierType::CONTROL_MASK) => {
                        edit(TimelineEdit::Duplicate(id));
                    }
                    _ => return Propagation::Proceed,
                }
                Propagation::Stop
            });
        }
        drawing_area.add_controller(key);
        let context = gtk4::GestureClick::new();
        context.set_button(3);
        {
            let area = drawing_area.clone();
            let edit = Rc::clone(&callbacks.on_edit);
            let edit_clip_ctx = Rc::clone(&on_edit_clip);
            let doc = Rc::clone(&doc);
            let rtl = Rc::clone(&rtl);
            context.connect_pressed(move |_, _, x, y| {
                let mut model = V4TimelineModel::build(
                    &doc.borrow(),
                    0.,
                    area.width() as f64,
                    *rtl.borrow(),
                    1.,
                );
                fit_lanes(&mut model, area.height() as f64);
                let Some(p) = model
                    .hit_test_pill(x, y)
                    .filter(|p| p.lane == TimelineTrackLane::Clip)
                else {
                    return;
                };
                let menu = gtk4::Popover::new();
                menu.set_parent(&area);
                menu.set_pointing_to(Some(&gtk4::gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
                let buttons = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
                {
                    let edit_btn = gtk4::Button::with_label("Edit clip…");
                    edit_btn.add_css_class("flat");
                    let id = p.id.clone();
                    let cb = Rc::clone(&edit_clip_ctx);
                    let weak = menu.downgrade();
                    edit_btn.connect_clicked(move |_| {
                        if let Some(menu) = weak.upgrade() {
                            menu.popdown();
                        }
                        cb(id.clone());
                    });
                    buttons.append(&edit_btn);
                }
                for (title, duplicate) in [("Duplicate   Ctrl+D", true), ("Delete   Del", false)] {
                    let b = gtk4::Button::with_label(title);
                    b.add_css_class("flat");
                    let id = p.id.clone();
                    let edit = Rc::clone(&edit);
                    let weak = menu.downgrade();
                    b.connect_clicked(move |_| {
                        if let Some(menu) = weak.upgrade() {
                            menu.popdown();
                        }
                        edit(if duplicate {
                            TimelineEdit::Duplicate(id.clone())
                        } else {
                            TimelineEdit::Delete(id.clone())
                        });
                    });
                    buttons.append(&b);
                }
                menu.set_child(Some(&buttons));
                menu.connect_closed(|menu| menu.unparent());
                menu.popup();
            });
        }
        drawing_area.add_controller(context);

        // Drag gesture for continuous 60+ FPS playhead scrubbing (zero a11y/tree rebuilds!)
        let drag = gtk4::GestureDrag::new();
        let drag_start_x = Rc::new(RefCell::new(0.0_f64));
        {
            let sx = Rc::clone(&drag_start_x);
            let scrub_cb = Rc::clone(&on_scrub_state);
            let movement = Rc::clone(&movement);
            let doc = Rc::clone(&doc);
            let rtl = Rc::clone(&rtl);
            let area = drawing_area.clone();
            drag.connect_drag_begin(move |_g, start_x, start_y| {
                *sx.borrow_mut() = start_x;
                let mut model = V4TimelineModel::build(
                    &doc.borrow(),
                    0.,
                    area.width() as f64,
                    *rtl.borrow(),
                    1.,
                );
                fit_lanes(&mut model, area.height() as f64);
                movement.replace(
                    model
                        .hit_test_pill(start_x, start_y)
                        .and_then(|p| edit::Drag::new(p, start_x)),
                );
                scrub_cb(true);
            });
        }
        {
            let sx = Rc::clone(&drag_start_x);
            let doc_ref = Rc::clone(&doc);
            let sec_ref = Rc::clone(&timeline_sec);
            let rtl_ref = Rc::clone(&rtl);
            let area_ref = drawing_area.clone();
            let tc_ref = timecode_label.clone();
            let seek_cb = Rc::clone(&on_seek);
            let movement = Rc::clone(&movement);
            drag.connect_drag_update(move |_g, offset_x, _offset_y| {
                if let Some(target) = movement.borrow_mut().as_mut() {
                    target.delta = offset_x;
                    area_ref.queue_draw();
                    return;
                }
                let width = area_ref.width() as f64;
                let cur_x = *sx.borrow() + offset_x;
                let next_sec = {
                    let d = doc_ref.borrow();
                    let dur = timeline_span_duration_sec(&d).max(1.0);
                    let usable_w = (width - 36.0).max(120.0);
                    let raw_frac = ((cur_x - 18.0) / usable_w).clamp(0.0, 1.0);
                    let frac = if *rtl_ref.borrow() {
                        1.0 - raw_frac
                    } else {
                        raw_frac
                    };
                    frac * dur
                };
                *sec_ref.borrow_mut() = next_sec;
                tc_ref.set_text(&playback_label(&doc_ref.borrow(), next_sec));
                seek_cb(next_sec);
                area_ref.queue_draw();
            });
        }
        {
            let scrub_cb = Rc::clone(&on_scrub_state);
            let doc = Rc::clone(&doc);
            let rtl = Rc::clone(&rtl);
            let area = drawing_area.clone();
            let on_edit = callbacks.on_edit;
            drag.connect_drag_end(move |_g, ox, _oy| {
                scrub_cb(false);
                if let Some(mut action) = movement.take() {
                    let width = area.width() as f64;
                    let model = V4TimelineModel::build(&doc.borrow(), 0., width, *rtl.borrow(), 1.);
                    action.delta = ox;
                    if let Some(op) = action.apply(&model, width) {
                        on_edit(op);
                    }
                    area.queue_draw();
                }
            });
        }
        drawing_area.add_controller(drag);

        root.append(&drawing_area);

        Self {
            root,
            drawing_area,
            timecode_label,
            play_btn,
            mute_btn,
            split_btn,
            trim_btn,
            zoom_btn,
            annotate_btn,
            doc,
        }
    }

    pub fn set_play_button_icon(&self, playing: bool, dark: bool) {
        let fg = if dark { "#0a0d12" } else { "#ffffff" };
        self.play_btn.set_child(Some(&lucide_image(
            if playing {
                VectorIcon::Pause
            } else {
                VectorIcon::Play
            },
            15,
            fg,
            if playing {
                "media-playback-pause-symbolic"
            } else {
                "media-playback-start-symbolic"
            },
        )));
    }

    pub fn refresh(&self, sec: f64, playing: bool) {
        self.timecode_label
            .set_text(&playback_label(&self.doc.borrow(), sec));
        let dark = libadwaita::StyleManager::default().is_dark();
        self.set_play_button_icon(playing, dark);
        self.drawing_area.queue_draw();
    }

    /// Lightweight playhead-only redraw used during live 60fps playback / scrub without touching buttons.
    pub fn refresh_playhead_fast(&self, sec: f64) {
        self.timecode_label
            .set_text(&playback_label(&self.doc.borrow(), sec));
        self.drawing_area.queue_draw();
    }
}

// Keep Cairo drawing and pointer hit testing in the same lane coordinates.
// Only reduce gaps and lane heights. Ruler glyphs stay at native resolution.
fn lane_count(model: &V4TimelineModel) -> u32 {
    if model
        .pills
        .iter()
        .any(|p| p.lane == TimelineTrackLane::Layout)
    {
        6
    } else {
        5
    }
}

fn fit_lanes(model: &mut V4TimelineModel, height: f64) -> (f64, f64) {
    let scale = ((height - 177.) / (342. - 177.)).clamp(0., 1.);
    let count = f64::from(lane_count(model));
    let top = 38. + 52. * scale;
    let step = (18. + 11. * scale) * 5. / count;
    for pill in &mut model.pills {
        if pill.lane == TimelineTrackLane::Clip {
            pill.y = top + step * count + scale * 5.;
            pill.height = 34. + 32. * scale;
        } else {
            let lane = ((pill.y - 90.) / 29.).round();
            pill.y = top + lane * step;
            pill.height = (16. + 6. * scale).min(step - 1.);
        }
    }
    (top, step)
}

pub fn draw_timeline_cairo(
    cr: &gtk4::cairo::Context,
    width: f64,
    height: f64,
    model: &V4TimelineModel,
    tok: &ThemeTokens,
) {
    let is_light = tok.bg.r > 0.5;
    let (br, bg, bb, ba) = if is_light {
        (0.98, 0.985, 0.992, 1.0)
    } else {
        (0.062, 0.074, 0.102, 1.0)
    };
    cr.set_source_rgba(br, bg, bb, ba);
    cr.rectangle(0.0, 0.0, width, height);
    let _ = cr.fill();

    // Subtle top rule separating toolbar & ruler
    let (rr, rg, rb, ra) = tok.shell_rule.to_cairo_tuple();
    cr.set_source_rgba(rr, rg, rb, ra);
    cr.set_line_width(1.0);
    cr.move_to(0.0, 0.5);
    cr.line_to(width, 0.5);
    let _ = cr.stroke();

    // Ruler ticks (major every 1s + 5 minor sub-ticks per major interval) matching 02_editor_dark.png
    let (mr, mg, mb, ma) = tok.muted.to_cairo_tuple();
    let margin_x = 20.0;
    let usable_w = (width - margin_x * 2.0).max(120.0);
    let major_ticks = (model.duration_sec.round() as usize).clamp(4, 24);
    let minor_per_major = 5usize;

    cr.set_line_width(1.0);
    for i in 0..=major_ticks {
        let frac = i as f64 / major_ticks as f64;
        let tx = margin_x + frac * usable_w;
        cr.set_source_rgba(mr, mg, mb, ma * 0.45);
        cr.move_to(tx, 10.0);
        cr.line_to(tx, 18.0);
        let _ = cr.stroke();

        // 4 interior minor ticks between major i and i+1
        if i < major_ticks {
            cr.set_source_rgba(mr, mg, mb, ma * 0.24);
            for m_idx in 1..minor_per_major {
                let mf = (i as f64 + m_idx as f64 / minor_per_major as f64) / major_ticks as f64;
                let mx = margin_x + mf * usable_w;
                cr.move_to(mx, 10.0);
                cr.line_to(mx, 14.0);
                let _ = cr.stroke();
            }
        }
    }

    // Ruler timestamp labels (`0:00` .. `0:12`)
    cr.select_font_face(
        "Monospace",
        gtk4::cairo::FontSlant::Normal,
        gtk4::cairo::FontWeight::Normal,
    );
    cr.set_font_size(10.5);
    cr.set_source_rgba(mr, mg, mb, ma * 0.80);
    for i in 0..=major_ticks {
        let frac = i as f64 / major_ticks as f64;
        let tx = margin_x + frac * usable_w;
        let sec = (if model.rtl { 1.0 - frac } else { frac }) * model.duration_sec;
        let mins = (sec / 60.0).floor() as u64;
        let rem = (sec % 60.0).round() as u64;
        let lbl = format!("{mins}:{rem:02}");
        let lx = if i == 0 {
            (tx - 10.0).max(4.0)
        } else if i == major_ticks {
            (tx - 24.0).min(width - 28.0)
        } else {
            tx - 12.0
        };
        cr.move_to(lx, 32.0);
        let _ = cr.show_text(&lbl);
    }

    // Subtle track lane strips behind Annotations / Speed / Trim / Zoom / Audio
    let mut fitted = model.clone();
    let (top, step) = fit_lanes(&mut fitted, height);
    let model = &fitted;
    for lane in 0..lane_count(model) {
        let ly = top + f64::from(lane) * step;
        if is_light {
            cr.set_source_rgba(0.945, 0.955, 0.972, 1.0);
        } else {
            cr.set_source_rgba(0.088, 0.102, 0.138, 0.85);
        }
        rounded_rect_path(cr, margin_x, ly - 1.0, usable_w, step - 2.0, 6.0);
        let _ = cr.fill();
    }

    // Empty audio prompt centered in audio lane when no external audio tracks exist
    let has_audio_pill = model
        .pills
        .iter()
        .any(|p| p.lane == TimelineTrackLane::AudioTrack);
    if !has_audio_pill {
        cr.select_font_face(
            "Sans",
            gtk4::cairo::FontSlant::Normal,
            gtk4::cairo::FontWeight::Normal,
        );
        cr.set_font_size(11.5);
        cr.set_source_rgba(mr, mg, mb, ma * 0.72);
        let prompt = "Audio";
        if let Ok(ext) = cr.text_extents(prompt) {
            cr.move_to((width - ext.width()) * 0.5, top + step * 4.5 + 2.0);
            let _ = cr.show_text(prompt);
        }
    }

    // Track lanes with gradient pills, icons & crisp labels
    cr.select_font_face(
        "Sans",
        gtk4::cairo::FontSlant::Normal,
        gtk4::cairo::FontWeight::Bold,
    );
    cr.set_font_size(11.5);

    for pill in &model.pills {
        if pill.lane == TimelineTrackLane::Zoom {
            // Soft feathered blue ramp tails on left & right of Zoom pill
            let tail = 88.0_f64.min(pill.x - margin_x).max(0.0);
            if tail > 4.0 {
                let lg = gtk4::cairo::LinearGradient::new(pill.x - tail, 0.0, pill.x, 0.0);
                lg.add_color_stop_rgba(0.0, 0.23, 0.51, 0.96, 0.0);
                lg.add_color_stop_rgba(1.0, 0.23, 0.51, 0.96, 0.18);
                let _ = cr.set_source(&lg);
                cr.rectangle(pill.x - tail, pill.y + 4.0, tail, pill.height - 8.0);
                let _ = cr.fill();
            }
            let rtail = 88.0_f64
                .min((width - margin_x) - (pill.x + pill.width))
                .max(0.0);
            if rtail > 4.0 {
                let rg = gtk4::cairo::LinearGradient::new(
                    pill.x + pill.width,
                    0.0,
                    pill.x + pill.width + rtail,
                    0.0,
                );
                rg.add_color_stop_rgba(0.0, 0.23, 0.51, 0.96, 0.18);
                rg.add_color_stop_rgba(1.0, 0.23, 0.51, 0.96, 0.0);
                let _ = cr.set_source(&rg);
                cr.rectangle(pill.x + pill.width, pill.y + 4.0, rtail, pill.height - 8.0);
                let _ = cr.fill();
            }
        }

        let radius = if pill.lane == TimelineTrackLane::Clip {
            10.0
        } else {
            6.0_f64.min(pill.height * 0.45).min(pill.width * 0.45)
        };
        rounded_rect_path(cr, pill.x, pill.y, pill.width, pill.height, radius);

        if pill.lane == TimelineTrackLane::Clip {
            let g = gtk4::cairo::LinearGradient::new(pill.x, pill.y, pill.x, pill.y + pill.height);
            g.add_color_stop_rgb(0.0, 0.36, 0.84, 0.60);
            g.add_color_stop_rgb(1.0, 0.16, 0.69, 0.48);
            let _ = cr.set_source(&g);
            let _ = cr.fill_preserve();
            cr.set_source_rgba(0.45, 0.94, 0.70, 0.55);
            cr.set_line_width(1.0);
            let _ = cr.stroke();

            // Circular dark pencil badge + duration label (`0:06.0`) matching 02_editor_dark.png
            let badge_cx = pill.x + 24.0;
            let badge_cy = pill.y + (pill.height * 0.5).min(24.0);
            if is_light {
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.92);
            } else {
                cr.set_source_rgba(0.07, 0.10, 0.14, 0.82);
            }
            cr.arc(badge_cx, badge_cy, 13.0, 0.0, std::f64::consts::TAU);
            let _ = cr.fill();

            // Tiny diagonal pencil stroke inside badge
            if is_light {
                cr.set_source_rgba(0.10, 0.14, 0.20, 0.90);
            } else {
                cr.set_source_rgba(0.92, 0.96, 0.98, 0.90);
            }
            cr.set_line_width(1.5);
            cr.move_to(badge_cx - 4.0, badge_cy + 4.0);
            cr.line_to(badge_cx + 4.0, badge_cy - 4.0);
            let _ = cr.stroke();

            if pill.width > 64.0 {
                cr.set_source_rgba(0.04, 0.07, 0.10, 0.92);
                cr.select_font_face(
                    "Sans",
                    gtk4::cairo::FontSlant::Normal,
                    gtk4::cairo::FontWeight::Normal,
                );
                cr.set_font_size(12.0);
                cr.move_to(pill.x + 44.0, badge_cy + 4.0);
                let _ = cr.show_text(&pill.label);
            }
            continue;
        }

        let (c_top, c_bot) = match pill.lane {
            TimelineTrackLane::Annotation => ((0.992, 0.824, 0.471), (0.984, 0.757, 0.200)),
            TimelineTrackLane::Speed => ((1.000, 0.690, 0.471), (0.984, 0.580, 0.255)),
            TimelineTrackLane::Trim => ((0.996, 0.596, 0.584), (0.976, 0.455, 0.455)),
            TimelineTrackLane::Zoom => ((0.439, 0.647, 0.988), (0.247, 0.518, 0.965)),
            TimelineTrackLane::AudioTrack => ((0.16, 0.72, 0.52), (0.09, 0.58, 0.40)),
            TimelineTrackLane::Layout => ((0.55, 0.62, 0.72), (0.42, 0.49, 0.59)),
            TimelineTrackLane::Clip => ((0.36, 0.84, 0.60), (0.16, 0.69, 0.48)),
        };
        let g = gtk4::cairo::LinearGradient::new(pill.x, pill.y, pill.x, pill.y + pill.height);
        g.add_color_stop_rgb(0.0, c_top.0, c_top.1, c_top.2);
        g.add_color_stop_rgb(1.0, c_bot.0, c_bot.1, c_bot.2);
        let _ = cr.set_source(&g);
        let _ = cr.fill();

        if pill.width > 34.0 {
            cr.set_source_rgba(0.06, 0.08, 0.11, 0.94);
            cr.select_font_face(
                "Sans",
                gtk4::cairo::FontSlant::Normal,
                gtk4::cairo::FontWeight::Bold,
            );
            cr.set_font_size(11.0);
            let _ = cr.save();
            cr.rectangle(
                pill.x + 6.0,
                pill.y,
                (pill.width - 10.0).max(0.0),
                pill.height,
            );
            cr.clip();
            cr.move_to(pill.x + 12.0, pill.y + pill.height * 0.5 + 4.0);
            let _ = cr.show_text(&pill.label);
            let _ = cr.restore();
        }
    }

    // Bottom horizontal scrollbar track (vertical lilac gradient matching 02_editor_dark.png y=876..889)
    let sb_y = height - (height * 0.07).clamp(12.0, 23.0);
    let sg = gtk4::cairo::LinearGradient::new(margin_x, sb_y, margin_x, sb_y + 13.0);
    sg.add_color_stop_rgb(0.0, 0.553, 0.545, 0.761);
    sg.add_color_stop_rgb(1.0, 0.439, 0.408, 0.690);
    let _ = cr.set_source(&sg);
    rounded_rect_path(
        cr,
        margin_x,
        sb_y,
        usable_w,
        (height * 0.038).min(13.0),
        3.0,
    );
    let _ = cr.fill();

    // Playhead (#6c55ff) with rounded top cap handle
    let px = model.playhead_x(width);
    let (pr, pg, pb, pa) = tok.playhead.to_cairo_tuple();
    cr.set_source_rgba(pr, pg, pb, pa);
    rounded_rect_path(cr, px - 6.0, 2.0, 12.0, 14.0, 4.0);
    let _ = cr.fill();
    cr.set_line_width(1.6);
    cr.move_to(px, 14.0);
    cr.line_to(px, height - 18.0);
    let _ = cr.stroke();
}

fn rounded_rect_path(cr: &gtk4::cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let deg = std::f64::consts::PI / 180.0;
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -90.0 * deg, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, 90.0 * deg);
    cr.arc(x + r, y + h - r, r, 90.0 * deg, 180.0 * deg);
    cr.arc(x + r, y + r, r, 180.0 * deg, 270.0 * deg);
    cr.close_path();
}

/// Render a `V4TimelineModel` into a `gtk4::Snapshot` using `append_cairo` (verified under Xvfb).
pub fn snapshot_timeline(
    model: &V4TimelineModel,
    tok: &ThemeTokens,
    width: f32,
    height: f32,
) -> gtk4::Snapshot {
    let snapshot = gtk4::Snapshot::new();
    let bounds = gtk4::graphene::Rect::new(0.0, 0.0, width, height);
    let cr = snapshot.append_cairo(&bounds);
    draw_timeline_cairo(&cr, width as f64, height as f64, model, tok);
    snapshot
}

// Keep the raw ruler for cut handles, while the transport and Transcript
// both display the length and position of the final edited programme.
fn playback_label(doc: &AxcutDocument, raw_sec: f64) -> String {
    let (at, total) = openscreen_core::audio_live::transport_times(doc, raw_sec);
    format!("{} / {}", format_timecode(at), format_timecode(total))
}

fn format_timecode(sec: f64) -> String {
    let s = sec.max(0.0);
    let mins = (s / 60.0).floor() as u64;
    let rem = s - (mins as f64) * 60.0;
    format!("{mins}:{rem:04.1}")
}
