//! Multi-track `V4Timeline` rendered via `GtkDrawingArea` / `GtkSnapshot` Cairo context,
//! driven directly by `openscreen_core::timeline` via `V4TimelineModel`, with mouse scrubbing,
//! clip split, trim, zoom, annotation, and `muteRecording` controls.

use std::cell::RefCell;
use std::rc::Rc;

use gtk4::prelude::*;
use openscreen_core::document::AxcutDocument;

use crate::theme::ThemeTokens;
use crate::ui_state::{TimelineSelection, TimelineTrackLane, V4TimelineModel};

pub struct TimelineCallbacks {
    pub on_seek: Rc<dyn Fn(f64)>,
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
        let on_select = callbacks.on_select;
        let on_toggle_play = callbacks.on_toggle_play;
        let on_toggle_mute = callbacks.on_toggle_mute;
        let on_split_at = callbacks.on_split_at;
        let on_add_trim = callbacks.on_add_trim;
        let on_add_zoom = callbacks.on_add_zoom;
        let on_add_annotation = callbacks.on_add_annotation;

        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        root.add_css_class("openscreen-timeline");
        root.set_height_request(248);

        // Transport & editing toolbar
        let transport = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        transport.set_margin_start(12);
        transport.set_margin_end(12);
        transport.set_margin_top(6);

        let play_btn = gtk4::Button::from_icon_name("media-playback-start-symbolic");
        {
            let cb = Rc::clone(&on_toggle_play);
            play_btn.connect_clicked(move |_| cb());
        }
        let mute_btn = gtk4::ToggleButton::new();
        mute_btn.set_icon_name("audio-volume-muted-symbolic");
        mute_btn.set_tooltip_text(Some("Mute Recording"));
        {
            let cb = Rc::clone(&on_toggle_mute);
            mute_btn.connect_clicked(move |_| cb());
        }
        let timecode_label = gtk4::Label::new(Some("00:00.00"));
        timecode_label.add_css_class("monospace");

        let split_btn = gtk4::Button::with_label("Split");
        split_btn.set_tooltip_text(Some("Split clip at playhead"));
        {
            let sec_ref = Rc::clone(&timeline_sec);
            let cb = Rc::clone(&on_split_at);
            split_btn.connect_clicked(move |_| cb(*sec_ref.borrow()));
        }

        let trim_btn = gtk4::Button::with_label("+Trim");
        {
            let sec_ref = Rc::clone(&timeline_sec);
            let cb = Rc::clone(&on_add_trim);
            trim_btn.connect_clicked(move |_| cb(*sec_ref.borrow()));
        }

        let zoom_btn = gtk4::Button::with_label("+Zoom");
        {
            let sec_ref = Rc::clone(&timeline_sec);
            let cb = Rc::clone(&on_add_zoom);
            zoom_btn.connect_clicked(move |_| cb(*sec_ref.borrow()));
        }

        let annotate_btn = gtk4::Button::with_label("+Text");
        {
            let sec_ref = Rc::clone(&timeline_sec);
            let cb = Rc::clone(&on_add_annotation);
            annotate_btn.connect_clicked(move |_| cb(*sec_ref.borrow()));
        }

        transport.append(&play_btn);
        transport.append(&mute_btn);
        transport.append(&timecode_label);
        transport.append(&split_btn);
        transport.append(&trim_btn);
        transport.append(&zoom_btn);
        transport.append(&annotate_btn);
        root.append(&transport);

        let drawing_area = gtk4::DrawingArea::new();
        drawing_area.set_hexpand(true);
        drawing_area.set_vexpand(true);
        drawing_area.set_content_height(210);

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
                let model = V4TimelineModel::build(
                    &doc_ref.borrow(),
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
                    on_select(Some(sel));
                } else {
                    let next_sec = model.sec_from_x(x, width);
                    *sec_ref.borrow_mut() = next_sec;
                    tc_ref.set_text(&format_timecode(next_sec));
                    on_select(None);
                    seek_cb(next_sec);
                }
                area_ref.queue_draw();
            });
        }
        drawing_area.add_controller(click);

        // Drag gesture for continuous playhead scrubbing
        let drag = gtk4::GestureDrag::new();
        let drag_start_x = Rc::new(RefCell::new(0.0_f64));
        {
            let sx = Rc::clone(&drag_start_x);
            drag.connect_drag_begin(move |_g, start_x, _start_y| {
                *sx.borrow_mut() = start_x;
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
                let model = V4TimelineModel::build(
                    &doc_ref.borrow(),
                    *sec_ref.borrow(),
                    width,
                    *rtl_ref.borrow(),
                    1.0,
                );
                let next_sec = model.sec_from_x(cur_x, width);
                *sec_ref.borrow_mut() = next_sec;
                tc_ref.set_text(&format_timecode(next_sec));
                seek_cb(next_sec);
                area_ref.queue_draw();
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
        }
    }

    pub fn refresh(&self, sec: f64, playing: bool) {
        self.timecode_label.set_text(&format_timecode(sec));
        self.play_btn.set_icon_name(if playing {
            "media-playback-pause-symbolic"
        } else {
            "media-playback-start-symbolic"
        });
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

    // Ruler ticks
    let (mr, mg, mb, ma) = tok.muted.to_cairo_tuple();
    cr.set_source_rgba(mr, mg, mb, ma * 0.55);
    cr.set_line_width(1.0);
    let usable_w = (width - 32.0).max(120.0);
    let ticks = 10;
    for i in 0..=ticks {
        let tx = 16.0 + (i as f64 / ticks as f64) * usable_w;
        cr.move_to(tx, 8.0);
        cr.line_to(tx, 24.0);
        let _ = cr.stroke();
    }

    // Track lanes
    for pill in &model.pills {
        let color = match pill.lane {
            TimelineTrackLane::Clip => tok.brand,
            TimelineTrackLane::Zoom => tok.zoom,
            TimelineTrackLane::Trim => tok.danger,
            TimelineTrackLane::Speed => tok.speed,
            TimelineTrackLane::Annotation => tok.annotation,
            TimelineTrackLane::AudioTrack => tok.brand,
            TimelineTrackLane::Layout => tok.muted,
        };
        let (r, g, b, a) = color.to_cairo_tuple();
        cr.set_source_rgba(r, g, b, a * 0.28);
        cr.rectangle(pill.x, pill.y, pill.width, pill.height);
        let _ = cr.fill();

        cr.set_source_rgba(r, g, b, a);
        cr.set_line_width(1.5);
        cr.rectangle(pill.x, pill.y, pill.width, pill.height);
        let _ = cr.stroke();
    }

    // Playhead (#6c55ff)
    let px = model.playhead_x(width);
    let (pr, pg, pb, pa) = tok.playhead.to_cairo_tuple();
    cr.set_source_rgba(pr, pg, pb, pa);
    cr.set_line_width(2.0);
    cr.move_to(px, 4.0);
    cr.line_to(px, height - 4.0);
    let _ = cr.stroke();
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
    format!("{mins:02}:{rem:05.2}")
}
