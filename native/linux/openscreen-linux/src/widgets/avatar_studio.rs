//! Native GTK4 + Libadwaita **Avatar Script Studio** modal (`dlg.avatar_studio`).
//!
//! Mirrors Windows `ActiveDialog::AvatarScriptStudio`:
//! - Per-clip target selector + live 16:9 preview & Play/Pause transport
//! - Reusable silent Idle Loop status + on-demand `ensure_avatar_idle_loop` generator
//! - Interactive clip timeline (`DrawingArea` + click/double-click/drag) showing Idle Loop
//!   bands and dynamically duration-sized speech cue pills
//! - Selected speech cue editor (start time spin, `-0.5s` / `+0.5s` nudge, Snap to playhead,
//!   multiline script block editor, remove cue)
//! - Background **Generate Avatar Cam** pipeline wired directly to
//!   `openscreen_app::avatar_store::generate_avatar_timeline` and
//!   `openscreen_app::transcript_ops::attach_generated_avatar_timeline_to_doc` with Undo.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use adw::prelude::*;
use gtk4::gdk;
use libadwaita as adw;
use openscreen_app::avatar_store::{
    self, estimate_speech_duration_sec, AvatarTimelineCueInput, GenerateAvatarTimelineRequest,
};
use openscreen_app::lucide_data::VectorIcon;
use openscreen_app::settings_store::{
    self, fal_avatar_model_label, PersistedNativeSettings, FAL_PHOTO_AVATAR_MODELS,
    FAL_VIDEO_RESOLUTIONS,
};
use openscreen_app::transcript_ops::attach_generated_avatar_timeline_to_doc;
use openscreen_core::commands::CommandHistory;
use openscreen_core::document::AxcutDocument;

use crate::gpu_surface::paint_clip_frame;
use crate::i18n::LocaleCatalog;
use crate::icons::lucide_image;
use crate::secrets_linux::LinuxSecretServiceStore;
use crate::theme::{apply_interactive_cursors, mark_custom_cursor};
use crate::ui_state::FULL_FRAME;
use crate::video_player::DecodedFrame;

/// Editable speech cue block inside the Avatar Script Studio timeline.
#[derive(Debug, Clone, PartialEq)]
pub struct AvatarStudioCueDraft {
    pub start_sec: f64,
    pub text: String,
}

impl AvatarStudioCueDraft {
    pub fn estimated_dur_sec(&self) -> f64 {
        estimate_speech_duration_sec(&self.text)
    }

    pub fn estimated_end_sec(&self) -> f64 {
        self.start_sec + self.estimated_dur_sec()
    }
}

/// Dependencies needed to present the Avatar Script Studio modal.
pub struct AvatarStudioDeps {
    pub doc: Rc<RefCell<AxcutDocument>>,
    pub history: Rc<RefCell<CommandHistory>>,
    pub vault: Rc<LinuxSecretServiceStore>,
    pub settings: Rc<RefCell<PersistedNativeSettings>>,
    pub config_dir: PathBuf,
    pub preview_frame: Option<DecodedFrame>,
    pub on_doc_changed: Rc<dyn Fn()>,
}

fn normalize_non_negative_zero(sec: f64) -> f64 {
    if !sec.is_finite() || sec <= 0.0 || sec.abs() < 0.05 {
        0.0
    } else {
        sec
    }
}

fn format_timecode(sec: f64) -> String {
    let s = if sec.is_finite() && sec > 0.0 {
        sec
    } else {
        0.0
    };
    let tenths = (s * 10.0).round() as u64;
    let mins = tenths / 600;
    let rem = (tenths % 600) as f64 / 10.0;
    format!("{mins}:{rem:04.1}")
}

/// Insert a new speech cue at `at_sec`, keep cues sorted by `start_sec`, and return its index.
pub fn insert_cue_at(cues: &mut Vec<AvatarStudioCueDraft>, at_sec: f64) -> usize {
    let clamped = at_sec.max(0.0);
    cues.push(AvatarStudioCueDraft {
        start_sec: clamped,
        text: String::new(),
    });
    let mut target_idx = cues.len() - 1;
    while target_idx > 0 && cues[target_idx].start_sec < cues[target_idx - 1].start_sec {
        cues.swap(target_idx, target_idx - 1);
        target_idx -= 1;
    }
    target_idx
}

/// Nudge cue `idx` by `delta_sec` within `0.0..=max_sec`.
pub fn nudge_cue_start(cues: &mut [AvatarStudioCueDraft], idx: usize, delta_sec: f64, max_sec: f64) {
    if let Some(cue) = cues.get_mut(idx) {
        cue.start_sec = (cue.start_sec + delta_sec).clamp(0.0, max_sec.max(0.0));
    }
}

/// Find the cue active at `sec`, if any.
pub fn active_cue_at(cues: &[AvatarStudioCueDraft], sec: f64) -> Option<usize> {
    cues.iter()
        .enumerate()
        .find(|(_, c)| sec >= c.start_sec && sec <= c.estimated_end_sec())
        .map(|(i, _)| i)
}

/// Compute `(non_empty_cues, total_speech_sec, idle_sec, scale_dur_sec)` for timeline rendering.
pub fn compute_studio_stats(
    cues: &[AvatarStudioCueDraft],
    clip_dur_sec: f64,
) -> (usize, f64, f64, f64) {
    let clip_dur = clip_dur_sec.max(1.0);
    let max_cue_end = cues
        .iter()
        .map(AvatarStudioCueDraft::estimated_end_sec)
        .fold(0.0_f64, f64::max);
    let non_empty = cues.iter().filter(|c| !c.text.trim().is_empty()).count();
    let total_speech: f64 = cues
        .iter()
        .filter(|c| !c.text.trim().is_empty())
        .map(AvatarStudioCueDraft::estimated_dur_sec)
        .sum();
    let effective_span = clip_dur.max(max_cue_end);
    let idle_sec = (effective_span - total_speech).max(0.0);
    let scale_dur = clip_dur.max(max_cue_end + 0.5).max(2.0);
    (non_empty, total_speech, idle_sec, scale_dur)
}

fn read_target_clips(doc: &AxcutDocument) -> Vec<(String, String, f64)> {
    let mut out = Vec::new();
    for (idx, clip) in doc
        .timeline
        .clips
        .iter()
        .filter(|c| !c.is_synth_speech())
        .enumerate()
    {
        let asset_label = doc
            .assets
            .iter()
            .find(|a| a.id == clip.asset_id)
            .map(|a| a.label.clone())
            .unwrap_or_else(|| format!("Clip {}", idx + 1));
        let dur = (clip.timeline_end_sec - clip.timeline_start_sec).max(1.0);
        out.push((
            clip.id.clone(),
            format!("Clip {} · {} ({})", idx + 1, asset_label, format_timecode(dur)),
            dur,
        ));
    }
    out
}

/// Build and return the Avatar Script Studio Libadwaita modal (`dlg.avatar_studio`).
pub fn build_avatar_studio_dialog(deps: AvatarStudioDeps, catalog: &LocaleCatalog) -> adw::Dialog {
    let fr = catalog.locale.starts_with("fr");
    let dialog = adw::Dialog::new();
    let title_str = if fr {
        "Studio script avatar"
    } else {
        "Avatar Script Studio"
    };
    dialog.set_title(title_str);
    dialog.set_content_width(920);
    dialog.set_content_height(600);

    let clip_entries = read_target_clips(&deps.doc.borrow());
    let initial_clip_id = clip_entries.first().map(|(id, _, _)| id.clone());
    let initial_clip_dur = clip_entries.first().map(|(_, _, d)| *d).unwrap_or(12.0);

    let target_clip_id = Rc::new(RefCell::new(initial_clip_id));
    let clip_dur_state = Rc::new(Cell::new(initial_clip_dur));
    let playhead_sec = Rc::new(Cell::new(0.0_f64));
    let playing = Rc::new(Cell::new(false));
    let syncing = Rc::new(Cell::new(false));
    let cues: Rc<RefCell<Vec<AvatarStudioCueDraft>>> = Rc::new(RefCell::new(vec![
        AvatarStudioCueDraft {
            start_sec: 0.0,
            text: String::new(),
        },
    ]));
    let selected_idx: Rc<Cell<Option<usize>>> = Rc::new(Cell::new(Some(0)));
    let cancel_flag = Arc::new(AtomicBool::new(false));
    let busy = Rc::new(Cell::new(false));
    let profile_state = Rc::new(RefCell::new(avatar_store::load_avatar_profile(
        &deps.config_dir,
    )));

    let root = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    root.add_css_class("openscreen-modal-card");
    root.set_margin_top(12);
    root.set_margin_bottom(12);
    root.set_margin_start(18);
    root.set_margin_end(18);

    // Escape closes dialog cleanly and cancels any active background task
    {
        let c_flag = Arc::clone(&cancel_flag);
        let play_ref = Rc::clone(&playing);
        let d_weak = dialog.downgrade();
        let esc = gtk4::EventControllerKey::new();
        esc.connect_key_pressed(move |_, keyval, _, _| {
            if keyval == gdk::Key::Escape {
                play_ref.set(false);
                c_flag.store(true, Ordering::Relaxed);
                if let Some(d) = d_weak.upgrade() {
                    d.close();
                }
                return gtk4::glib::Propagation::Stop;
            }
            gtk4::glib::Propagation::Proceed
        });
        root.add_controller(esc);
    }
    {
        let c_flag = Arc::clone(&cancel_flag);
        let play_ref = Rc::clone(&playing);
        dialog.connect_closed(move |_| {
            play_ref.set(false);
            c_flag.store(true, Ordering::Relaxed);
        });
    }

    // Header: Title + subtitle + model/resolution selectors + close button
    let hdr_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
    let hdr_txt = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
    hdr_txt.set_hexpand(true);
    let title_lbl = gtk4::Label::new(Some(title_str));
    title_lbl.add_css_class("title-2");
    title_lbl.set_xalign(0.0);
    let sub_lbl = gtk4::Label::new(Some(if fr {
        "Placez vos blocs de parole sur la timeline du clip · la boucle Idle comble les silences"
    } else {
        "Place timed speech blocks on the clip timeline · reusable Idle Loop fills silent gaps"
    }));
    sub_lbl.add_css_class("caption");
    sub_lbl.add_css_class("openscreen-muted");
    sub_lbl.set_xalign(0.0);
    hdr_txt.append(&title_lbl);
    hdr_txt.append(&sub_lbl);

    let model_labels: Vec<&str> = FAL_PHOTO_AVATAR_MODELS.iter().map(|&(_, l)| l).collect();
    let model_dd = gtk4::DropDown::from_strings(&model_labels);
    let cur_model_idx = FAL_PHOTO_AVATAR_MODELS
        .iter()
        .position(|&(id, _)| id == profile_state.borrow().avatar_model)
        .unwrap_or(0);
    model_dd.set_selected(cur_model_idx as u32);
    model_dd.set_valign(gtk4::Align::Center);

    let res_dd = gtk4::DropDown::from_strings(FAL_VIDEO_RESOLUTIONS);
    let cur_res_idx = FAL_VIDEO_RESOLUTIONS
        .iter()
        .position(|&r| r.eq_ignore_ascii_case(&profile_state.borrow().avatar_resolution))
        .unwrap_or(2);
    res_dd.set_selected(cur_res_idx as u32);
    res_dd.set_valign(gtk4::Align::Center);

    let close_btn = gtk4::Button::new();
    close_btn.add_css_class("flat");
    close_btn.set_valign(gtk4::Align::Start);
    close_btn.set_tooltip_text(Some(&catalog.t_or("common.actions.close", "Close")));
    close_btn.set_child(Some(&lucide_image(
        VectorIcon::Close,
        16,
        "#8b95a3",
        "window-close-symbolic",
    )));
    {
        let d_ref = dialog.clone();
        close_btn.connect_clicked(move |_| {
            d_ref.close();
        });
    }
    hdr_row.append(&hdr_txt);
    hdr_row.append(&model_dd);
    hdr_row.append(&res_dd);
    hdr_row.append(&close_btn);
    root.append(&hdr_row);

    // Scrollable body between fixed header and pinned footer so 720p screens never clip actions
    let body_scroll = gtk4::ScrolledWindow::new();
    body_scroll.set_hscrollbar_policy(gtk4::PolicyType::Never);
    body_scroll.set_vscrollbar_policy(gtk4::PolicyType::Automatic);
    body_scroll.set_propagate_natural_height(true);
    body_scroll.set_min_content_height(0);
    body_scroll.set_vexpand(true);
    let body_box = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    body_box.set_vexpand(true);
    body_scroll.set_child(Some(&body_box));
    root.append(&body_scroll);

    // Profile + Idle Loop status strip (plus target clip picker when >1 clip)
    let status_strip = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
    status_strip.add_css_class("openscreen-card");
    status_strip.set_margin_top(2);

    let idle_status_lbl = gtk4::Label::new(None);
    idle_status_lbl.add_css_class("caption");
    idle_status_lbl.set_hexpand(true);
    idle_status_lbl.set_xalign(0.0);
    idle_status_lbl.set_wrap(true);

    let gen_idle_btn = gtk4::Button::with_label(if fr {
        "Générer la boucle Idle"
    } else {
        "Generate Idle Loop"
    });
    gen_idle_btn.add_css_class("openscreen-seg-btn");
    gen_idle_btn.set_valign(gtk4::Align::Center);

    let clip_dd_opt = if clip_entries.len() > 1 {
        let clip_labels: Vec<&str> = clip_entries.iter().map(|(_, l, _)| l.as_str()).collect();
        let clip_dd = gtk4::DropDown::from_strings(&clip_labels);
        clip_dd.set_valign(gtk4::Align::Center);
        status_strip.append(&clip_dd);
        Some(clip_dd)
    } else {
        None
    };

    status_strip.append(&idle_status_lbl);
    status_strip.append(&gen_idle_btn);
    body_box.append(&status_strip);

    // Middle 2-column split: Left (16:9 preview + transport) | Right (Selected cue editor)
    let mid_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 16);
    mid_row.set_vexpand(true);

    // Left column
    let left_col = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    left_col.set_hexpand(true);

    let preview_canvas = gtk4::DrawingArea::new();
    preview_canvas.set_hexpand(true);
    preview_canvas.set_vexpand(true);
    preview_canvas.set_content_width(340);
    preview_canvas.set_content_height(206);
    {
        let frame_rc = Rc::new(deps.preview_frame);
        let cues_ref = Rc::clone(&cues);
        let ph_ref = Rc::clone(&playhead_sec);
        preview_canvas.set_draw_func(move |_area, cr, w, h| {
            let wf = w as f64;
            let hf = h as f64;
            cr.set_source_rgb(0.06, 0.08, 0.11);
            cr.rectangle(0.0, 0.0, wf, hf);
            let _ = cr.fill();

            let aspect = 16.0 / 9.0;
            let (vw, vh) = if wf / hf.max(1.0) > aspect {
                (hf * aspect, hf)
            } else {
                (wf, wf / aspect)
            };
            let vx = (wf - vw) * 0.5;
            let vy = (hf - vh) * 0.5;
            if let Some(frame) = frame_rc.as_ref() {
                paint_clip_frame(cr, frame, (vx, vy, vw, vh), aspect, FULL_FRAME, false);
            } else {
                cr.set_source_rgb(0.10, 0.13, 0.18);
                cr.rectangle(vx, vy, vw, vh);
                let _ = cr.fill();
            }

            // Live Avatar status badge in bottom-right PiP corner
            let active = active_cue_at(&cues_ref.borrow(), ph_ref.get());
            let badge_txt = match active {
                Some(i) => format!("Speaking · Cue #{}", i + 1),
                None => "Idle Loop (silent)".to_string(),
            };
            let max_bw = (vw - 16.0).max(96.0);
            let bw = 156.0_f64.min(max_bw);
            let bh = 26.0;
            let bx = vx + vw - bw - 10.0;
            let by = vy + vh - bh - 10.0;
            if active.is_some() {
                cr.set_source_rgba(0.06, 0.72, 0.50, 0.90);
            } else {
                cr.set_source_rgba(0.15, 0.19, 0.27, 0.88);
            }
            cr.rectangle(bx, by, bw, bh);
            let _ = cr.fill();
            cr.set_source_rgb(1.0, 1.0, 1.0);
            cr.set_font_size(11.5);
            cr.move_to(bx + 10.0, by + 17.0);
            let _ = cr.show_text(&badge_txt);
        });
    }
    left_col.append(&preview_canvas);

    let transport_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let play_btn = gtk4::Button::new();
    play_btn.add_css_class("openscreen-seg-btn");
    let play_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let play_icon_slot = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    play_icon_slot.append(&lucide_image(
        VectorIcon::Play,
        14,
        "#e2e8f0",
        "media-playback-start-symbolic",
    ));
    let play_lbl = gtk4::Label::new(Some("Play"));
    play_box.append(&play_icon_slot);
    play_box.append(&play_lbl);
    play_btn.set_child(Some(&play_box));

    let tc_lbl = gtk4::Label::new(Some(&format!(
        "{} / {}",
        format_timecode(0.0),
        format_timecode(initial_clip_dur)
    )));
    tc_lbl.add_css_class("caption");
    tc_lbl.add_css_class("monospace");
    tc_lbl.set_hexpand(true);
    tc_lbl.set_xalign(0.0);

    let active_badge_lbl = gtk4::Label::new(Some(if fr {
        "Boucle Idle (silence)"
    } else {
        "Idle Loop (silent)"
    }));
    active_badge_lbl.add_css_class("openscreen-badge-muted");

    transport_row.append(&play_btn);
    transport_row.append(&tc_lbl);
    transport_row.append(&active_badge_lbl);
    left_col.append(&transport_row);
    mid_row.append(&left_col);

    // Right column: Cue blocks editor
    let right_col = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    right_col.add_css_class("openscreen-card");
    right_col.set_width_request(340);
    right_col.set_vexpand(true);

    let cue_hdr_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let cue_hdr_lbl = gtk4::Label::new(Some(if fr {
        "Bloc de parole #1"
    } else {
        "Speech Cue #1"
    }));
    cue_hdr_lbl.add_css_class("heading");
    cue_hdr_lbl.set_hexpand(true);
    cue_hdr_lbl.set_xalign(0.0);

    let cue_dur_lbl = gtk4::Label::new(Some("~1.2s"));
    cue_dur_lbl.add_css_class("openscreen-badge-accent");

    let del_cue_btn = gtk4::Button::new();
    del_cue_btn.add_css_class("openscreen-danger-btn");
    del_cue_btn.set_tooltip_text(Some(if fr {
        "Supprimer ce bloc"
    } else {
        "Remove speech cue"
    }));
    del_cue_btn.set_child(Some(&lucide_image(
        VectorIcon::Trash2,
        14,
        "#ef4444",
        "user-trash-symbolic",
    )));

    cue_hdr_row.append(&cue_hdr_lbl);
    cue_hdr_row.append(&cue_dur_lbl);
    cue_hdr_row.append(&del_cue_btn);
    right_col.append(&cue_hdr_row);

    // Start position controls: [-0.5s] [SpinButton] [+0.5s] [At playhead]
    let pos_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let pos_lbl = gtk4::Label::new(Some(if fr { "Début (s)" } else { "Start (s)" }));
    pos_lbl.add_css_class("caption");
    let nudge_m_btn = gtk4::Button::with_label("-0.5s");
    nudge_m_btn.add_css_class("openscreen-seg-btn");
    let start_spin = gtk4::SpinButton::with_range(0.0, 3600.0, 0.1);
    start_spin.set_digits(1);
    start_spin.set_width_chars(6);
    let nudge_p_btn = gtk4::Button::with_label("+0.5s");
    nudge_p_btn.add_css_class("openscreen-seg-btn");
    let snap_btn = gtk4::Button::with_label(if fr { "À la lecture" } else { "At playhead" });
    snap_btn.add_css_class("openscreen-seg-btn");
    pos_row.append(&pos_lbl);
    pos_row.append(&nudge_m_btn);
    pos_row.append(&start_spin);
    pos_row.append(&nudge_p_btn);
    pos_row.append(&snap_btn);
    right_col.append(&pos_row);

    // Multiline script text editor
    let script_lbl = gtk4::Label::new(Some(if fr {
        "Texte du bloc de parole"
    } else {
        "Speech cue script"
    }));
    script_lbl.add_css_class("caption");
    script_lbl.add_css_class("openscreen-muted");
    script_lbl.set_xalign(0.0);
    right_col.append(&script_lbl);

    let script_view = gtk4::TextView::new();
    script_view.set_wrap_mode(gtk4::WrapMode::WordChar);
    script_view.set_top_margin(8);
    script_view.set_bottom_margin(8);
    script_view.set_left_margin(10);
    script_view.set_right_margin(10);
    let script_buf = script_view.buffer();
    let script_scroll = gtk4::ScrolledWindow::new();
    script_scroll.set_vexpand(true);
    script_scroll.set_min_content_height(88);
    script_scroll.set_hscrollbar_policy(gtk4::PolicyType::Never);
    script_scroll.set_child(Some(&script_view));
    right_col.append(&script_scroll);

    // Quick cue list pills (compact horizontal wrap or switcher)
    let cue_list_scroll = gtk4::ScrolledWindow::new();
    cue_list_scroll.set_vscrollbar_policy(gtk4::PolicyType::Never);
    cue_list_scroll.set_min_content_height(34);
    let cue_pills_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    cue_list_scroll.set_child(Some(&cue_pills_row));
    right_col.append(&cue_list_scroll);

    let note_lbl = gtk4::Label::new(None);
    note_lbl.add_css_class("caption");
    note_lbl.add_css_class("openscreen-muted");
    note_lbl.set_wrap(true);
    note_lbl.set_xalign(0.0);
    right_col.append(&note_lbl);

    mid_row.append(&right_col);
    body_box.append(&mid_row);

    // Bottom Interactive Clip Avatar Timeline block
    let tl_hdr_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let tl_title = gtk4::Label::new(Some(if fr {
        "Timeline avatar du clip"
    } else {
        "Clip Avatar Timeline"
    }));
    tl_title.add_css_class("heading");
    tl_title.set_xalign(0.0);
    let tl_hint = gtk4::Label::new(Some(if fr {
        "Glissez les pilules · double-clic sur Idle pour ajouter"
    } else {
        "Drag pills to reposition · double-click Idle gap to add"
    }));
    tl_hint.add_css_class("caption");
    tl_hint.add_css_class("openscreen-muted");
    tl_hint.set_hexpand(true);
    tl_hint.set_xalign(0.0);

    let add_cue_btn = gtk4::Button::with_label(&if fr {
        format!("+ Ajouter parole à {}", format_timecode(0.0))
    } else {
        format!("+ Add speech at {}", format_timecode(0.0))
    });
    add_cue_btn.add_css_class("openscreen-seg-btn");
    tl_hdr_row.append(&tl_title);
    tl_hdr_row.append(&tl_hint);
    tl_hdr_row.append(&add_cue_btn);
    body_box.append(&tl_hdr_row);

    let timeline_canvas = gtk4::DrawingArea::new();
    timeline_canvas.set_hexpand(true);
    timeline_canvas.set_content_height(98);
    mark_custom_cursor(&timeline_canvas);
    timeline_canvas.set_cursor_from_name(Some("default"));
    {
        let cues_ref = Rc::clone(&cues);
        let sel_ref = Rc::clone(&selected_idx);
        let dur_ref = Rc::clone(&clip_dur_state);
        let ph_ref = Rc::clone(&playhead_sec);
        timeline_canvas.set_draw_func(move |_area, cr, w, h| {
            let wf = w as f64;
            let hf = h as f64;
            let cues_b = cues_ref.borrow();
            let (_, _, _, scale_dur) = compute_studio_stats(&cues_b, dur_ref.get());

            // Track background
            cr.set_source_rgb(0.075, 0.090, 0.125);
            cr.rectangle(0.0, 0.0, wf, hf);
            let _ = cr.fill();

            // Ruler ticks & timestamps (explicit Cairo font + headroom so labels never disappear/clip)
            let ruler_h = 28.0;
            cr.select_font_face(
                "Sans",
                gtk4::cairo::FontSlant::Normal,
                gtk4::cairo::FontWeight::Normal,
            );
            cr.set_font_size(10.5);
            let ticks = 8usize;
            for i in 0..=ticks {
                let frac = i as f64 / ticks as f64;
                let tx = frac * (wf - 8.0) + 4.0;
                cr.set_source_rgba(0.60, 0.66, 0.74, 0.85);
                cr.set_line_width(1.0);
                cr.move_to(tx, 0.0);
                cr.line_to(tx, 6.0);
                let _ = cr.stroke();
                let label = format_timecode(normalize_non_negative_zero(frac * scale_dur));
                let lx = if i == ticks {
                    let tw = cr.text_extents(&label).map_or(32.0, |e| e.width());
                    (tx - tw - 2.0).max(4.0)
                } else {
                    tx + 2.0
                };
                cr.set_source_rgba(0.76, 0.82, 0.90, 0.95);
                cr.move_to(lx, 20.0);
                let _ = cr.show_text(&label);
            }

            // Idle Loop baseline lane
            let lane_y = ruler_h + 6.0;
            let lane_h = (hf - lane_y - 12.0).max(34.0);
            cr.set_source_rgba(0.14, 0.17, 0.24, 0.90);
            cr.rectangle(4.0, lane_y, (wf - 8.0).max(10.0), lane_h);
            let _ = cr.fill();
            cr.set_source_rgba(0.55, 0.62, 0.72, 0.45);
            cr.set_font_size(10.5);
            cr.move_to(12.0, lane_y + lane_h * 0.5 + 4.0);
            let _ = cr.show_text("Idle Loop");

            // Speech cue pills
            let sel = sel_ref.get();
            for (ci, cue) in cues_b.iter().enumerate() {
                let x0 = 4.0 + (cue.start_sec / scale_dur).clamp(0.0, 1.0) * (wf - 8.0);
                let pw = ((cue.estimated_dur_sec() / scale_dur) * (wf - 8.0))
                    .clamp(48.0, (wf - 4.0 - x0).max(48.0));
                let px = x0.min((wf - 4.0 - pw).max(4.0));
                let is_sel = sel == Some(ci);
                if is_sel {
                    cr.set_source_rgb(0.10, 0.78, 0.54);
                } else {
                    cr.set_source_rgba(0.11, 0.58, 0.44, 0.88);
                }
                cr.rectangle(px, lane_y + 4.0, pw, lane_h - 8.0);
                let _ = cr.fill();
                if is_sel {
                    cr.set_source_rgb(1.0, 1.0, 1.0);
                    cr.set_line_width(1.8);
                    cr.rectangle(px, lane_y + 4.0, pw, lane_h - 8.0);
                    let _ = cr.stroke();
                }
                cr.set_source_rgb(0.04, 0.08, 0.10);
                cr.set_font_size(11.0);
                let preview_txt = if cue.text.trim().is_empty() {
                    format!("#{} ({})", ci + 1, format_timecode(cue.start_sec))
                } else {
                    let snippet: String = cue.text.trim().chars().take(20).collect();
                    format!("#{} {snippet}", ci + 1)
                };
                cr.move_to(px + 6.0, lane_y + lane_h * 0.5 + 4.0);
                let _ = cr.show_text(&preview_txt);
            }

            // Playhead vertical line
            let ph_x = 4.0 + (ph_ref.get() / scale_dur).clamp(0.0, 1.0) * (wf - 8.0);
            cr.set_source_rgb(0.98, 0.42, 0.25);
            cr.set_line_width(2.0);
            cr.move_to(ph_x, 0.0);
            cr.line_to(ph_x, hf);
            let _ = cr.stroke();
        });
    }
    body_box.append(&timeline_canvas);

    // Progress bar + footer (pinned outside scroll so Cancel / Generate Avatar Cam never clip)
    let progress_bar = gtk4::ProgressBar::new();
    progress_bar.set_show_text(true);
    progress_bar.set_visible(false);
    root.append(&progress_bar);

    let footer_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
    let stats_lbl = gtk4::Label::new(None);
    stats_lbl.add_css_class("caption");
    stats_lbl.add_css_class("openscreen-muted");
    stats_lbl.set_hexpand(true);
    stats_lbl.set_xalign(0.0);

    let cancel_btn = gtk4::Button::with_label(&catalog.t_or("common.actions.cancel", "Cancel"));
    cancel_btn.add_css_class("openscreen-seg-btn");

    let generate_btn = gtk4::Button::new();
    generate_btn.add_css_class("openscreen-export-btn");
    let gen_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    gen_box.append(&lucide_image(
        VectorIcon::Sparkles,
        15,
        "#0a0d12",
        "starred-symbolic",
    ));
    gen_box.append(&gtk4::Label::new(Some(if fr {
        "Générer caméra avatar"
    } else {
        "Generate Avatar Cam"
    })));
    generate_btn.set_child(Some(&gen_box));

    footer_row.append(&stats_lbl);
    footer_row.append(&cancel_btn);
    footer_row.append(&generate_btn);
    root.append(&footer_row);

    // Central UI refresh closure (syncs editor fields, badges, cue pills, timeline, stats)
    let refresh_ui: Rc<dyn Fn(bool)> = {
        let cues_ref = Rc::clone(&cues);
        let sel_ref = Rc::clone(&selected_idx);
        let dur_ref = Rc::clone(&clip_dur_state);
        let ph_ref = Rc::clone(&playhead_sec);
        let sync_ref = Rc::clone(&syncing);
        let prof_ref = Rc::clone(&profile_state);
        let busy_ref = Rc::clone(&busy);
        let idle_lbl = idle_status_lbl.clone();
        let gen_idle_b = gen_idle_btn.clone();
        let tc_l = tc_lbl.clone();
        let badge_l = active_badge_lbl.clone();
        let cue_hdr_l = cue_hdr_lbl.clone();
        let cue_dur_l = cue_dur_lbl.clone();
        let del_b = del_cue_btn.clone();
        let start_sp = start_spin.clone();
        let nudge_m = nudge_m_btn.clone();
        let nudge_p = nudge_p_btn.clone();
        let snap_b = snap_btn.clone();
        let s_view = script_view.clone();
        let s_buf = script_buf.clone();
        let pills_box = cue_pills_row.clone();
        let note_l = note_lbl.clone();
        let add_b = add_cue_btn.clone();
        let stats_l = stats_lbl.clone();
        let gen_b = generate_btn.clone();
        let tl_cv = timeline_canvas.clone();
        let pv_cv = preview_canvas.clone();

        Rc::new(move |sync_editor_buffer: bool| {
            let cues_snap = cues_ref.borrow().clone();
            let sel = sel_ref.get().filter(|&i| i < cues_snap.len());
            sel_ref.set(sel);
            let clip_dur = dur_ref.get().max(1.0);
            let ph = ph_ref.get().clamp(0.0, clip_dur.max(1.0));
            let prof = prof_ref.borrow().clone();
            let is_busy = busy_ref.get();

            // Idle loop + profile status
            let portrait_ok = prof.has_portrait();
            let voice_ok = prof.has_voice_sample();
            let idle_ok = prof.has_idle_loop();
            idle_lbl.set_text(&if !portrait_ok {
                if fr {
                    "⚠ Aucun portrait avatar — configurez votre référence dans Voix & Lip-Sync."
                } else {
                    "⚠ No avatar portrait yet — record or import a reference in Voice & Lip-Sync."
                }
                .to_string()
            } else if idle_ok {
                if fr {
                    format!(
                        "✓ Portrait prêt · {} · ✓ Boucle Idle prête (réutilisée gratuitement)",
                        if voice_ok { "Voix clonée" } else { "Voix préréglée" }
                    )
                } else {
                    format!(
                        "✓ Portrait ready · {} · ✓ Idle Loop ready (reused at $0)",
                        if voice_ok { "Cloned voice" } else { "Preset voice" }
                    )
                }
            } else if fr {
                format!(
                    "✓ Portrait prêt · {} · Boucle Idle non générée (sera créée une fois)",
                    if voice_ok { "Voix clonée" } else { "Voix préréglée" }
                )
            } else {
                format!(
                    "✓ Portrait ready · {} · Idle Loop not generated yet (built once & cached)",
                    if voice_ok { "Cloned voice" } else { "Preset voice" }
                )
            });
            gen_idle_b.set_sensitive(!is_busy && portrait_ok && !idle_ok);

            // Transport labels
            tc_l.set_text(&format!(
                "{} / {}",
                format_timecode(ph),
                format_timecode(clip_dur)
            ));
            let active = active_cue_at(&cues_snap, ph);
            badge_l.set_text(&match active {
                Some(i) => {
                    if fr {
                        format!("Parole · Bloc #{}", i + 1)
                    } else {
                        format!("Speaking · Cue #{}", i + 1)
                    }
                }
                None => {
                    if fr {
                        "Boucle Idle (silence)".to_string()
                    } else {
                        "Idle Loop (silent)".to_string()
                    }
                }
            });
            badge_l.remove_css_class("openscreen-badge-accent");
            badge_l.remove_css_class("openscreen-badge-muted");
            badge_l.add_css_class(if active.is_some() {
                "openscreen-badge-accent"
            } else {
                "openscreen-badge-muted"
            });

            add_b.set_label(&if fr {
                format!("+ Ajouter parole à {}", format_timecode(ph))
            } else {
                format!("+ Add speech at {}", format_timecode(ph))
            });

            // Cue editor sync
            let prev_sync = sync_ref.replace(true);
            if let Some(idx) = sel {
                let cue = &cues_snap[idx];
                cue_hdr_l.set_text(&if fr {
                    format!("Bloc de parole #{}", idx + 1)
                } else {
                    format!("Speech Cue #{}", idx + 1)
                });
                cue_dur_l.set_text(&format!("~{:.1}s", cue.estimated_dur_sec()));
                cue_dur_l.set_visible(true);
                del_b.set_sensitive(!is_busy);
                start_sp.set_sensitive(!is_busy);
                nudge_m.set_sensitive(!is_busy);
                nudge_p.set_sensitive(!is_busy);
                snap_b.set_sensitive(!is_busy);
                s_view.set_sensitive(!is_busy);
                start_sp.set_value(cue.start_sec);
                if sync_editor_buffer {
                    s_buf.set_text(&cue.text);
                }
            } else {
                cue_hdr_l.set_text(if fr {
                    "Aucun bloc sélectionné"
                } else {
                    "No cue selected"
                });
                cue_dur_l.set_visible(false);
                del_b.set_sensitive(false);
                start_sp.set_sensitive(false);
                nudge_m.set_sensitive(false);
                nudge_p.set_sensitive(false);
                snap_b.set_sensitive(false);
                s_view.set_sensitive(false);
                if sync_editor_buffer {
                    s_buf.set_text("");
                }
            }
            sync_ref.set(prev_sync);

            // Rebuild cue selector pills
            while let Some(ch) = pills_box.first_child() {
                pills_box.remove(&ch);
            }
            for (ci, cue) in cues_snap.iter().enumerate() {
                let pb = gtk4::Button::with_label(&format!(
                    "#{} · {}",
                    ci + 1,
                    format_timecode(cue.start_sec)
                ));
                pb.add_css_class("openscreen-seg-btn");
                if sel == Some(ci) {
                    pb.add_css_class("active");
                }
                let sel_c = Rc::clone(&sel_ref);
                let cues_c = Rc::clone(&cues_ref);
                let s_buf_c = s_buf.clone();
                let sync_c = Rc::clone(&sync_ref);
                let sp_c = start_sp.clone();
                let hdr_c = cue_hdr_l.clone();
                let dur_c = cue_dur_l.clone();
                let tl_c = tl_cv.clone();
                let pv_c = pv_cv.clone();
                pb.connect_clicked(move |_| {
                    sel_c.set(Some(ci));
                    if let Some(cue_item) = cues_c.borrow().get(ci).cloned() {
                        let p = sync_c.replace(true);
                        sp_c.set_value(cue_item.start_sec);
                        s_buf_c.set_text(&cue_item.text);
                        sync_c.set(p);
                        hdr_c.set_text(&if fr {
                            format!("Bloc de parole #{}", ci + 1)
                        } else {
                            format!("Speech Cue #{}", ci + 1)
                        });
                        dur_c.set_text(&format!("~{:.1}s", cue_item.estimated_dur_sec()));
                        dur_c.set_visible(true);
                    }
                    tl_c.queue_draw();
                    pv_c.queue_draw();
                });
                pills_box.append(&pb);
            }
            apply_interactive_cursors(&pills_box);

            // Stats + overflow hint
            let (non_empty, total_speech, idle_sec, _) =
                compute_studio_stats(&cues_snap, clip_dur);
            let max_end = cues_snap
                .iter()
                .map(AvatarStudioCueDraft::estimated_end_sec)
                .fold(0.0_f64, f64::max);
            let total_speech = normalize_non_negative_zero(total_speech);
            let idle_sec = normalize_non_negative_zero(idle_sec);
            let overflow = normalize_non_negative_zero(max_end - clip_dur);
            if overflow > 0.1 {
                note_l.set_text(&if fr {
                    format!("Dépasse le clip de +{overflow:.1}s — la dernière image écran sera figée.")
                } else {
                    format!("Extends +{overflow:.1}s past clip — final screen frame will hold smoothly.")
                });
            } else if idle_ok {
                note_l.set_text(if fr {
                    "Boucle Idle prête ✓ — comble les silences autour des blocs."
                } else {
                    "Idle Loop ready ✓ — fills silent gaps around your speech cues."
                });
            } else {
                note_l.set_text(if fr {
                    "La boucle Idle sera générée une fois puis réutilisée gratuitement."
                } else {
                    "Reusable Idle Loop is generated once on first render, then reused at $0."
                });
            }

            stats_l.set_text(&if fr {
                format!(
                    "{non_empty} bloc(s) · ~{total_speech:.1}s parole · ~{idle_sec:.1}s Idle · {} {}",
                    fal_avatar_model_label(&prof.avatar_model),
                    prof.avatar_resolution
                )
            } else {
                format!(
                    "{non_empty} cue(s) · ~{total_speech:.1}s speech · ~{idle_sec:.1}s Idle · {} {}",
                    fal_avatar_model_label(&prof.avatar_model),
                    prof.avatar_resolution
                )
            });
            gen_b.set_sensitive(!is_busy && non_empty > 0);
            tl_cv.queue_draw();
            pv_cv.queue_draw();
        })
    };

    refresh_ui(true);

    if let Some(clip_dd) = clip_dd_opt {
        let entries_c = clip_entries.clone();
        let cid_ref = Rc::clone(&target_clip_id);
        let dur_ref = Rc::clone(&clip_dur_state);
        let ph_ref = Rc::clone(&playhead_sec);
        let ref_ui = Rc::clone(&refresh_ui);
        clip_dd.connect_selected_notify(move |dd| {
            if let Some((cid, _, dur)) = entries_c.get(dd.selected() as usize) {
                *cid_ref.borrow_mut() = Some(cid.clone());
                dur_ref.set(*dur);
                ph_ref.set(ph_ref.get().min(*dur));
                ref_ui(false);
            }
        });
    }

    // Model / resolution changes persist on AvatarProfile
    {
        let prof_ref = Rc::clone(&profile_state);
        let cfg_dir = deps.config_dir.clone();
        let ref_ui = Rc::clone(&refresh_ui);
        model_dd.connect_selected_notify(move |dd| {
            if let Some(&(id, _)) = FAL_PHOTO_AVATAR_MODELS.get(dd.selected() as usize) {
                {
                    let mut p = prof_ref.borrow_mut();
                    p.avatar_model = id.to_string();
                    let _ = avatar_store::save_avatar_profile(&cfg_dir, &p);
                }
                ref_ui(false);
            }
        });
    }
    {
        let prof_ref = Rc::clone(&profile_state);
        let cfg_dir = deps.config_dir.clone();
        let ref_ui = Rc::clone(&refresh_ui);
        res_dd.connect_selected_notify(move |dd| {
            if let Some(&res) = FAL_VIDEO_RESOLUTIONS.get(dd.selected() as usize) {
                {
                    let mut p = prof_ref.borrow_mut();
                    p.avatar_resolution = res.to_string();
                    let _ = avatar_store::save_avatar_profile(&cfg_dir, &p);
                }
                ref_ui(false);
            }
        });
    }

    // Play / Pause transport timer
    {
        let play_ref = Rc::clone(&playing);
        let ph_ref = Rc::clone(&playhead_sec);
        let dur_ref = Rc::clone(&clip_dur_state);
        let cues_ref = Rc::clone(&cues);
        let icon_slot = play_icon_slot.clone();
        let lbl_ref = play_lbl.clone();
        let ref_ui = Rc::clone(&refresh_ui);
        let d_weak = dialog.downgrade();

        play_btn.connect_clicked(move |_| {
            let next = !play_ref.get();
            play_ref.set(next);
            while let Some(ch) = icon_slot.first_child() {
                icon_slot.remove(&ch);
            }
            if next {
                icon_slot.append(&lucide_image(
                    VectorIcon::Pause,
                    14,
                    "#e2e8f0",
                    "media-playback-pause-symbolic",
                ));
                lbl_ref.set_text("Pause");
                let (_, _, _, scale_dur) = compute_studio_stats(&cues_ref.borrow(), dur_ref.get());
                if ph_ref.get() >= scale_dur - 0.05 {
                    ph_ref.set(0.0);
                }
                let play_t = Rc::clone(&play_ref);
                let ph_t = Rc::clone(&ph_ref);
                let dur_t = Rc::clone(&dur_ref);
                let cues_t = Rc::clone(&cues_ref);
                let icon_t = icon_slot.clone();
                let lbl_t = lbl_ref.clone();
                let ui_t = Rc::clone(&ref_ui);
                let dw = d_weak.clone();
                let last_tick = Rc::new(Cell::new(Instant::now()));
                gtk4::glib::timeout_add_local(Duration::from_millis(33), move || {
                    if !play_t.get() || dw.upgrade().is_none() {
                        return gtk4::glib::ControlFlow::Break;
                    }
                    let now = Instant::now();
                    let dt = now.duration_since(last_tick.replace(now)).as_secs_f64();
                    let (_, _, _, max_dur) = compute_studio_stats(&cues_t.borrow(), dur_t.get());
                    let next_ph = ph_t.get() + dt;
                    if next_ph >= max_dur {
                        ph_t.set(max_dur);
                        play_t.set(false);
                        while let Some(ch) = icon_t.first_child() {
                            icon_t.remove(&ch);
                        }
                        icon_t.append(&lucide_image(
                            VectorIcon::Play,
                            14,
                            "#e2e8f0",
                            "media-playback-start-symbolic",
                        ));
                        lbl_t.set_text("Play");
                        ui_t(false);
                        return gtk4::glib::ControlFlow::Break;
                    }
                    ph_t.set(next_ph);
                    ui_t(false);
                    gtk4::glib::ControlFlow::Continue
                });
            } else {
                icon_slot.append(&lucide_image(
                    VectorIcon::Play,
                    14,
                    "#e2e8f0",
                    "media-playback-start-symbolic",
                ));
                lbl_ref.set_text("Play");
            }
        });
    }

    // Add cue at playhead
    {
        let cues_ref = Rc::clone(&cues);
        let sel_ref = Rc::clone(&selected_idx);
        let ph_ref = Rc::clone(&playhead_sec);
        let ref_ui = Rc::clone(&refresh_ui);
        add_cue_btn.connect_clicked(move |_| {
            let idx = insert_cue_at(&mut cues_ref.borrow_mut(), ph_ref.get());
            sel_ref.set(Some(idx));
            ref_ui(true);
        });
    }

    // Remove selected cue
    {
        let cues_ref = Rc::clone(&cues);
        let sel_ref = Rc::clone(&selected_idx);
        let ref_ui = Rc::clone(&refresh_ui);
        del_cue_btn.connect_clicked(move |_| {
            if let Some(idx) = sel_ref.get() {
                let mut list = cues_ref.borrow_mut();
                if idx < list.len() {
                    list.remove(idx);
                    let next_sel = if list.is_empty() {
                        None
                    } else {
                        Some(idx.min(list.len() - 1))
                    };
                    drop(list);
                    sel_ref.set(next_sel);
                    ref_ui(true);
                }
            }
        });
    }

    // Start time spin & nudge & snap
    {
        let cues_ref = Rc::clone(&cues);
        let sel_ref = Rc::clone(&selected_idx);
        let sync_ref = Rc::clone(&syncing);
        let ref_ui = Rc::clone(&refresh_ui);
        start_spin.connect_value_changed(move |sp| {
            if sync_ref.get() {
                return;
            }
            if let Some(idx) = sel_ref.get() {
                if let Some(c) = cues_ref.borrow_mut().get_mut(idx) {
                    c.start_sec = sp.value().max(0.0);
                }
                ref_ui(false);
            }
        });
    }
    for (btn, delta) in [(&nudge_m_btn, -0.5_f64), (&nudge_p_btn, 0.5_f64)] {
        let cues_ref = Rc::clone(&cues);
        let sel_ref = Rc::clone(&selected_idx);
        let dur_ref = Rc::clone(&clip_dur_state);
        let ref_ui = Rc::clone(&refresh_ui);
        btn.connect_clicked(move |_| {
            if let Some(idx) = sel_ref.get() {
                let max_s = dur_ref.get().max(1.0) + 60.0;
                nudge_cue_start(&mut cues_ref.borrow_mut(), idx, delta, max_s);
                ref_ui(false);
            }
        });
    }
    {
        let cues_ref = Rc::clone(&cues);
        let sel_ref = Rc::clone(&selected_idx);
        let ph_ref = Rc::clone(&playhead_sec);
        let ref_ui = Rc::clone(&refresh_ui);
        snap_btn.connect_clicked(move |_| {
            if let Some(idx) = sel_ref.get() {
                if let Some(c) = cues_ref.borrow_mut().get_mut(idx) {
                    c.start_sec = ph_ref.get().max(0.0);
                }
                ref_ui(false);
            }
        });
    }

    // Script block TextBuffer live edits
    {
        let cues_ref = Rc::clone(&cues);
        let sel_ref = Rc::clone(&selected_idx);
        let sync_ref = Rc::clone(&syncing);
        let ref_ui = Rc::clone(&refresh_ui);
        script_buf.connect_changed(move |buf| {
            if sync_ref.get() {
                return;
            }
            if let Some(idx) = sel_ref.get() {
                let text = buf.text(&buf.start_iter(), &buf.end_iter(), false).to_string();
                if let Some(c) = cues_ref.borrow_mut().get_mut(idx) {
                    c.text = text;
                }
                ref_ui(false);
            }
        });
    }

    // Interactive timeline click / double-click / drag (grouped) + hover/drag cursors
    {
        let last_tl_cur = Rc::new(Cell::new("default"));
        let apply_tl_cur: Rc<dyn Fn(&'static str)> = {
            let slot = Rc::clone(&last_tl_cur);
            let cv = timeline_canvas.clone();
            Rc::new(move |name: &'static str| {
                if slot.replace(name) != name {
                    cv.set_cursor_from_name(Some(name));
                }
            })
        };

        let click = gtk4::GestureClick::new();
        click.set_button(1);
        let cues_c = Rc::clone(&cues);
        let sel_c = Rc::clone(&selected_idx);
        let dur_c = Rc::clone(&clip_dur_state);
        let ph_c = Rc::clone(&playhead_sec);
        let area_c = timeline_canvas.clone();
        let ref_ui = Rc::clone(&refresh_ui);
        click.connect_pressed(move |_, n_press, x, _y| {
            let wf = area_c.width().max(1) as f64;
            let (_, _, _, scale_dur) = compute_studio_stats(&cues_c.borrow(), dur_c.get());
            let sec = (((x - 4.0) / (wf - 8.0).max(1.0)).clamp(0.0, 1.0)) * scale_dur;
            let hit = active_cue_at(&cues_c.borrow(), sec);
            if let Some(idx) = hit {
                sel_c.set(Some(idx));
                ph_c.set(sec);
                ref_ui(true);
            } else if n_press >= 2 {
                let idx = insert_cue_at(&mut cues_c.borrow_mut(), sec);
                sel_c.set(Some(idx));
                ph_c.set(sec);
                ref_ui(true);
            } else {
                ph_c.set(sec);
                ref_ui(false);
            }
        });

        let drag = gtk4::GestureDrag::new();
        drag.set_button(1);
        let drag_cue: Rc<Cell<Option<(usize, f64)>>> = Rc::new(Cell::new(None));
        {
            let cues_b = Rc::clone(&cues);
            let dur_b = Rc::clone(&clip_dur_state);
            let area_b = timeline_canvas.clone();
            let dc_b = Rc::clone(&drag_cue);
            let set_cur = Rc::clone(&apply_tl_cur);
            drag.connect_drag_begin(move |g, x, _y| {
                let wf = area_b.width().max(1) as f64;
                let cues_list = cues_b.borrow();
                let (_, _, _, scale_dur) = compute_studio_stats(&cues_list, dur_b.get());
                let sec = (((x - 4.0) / (wf - 8.0).max(1.0)).clamp(0.0, 1.0)) * scale_dur;
                let hit = active_cue_at(&cues_list, sec).map(|i| (i, cues_list[i].start_sec));
                if hit.is_some() {
                    g.set_state(gtk4::EventSequenceState::Claimed);
                    set_cur("grabbing");
                }
                dc_b.set(hit);
            });
        }
        {
            let cues_u = Rc::clone(&cues);
            let dur_u = Rc::clone(&clip_dur_state);
            let area_u = timeline_canvas.clone();
            let dc_u = Rc::clone(&drag_cue);
            let ref_ui = Rc::clone(&refresh_ui);
            drag.connect_drag_update(move |_, ox, _oy| {
                let Some((idx, start0)) = dc_u.get() else {
                    return;
                };
                let wf = area_u.width().max(1) as f64;
                let (_, _, _, scale_dur) = compute_studio_stats(&cues_u.borrow(), dur_u.get());
                let dt = (ox / (wf - 8.0).max(1.0)) * scale_dur;
                if let Some(c) = cues_u.borrow_mut().get_mut(idx) {
                    c.start_sec = (start0 + dt).max(0.0);
                }
                ref_ui(false);
            });
        }
        {
            let dc_e = Rc::clone(&drag_cue);
            let set_cur = Rc::clone(&apply_tl_cur);
            drag.connect_drag_end(move |_, _, _| {
                dc_e.set(None);
                set_cur("default");
            });
        }
        {
            let dc_c = Rc::clone(&drag_cue);
            let set_cur = Rc::clone(&apply_tl_cur);
            drag.connect_cancel(move |_, _| {
                dc_c.set(None);
                set_cur("default");
            });
        }
        timeline_canvas.add_controller(click.clone());
        timeline_canvas.add_controller(drag.clone());
        drag.group_with(&click);

        let motion = gtk4::EventControllerMotion::new();
        {
            let cues_m = Rc::clone(&cues);
            let dur_m = Rc::clone(&clip_dur_state);
            let dc_m = Rc::clone(&drag_cue);
            let area_m = timeline_canvas.clone();
            let set_cur = Rc::clone(&apply_tl_cur);
            motion.connect_motion(move |_, x, _y| {
                if dc_m.get().is_some() {
                    return;
                }
                let wf = area_m.width().max(1) as f64;
                let cues_list = cues_m.borrow();
                let (_, _, _, scale_dur) = compute_studio_stats(&cues_list, dur_m.get());
                let sec = (((x - 4.0) / (wf - 8.0).max(1.0)).clamp(0.0, 1.0)) * scale_dur;
                set_cur(if active_cue_at(&cues_list, sec).is_some() {
                    "pointer"
                } else {
                    "default"
                });
            });
        }
        {
            let dc_l = Rc::clone(&drag_cue);
            let set_cur = Rc::clone(&apply_tl_cur);
            motion.connect_leave(move |_| {
                if dc_l.get().is_none() {
                    set_cur("default");
                }
            });
        }
        timeline_canvas.add_controller(motion);
    }

    // Generate Idle Loop button (background thread via `avatar_store::ensure_avatar_idle_loop`)
    {
        let vault_ref = Rc::clone(&deps.vault);
        let cfg_dir = deps.config_dir.clone();
        let prof_ref = Rc::clone(&profile_state);
        let busy_ref = Rc::clone(&busy);
        let c_flag = Arc::clone(&cancel_flag);
        let prog_bar = progress_bar.clone();
        let note_l = note_lbl.clone();
        let ref_ui = Rc::clone(&refresh_ui);
        let d_weak = dialog.downgrade();

        gen_idle_btn.connect_clicked(move |_| {
            if busy_ref.get() {
                return;
            }
            let api_key = match settings_store::resolve_tts_api_key(vault_ref.as_ref(), "fal") {
                Ok((Some(sec), _)) if !sec.is_empty() => sec.expose().to_string(),
                _ => {
                    note_l.set_text(if fr {
                        "Clé API fal.ai manquante — configurez-la dans Paramètres IA → Voix & Lip-Sync."
                    } else {
                        "Missing fal.ai API key — add it in AI Settings → Voice & Lip-Sync."
                    });
                    return;
                }
            };
            busy_ref.set(true);
            c_flag.store(false, Ordering::Relaxed);
            prog_bar.set_visible(true);
            prog_bar.set_fraction(0.1);
            prog_bar.set_text(Some(if fr {
                "Génération de la boucle Idle…"
            } else {
                "Generating Idle Loop…"
            }));
            ref_ui(false);

            enum IdleMsg {
                Progress(String),
                Done(anyhow::Result<PathBuf>),
            }
            let (tx, rx) = mpsc::channel::<IdleMsg>();
            let dir_w = cfg_dir.clone();
            let cancel_w = Arc::clone(&c_flag);
            let prof_snap = prof_ref.borrow().clone();
            std::thread::spawn(move || {
                let tx_p = tx.clone();
                let res = avatar_store::ensure_avatar_idle_loop(
                    &dir_w,
                    &api_key,
                    Some(&prof_snap.avatar_model),
                    Some(&prof_snap.avatar_resolution),
                    &cancel_w,
                    &mut |msg| {
                        let _ = tx_p.send(IdleMsg::Progress(msg.to_string()));
                    },
                );
                let _ = tx.send(IdleMsg::Done(res));
            });

            let busy_p = Rc::clone(&busy_ref);
            let prof_p = Rc::clone(&prof_ref);
            let dir_p = cfg_dir.clone();
            let pb_p = prog_bar.clone();
            let note_p = note_l.clone();
            let ui_p = Rc::clone(&ref_ui);
            let dw = d_weak.clone();
            gtk4::glib::timeout_add_local(Duration::from_millis(80), move || {
                if dw.upgrade().is_none() {
                    return gtk4::glib::ControlFlow::Break;
                }
                while let Ok(msg) = rx.try_recv() {
                    match msg {
                        IdleMsg::Progress(txt) => {
                            pb_p.pulse();
                            pb_p.set_text(Some(&txt));
                        }
                        IdleMsg::Done(res) => {
                            busy_p.set(false);
                            pb_p.set_visible(false);
                            *prof_p.borrow_mut() = avatar_store::load_avatar_profile(&dir_p);
                            match res {
                                Ok(_) => note_p.set_text(if fr {
                                    "✓ Boucle Idle générée et mise en cache."
                                } else {
                                    "✓ Idle Loop generated and cached."
                                }),
                                Err(err) => note_p.set_text(&format!("{err:#}")),
                            }
                            ui_p(false);
                            return gtk4::glib::ControlFlow::Break;
                        }
                    }
                }
                gtk4::glib::ControlFlow::Continue
            });
        });
    }

    // Cancel footer button
    {
        let c_flag = Arc::clone(&cancel_flag);
        let busy_ref = Rc::clone(&busy);
        let d_ref = dialog.clone();
        cancel_btn.connect_clicked(move |_| {
            c_flag.store(true, Ordering::Relaxed);
            if !busy_ref.get() {
                d_ref.close();
            }
        });
    }

    // Generate Avatar Cam button (background thread via `avatar_store::generate_avatar_timeline`
    // + attach into document with Undo via `attach_generated_avatar_timeline_to_doc`)
    {
        let doc_ref = Rc::clone(&deps.doc);
        let hist_ref = Rc::clone(&deps.history);
        let vault_ref = Rc::clone(&deps.vault);
        let settings_ref = Rc::clone(&deps.settings);
        let cfg_dir = deps.config_dir;
        let on_changed = Rc::clone(&deps.on_doc_changed);
        let cues_ref = Rc::clone(&cues);
        let cid_ref = Rc::clone(&target_clip_id);
        let dur_ref = Rc::clone(&clip_dur_state);
        let prof_ref = Rc::clone(&profile_state);
        let busy_ref = Rc::clone(&busy);
        let c_flag = Arc::clone(&cancel_flag);
        let prog_bar = progress_bar.clone();
        let note_l = note_lbl.clone();
        let ref_ui = Rc::clone(&refresh_ui);
        let locale_str = catalog.locale.clone();
        let d_weak = dialog.downgrade();

        generate_btn.connect_clicked(move |_| {
            if busy_ref.get() {
                return;
            }
            let mut segments: Vec<AvatarTimelineCueInput> = cues_ref
                .borrow()
                .iter()
                .filter(|c| !c.text.trim().is_empty())
                .map(|c| AvatarTimelineCueInput {
                    start_sec: c.start_sec.max(0.0),
                    text: c.text.trim().to_string(),
                })
                .collect();
            if segments.is_empty() {
                note_l.set_text(if fr {
                    "Écrivez au moins un bloc de parole avant de générer."
                } else {
                    "Write at least one speech cue before generating your avatar."
                });
                return;
            }
            segments.sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));

            let api_key = match settings_store::resolve_tts_api_key(vault_ref.as_ref(), "fal") {
                Ok((Some(sec), _)) if !sec.is_empty() => sec.expose().to_string(),
                _ => {
                    note_l.set_text(if fr {
                        "Clé API fal.ai manquante — configurez-la dans Paramètres IA → Voix & Lip-Sync."
                    } else {
                        "Missing fal.ai API key — add it in AI Settings → Voice & Lip-Sync."
                    });
                    return;
                }
            };
            if !prof_ref.borrow().has_portrait() {
                note_l.set_text(if fr {
                    "Aucun portrait avatar — enregistrez d'abord une référence dans Voix & Lip-Sync."
                } else {
                    "No avatar portrait yet — configure a reference in Voice & Lip-Sync first."
                });
                return;
            }

            busy_ref.set(true);
            c_flag.store(false, Ordering::Relaxed);
            prog_bar.set_visible(true);
            prog_bar.set_fraction(0.05);
            prog_bar.set_text(Some(if fr {
                "Génération de la caméra avatar…"
            } else {
                "Generating Avatar Cam…"
            }));
            ref_ui(false);

            enum GenMsg {
                Progress(String),
                Done(anyhow::Result<avatar_store::GeneratedAvatarTimelineOutcome>),
            }
            let (tx, rx) = mpsc::channel::<GenMsg>();
            let dir_w = cfg_dir.clone();
            let cancel_w = Arc::clone(&c_flag);
            let prof_snap = prof_ref.borrow().clone();
            let voice_model = settings_ref.borrow().tts_audio_config.fal_voice_model.clone();
            let clip_dur = dur_ref.get().max(1.0);
            let lang_w = locale_str.clone();
            std::thread::spawn(move || {
                let tx_p = tx.clone();
                let res = avatar_store::generate_avatar_timeline(
                    &dir_w,
                    &api_key,
                    &GenerateAvatarTimelineRequest {
                        target_duration_sec: clip_dur,
                        segments,
                        voice_model: Some(voice_model),
                        avatar_model: Some(prof_snap.avatar_model),
                        resolution: Some(prof_snap.avatar_resolution),
                        prompt: None,
                        language: Some(lang_w),
                    },
                    &cancel_w,
                    &mut |msg| {
                        let _ = tx_p.send(GenMsg::Progress(msg.to_string()));
                    },
                );
                let _ = tx.send(GenMsg::Done(res));
            });

            let doc_p = Rc::clone(&doc_ref);
            let hist_p = Rc::clone(&hist_ref);
            let ch_p = Rc::clone(&on_changed);
            let cid_p = Rc::clone(&cid_ref);
            let busy_p = Rc::clone(&busy_ref);
            let prof_p = Rc::clone(&prof_ref);
            let dir_p = cfg_dir.clone();
            let pb_p = prog_bar.clone();
            let note_p = note_l.clone();
            let ui_p = Rc::clone(&ref_ui);
            let lang_p = locale_str.clone();
            let dw = d_weak.clone();

            gtk4::glib::timeout_add_local(Duration::from_millis(80), move || {
                if dw.upgrade().is_none() {
                    return gtk4::glib::ControlFlow::Break;
                }
                while let Ok(msg) = rx.try_recv() {
                    match msg {
                        GenMsg::Progress(txt) => {
                            pb_p.pulse();
                            pb_p.set_text(Some(&txt));
                        }
                        GenMsg::Done(res) => {
                            busy_p.set(false);
                            pb_p.set_visible(false);
                            *prof_p.borrow_mut() = avatar_store::load_avatar_profile(&dir_p);
                            match res {
                                Ok(outcome) => {
                                    let (w, h) = match outcome.resolution.as_str() {
                                        "480p" => (854, 480),
                                        "1080p" => (1920, 1080),
                                        _ => (1280, 720),
                                    };
                                    let cue_tuples: Vec<(f64, f64, String)> = outcome
                                        .cues
                                        .iter()
                                        .map(|c| (c.start_sec, c.end_sec, c.text.clone()))
                                        .collect();
                                    let video_str = outcome.video_path.to_string_lossy().into_owned();
                                    let audio_str = outcome.audio_path.to_string_lossy().into_owned();
                                    let target_cid = cid_p.borrow().clone();
                                    let attach_res = {
                                        let mut d = doc_p.borrow_mut();
                                        let prev = d.clone();
                                        let r = attach_generated_avatar_timeline_to_doc(
                                            &mut d,
                                            &video_str,
                                            &audio_str,
                                            &cue_tuples,
                                            outcome.duration_sec,
                                            w,
                                            h,
                                            &lang_p,
                                            target_cid.as_deref(),
                                        );
                                        if r.is_ok() {
                                            hist_p
                                                .borrow_mut()
                                                .push_snapshot("Generate AI Avatar", prev);
                                        }
                                        r
                                    };
                                    match attach_res {
                                        Ok(_) => {
                                            ch_p();
                                            if let Some(dlg) = dw.upgrade() {
                                                dlg.close();
                                            }
                                        }
                                        Err(err) => {
                                            note_p.set_text(&format!("Attach failed: {err:#}"));
                                            ui_p(false);
                                        }
                                    }
                                }
                                Err(err) => {
                                    note_p.set_text(&format!("{err:#}"));
                                    ui_p(false);
                                }
                            }
                            return gtk4::glib::ControlFlow::Break;
                        }
                    }
                }
                gtk4::glib::ControlFlow::Continue
            });
        });
    }

    apply_interactive_cursors(&root);
    dialog.set_child(Some(&root));
    dialog
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn avatar_studio_cue_insert_nudge_active_and_stats() {
        let mut cues = Vec::new();
        let i1 = insert_cue_at(&mut cues, 4.0);
        assert_eq!(i1, 0);
        cues[i1].text = "Hello world from OpenScreen.".to_string();

        let i0 = insert_cue_at(&mut cues, 1.0);
        assert_eq!(i0, 0);
        cues[i0].text = "Intro line.".to_string();
        assert_eq!(cues.len(), 2);
        assert!((cues[0].start_sec - 1.0).abs() < 1e-6);
        assert!((cues[1].start_sec - 4.0).abs() < 1e-6);

        nudge_cue_start(&mut cues, 0, -2.0, 20.0);
        assert!((cues[0].start_sec - 0.0).abs() < 1e-6);
        assert_eq!(active_cue_at(&cues, 0.2), Some(0));
        assert_eq!(active_cue_at(&cues, 4.2), Some(1));

        let (count, speech, idle, scale) = compute_studio_stats(&cues, 10.0);
        assert_eq!(count, 2);
        assert!(speech > 1.5);
        assert!(idle > 0.0);
        assert!(scale >= 10.0);
    }
}
