//! Multi-track `V4Timeline` matching v2.5.0 (`02_editor_dark.png`):
//! - Top toolbar: Left editing tools (Auto-zoom, Split, Add Text, Add Audio, Add Speed, Add Zoom,
//!   Add Trim, Mute) | Center circular Play/Pause + `M:SS.d / M:SS.d` timecode | Right Pan/Zoom hint
//! - Multi-lane `GtkDrawingArea` with rounded track pills, labels, ruler ticks, and `#6c55ff` playhead
//! - Mouse click-to-select pill / click-to-seek / continuous drag scrubbing with zero main-thread stalls.

use std::cell::RefCell;
use std::rc::Rc;

use gtk4::prelude::*;
use openscreen_app::lucide_data::VectorIcon;
use openscreen_core::audio_live::edited_timeline_duration_sec;
use openscreen_core::document::AxcutDocument;

use crate::icons::lucide_image;
use crate::theme::{RgbaColorGtkExt, ThemeTokens};
use crate::ui_state::{TimelineSelection, TimelineTrackLane, V4TimelineModel};

pub struct TimelineCallbacks {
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
        let on_seek = callbacks.on_seek;
        let on_scrub_state = callbacks.on_scrub_state;
        let on_select = callbacks.on_select;
        let on_toggle_play = callbacks.on_toggle_play;
        let on_toggle_mute = callbacks.on_toggle_mute;
        let on_split_at = callbacks.on_split_at;
        let on_add_trim = callbacks.on_add_trim;
        let on_add_zoom = callbacks.on_add_zoom;
        let on_add_annotation = callbacks.on_add_annotation;

        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        root.add_css_class("openscreen-timeline");
        root.set_height_request(268);

        // Transport & editing toolbar matching 02_editor_dark.png
        let transport = gtk4::CenterBox::new();
        transport.set_margin_start(12);
        transport.set_margin_end(12);
        transport.set_margin_top(6);

        let left_tools = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);

        let split_btn = gtk4::Button::new();
        split_btn.add_css_class("openscreen-timeline-btn");
        split_btn.set_child(Some(&lucide_image(
            VectorIcon::Scissors,
            15,
            "#8b95a3",
            "edit-cut-symbolic",
        )));
        split_btn.set_tooltip_text(Some("Split clip at playhead"));
        {
            let sec_ref = Rc::clone(&timeline_sec);
            let cb = Rc::clone(&on_split_at);
            split_btn.connect_clicked(move |_| cb(*sec_ref.borrow()));
        }

        let annotate_btn = gtk4::Button::new();
        annotate_btn.add_css_class("openscreen-timeline-btn");
        annotate_btn.set_child(Some(&lucide_image(
            VectorIcon::MessageSquare,
            15,
            "#8b95a3",
            "insert-text-symbolic",
        )));
        annotate_btn.set_tooltip_text(Some("Add annotation (A)"));
        {
            let sec_ref = Rc::clone(&timeline_sec);
            let cb = Rc::clone(&on_add_annotation);
            annotate_btn.connect_clicked(move |_| cb(*sec_ref.borrow()));
        }

        let zoom_btn = gtk4::Button::new();
        zoom_btn.add_css_class("openscreen-timeline-btn");
        zoom_btn.set_child(Some(&lucide_image(
            VectorIcon::ZoomIn,
            15,
            "#8b95a3",
            "zoom-in-symbolic",
        )));
        zoom_btn.set_tooltip_text(Some("Add zoom region (Z)"));
        {
            let sec_ref = Rc::clone(&timeline_sec);
            let cb = Rc::clone(&on_add_zoom);
            zoom_btn.connect_clicked(move |_| cb(*sec_ref.borrow()));
        }

        let trim_btn = gtk4::Button::new();
        trim_btn.add_css_class("openscreen-timeline-btn");
        trim_btn.set_child(Some(&lucide_image(
            VectorIcon::Eraser,
            15,
            "#8b95a3",
            "edit-delete-symbolic",
        )));
        trim_btn.set_tooltip_text(Some("Add trim cut (T)"));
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
        {
            let cb = Rc::clone(&on_toggle_mute);
            mute_btn.connect_clicked(move |_| cb());
        }

        left_tools.append(&split_btn);
        left_tools.append(&annotate_btn);
        left_tools.append(&zoom_btn);
        left_tools.append(&trim_btn);
        left_tools.append(&mute_btn);
        transport.set_start_widget(Some(&left_tools));

        // Center: circular Play/Pause + Timecode / Duration
        let center_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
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
        let total_dur = edited_timeline_duration_sec(&doc.borrow());
        let timecode_label = gtk4::Label::new(Some(&format!(
            "{} / {}",
            format_timecode(0.0),
            format_timecode(total_dur)
        )));
        timecode_label.add_css_class("monospace");
        center_box.append(&play_btn);
        center_box.append(&timecode_label);
        transport.set_center_widget(Some(&center_box));

        // Right: Pan/Zoom hint
        let hint = gtk4::Label::new(Some("Shift+Scroll Pan · Ctrl+Scroll Zoom"));
        hint.add_css_class("caption");
        hint.add_css_class("openscreen-muted");
        transport.set_end_widget(Some(&hint));

        root.append(&transport);

        let drawing_area = gtk4::DrawingArea::new();
        drawing_area.set_hexpand(true);
        drawing_area.set_vexpand(true);
        drawing_area.set_content_height(220);

        {
            let doc_ref = Rc::clone(&doc);
            let sec_ref = Rc::clone(&timeline_sec);
            let rtl_ref = Rc::clone(&rtl);
            let tok_ref = Rc::clone(&tokens);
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
            click.connect_pressed(move |_gesture, _n, x, y| {
                let width = area_ref.width() as f64;
                let doc_b = doc_ref.borrow();
                let model = V4TimelineModel::build(
                    &doc_b,
                    *sec_ref.borrow(),
                    width,
                    *rtl_ref.borrow(),
                    1.0,
                );
                if let Some(pill) = model.hit_test_pill(x, y) {
                    let sel = match pill.lane {
                        TimelineTrackLane::Clip => TimelineSelection::Clip(pill.id.clone()),
                        TimelineTrackLane::Zoom => TimelineSelection::Zoom(pill.id.clone()),
                        TimelineTrackLane::Trim => TimelineSelection::Trim(pill.id.clone()),
                        TimelineTrackLane::Speed => TimelineSelection::Speed(0),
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
                } else {
                    let next_sec = model.sec_from_x(x, width);
                    let total = model.duration_sec;
                    drop(doc_b);
                    *sec_ref.borrow_mut() = next_sec;
                    tc_ref.set_text(&format!(
                        "{} / {}",
                        format_timecode(next_sec),
                        format_timecode(total)
                    ));
                    on_select(None);
                    seek_cb(next_sec);
                }
                area_ref.queue_draw();
            });
        }
        drawing_area.add_controller(click);

        // Drag gesture for continuous 60+ FPS playhead scrubbing (zero a11y/tree rebuilds!)
        let drag = gtk4::GestureDrag::new();
        let drag_start_x = Rc::new(RefCell::new(0.0_f64));
        {
            let sx = Rc::clone(&drag_start_x);
            let scrub_cb = Rc::clone(&on_scrub_state);
            drag.connect_drag_begin(move |_g, start_x, _start_y| {
                *sx.borrow_mut() = start_x;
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
            drag.connect_drag_update(move |_g, offset_x, _offset_y| {
                let width = area_ref.width() as f64;
                let cur_x = *sx.borrow() + offset_x;
                let (next_sec, total) = {
                    let d = doc_ref.borrow();
                    let dur = edited_timeline_duration_sec(&d).max(1.0);
                    let usable_w = (width - 32.0).max(120.0);
                    let raw_frac = ((cur_x - 16.0) / usable_w).clamp(0.0, 1.0);
                    let frac = if *rtl_ref.borrow() {
                        1.0 - raw_frac
                    } else {
                        raw_frac
                    };
                    (frac * dur, dur)
                };
                *sec_ref.borrow_mut() = next_sec;
                tc_ref.set_text(&format!(
                    "{} / {}",
                    format_timecode(next_sec),
                    format_timecode(total)
                ));
                seek_cb(next_sec);
                area_ref.queue_draw();
            });
        }
        {
            let scrub_cb = Rc::clone(&on_scrub_state);
            drag.connect_drag_end(move |_g, _ox, _oy| {
                scrub_cb(false);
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

    pub fn refresh(&self, sec: f64, playing: bool) {
        let total = edited_timeline_duration_sec(&self.doc.borrow());
        self.timecode_label.set_text(&format!(
            "{} / {}",
            format_timecode(sec),
            format_timecode(total)
        ));
        self.play_btn.set_child(Some(&lucide_image(
            if playing {
                VectorIcon::Pause
            } else {
                VectorIcon::Play
            },
            15,
            "#0a0d12",
            if playing {
                "media-playback-pause-symbolic"
            } else {
                "media-playback-start-symbolic"
            },
        )));
        self.drawing_area.queue_draw();
    }

    /// Lightweight playhead-only redraw used during live 60fps playback / scrub without touching buttons.
    pub fn refresh_playhead_fast(&self, sec: f64) {
        let total = edited_timeline_duration_sec(&self.doc.borrow());
        self.timecode_label.set_text(&format!(
            "{} / {}",
            format_timecode(sec),
            format_timecode(total)
        ));
        self.drawing_area.queue_draw();
    }
}

pub fn draw_timeline_cairo(
    cr: &gtk4::cairo::Context,
    width: f64,
    height: f64,
    model: &V4TimelineModel,
    tok: &ThemeTokens,
) {
    let (br, bg, bb, ba) = tok.surface.to_cairo_tuple();
    cr.set_source_rgba(br, bg, bb, ba);
    cr.rectangle(0.0, 0.0, width, height);
    let _ = cr.fill();

    // Ruler ticks + time labels
    let (mr, mg, mb, ma) = tok.muted.to_cairo_tuple();
    cr.set_source_rgba(mr, mg, mb, ma * 0.55);
    cr.set_line_width(1.0);
    let usable_w = (width - 32.0).max(120.0);
    let ticks = 12;
    cr.select_font_face(
        "Monospace",
        gtk4::cairo::FontSlant::Normal,
        gtk4::cairo::FontWeight::Normal,
    );
    cr.set_font_size(10.0);
    for i in 0..=ticks {
        let frac = i as f64 / ticks as f64;
        let tx = 16.0 + frac * usable_w;
        cr.move_to(tx, 6.0);
        cr.line_to(tx, 16.0);
        let _ = cr.stroke();
        let sec = (if model.rtl { 1.0 - frac } else { frac }) * model.duration_sec;
        let mins = (sec / 60.0).floor() as u64;
        let rem = (sec % 60.0).floor() as u64;
        cr.move_to((tx - 10.0).max(4.0), 28.0);
        let _ = cr.show_text(&format!("{mins}:{rem:02}"));
    }

    // Track lanes with rounded pills & crisp labels
    cr.select_font_face(
        "Sans",
        gtk4::cairo::FontSlant::Normal,
        gtk4::cairo::FontWeight::Bold,
    );
    cr.set_font_size(11.0);

    for pill in &model.pills {
        let color = match pill.lane {
            TimelineTrackLane::Clip => tok.brand,
            TimelineTrackLane::Zoom => tok.zoom,
            TimelineTrackLane::Trim => tok.danger,
            TimelineTrackLane::Speed => tok.speed,
            TimelineTrackLane::Annotation => tok.annotation,
            TimelineTrackLane::AudioTrack => tok.brand_lo,
            TimelineTrackLane::Layout => tok.muted,
        };
        let (r, g, b, a) = color.to_cairo_tuple();
        let radius = 6.0_f64.min(pill.height * 0.45).min(pill.width * 0.45);
        rounded_rect_path(cr, pill.x, pill.y, pill.width, pill.height, radius);
        let fill_alpha = if pill.lane == TimelineTrackLane::Clip {
            0.78
        } else {
            0.88
        };
        cr.set_source_rgba(r, g, b, a * fill_alpha);
        let _ = cr.fill_preserve();
        cr.set_source_rgba(r, g, b, a);
        cr.set_line_width(1.2);
        let _ = cr.stroke();

        if pill.width > 34.0 {
            cr.set_source_rgba(0.04, 0.05, 0.07, 0.95);
            let _ = cr.save();
            cr.rectangle(pill.x + 6.0, pill.y, (pill.width - 10.0).max(0.0), pill.height);
            cr.clip();
            cr.move_to(pill.x + 8.0, pill.y + pill.height * 0.65);
            let _ = cr.show_text(&pill.label);
            let _ = cr.restore();
        }
    }

    // Playhead (#6c55ff) with top cap handle
    let px = model.playhead_x(width);
    let (pr, pg, pb, pa) = tok.playhead.to_cairo_tuple();
    cr.set_source_rgba(pr, pg, pb, pa);
    rounded_rect_path(cr, px - 5.0, 2.0, 10.0, 12.0, 3.0);
    let _ = cr.fill();
    cr.set_line_width(2.0);
    cr.move_to(px, 12.0);
    cr.line_to(px, height - 4.0);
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

fn format_timecode(sec: f64) -> String {
    let s = sec.max(0.0);
    let mins = (s / 60.0).floor() as u64;
    let rem = s - (mins as f64) * 60.0;
    format!("{mins}:{rem:04.1}")
}
