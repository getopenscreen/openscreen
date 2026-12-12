//! Full GTK4 + Libadwaita Editor Shell (`adw::ApplicationWindow`) assembling:
//! - `AdwHeaderBar` (`Media` / `Edit` / `Rec`, Dark/Light `AdwStyleManager`, 18 locales)
//! - `ChatStripPanel` (Markdown + `openscreen_core::ai`)
//! - `InteractivePreviewStage` (Vulkan/DMA-BUF zero-copy + `GtkGLArea` + `GtkOverlay`)
//! - `FloatingInspector` (6 facets + Selection + `TranscriptPane` Pango)
//! - `V4Timeline` multi-track `GtkDrawingArea`
//! - `ExportDialog` & `PreferencesDialog`

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use gtk4::gdk;
use libadwaita as adw;
use openscreen_core::commands::CommandHistory;
use openscreen_core::document::{create_empty_document, AxcutDocument};
use openscreen_core::store::ProjectStore;

use crate::audio::{open_best_audio_sink, LiveAudioEngine};
use crate::gpu_surface::InteractivePreviewStage;
use crate::i18n::{apply_gtk_locale_direction, LocaleCatalog};
use crate::secrets_linux::{LinuxPreferencesBundle, LinuxSecretServiceStore};
use crate::theme::{apply_adwaita_theme, ThemeMode, ThemeTokens};
use crate::ui_state::{
    add_text_annotation_with_history, add_trim_with_history, add_zoom_with_history,
    is_recording_muted, split_clip_with_history, toggle_mute_recording_with_history, EditorMode,
    ExportDialogState, TimelineSelection,
};
use crate::widgets::chat_panel::ChatStripPanelWidget;
use crate::widgets::dialogs::{build_export_dialog, build_preferences_dialog};
use crate::widgets::header_bar::{HeaderBarCallbacks, HeaderBarWidget};
use crate::widgets::inspector::FloatingInspectorWidget;
use crate::widgets::timeline::{TimelineCallbacks, V4TimelineWidget};
use crate::widgets::transcript::TranscriptPaneWidget;

pub struct OpenScreenAppWindow {
    pub window: adw::ApplicationWindow,
    pub doc: Rc<RefCell<AxcutDocument>>,
    pub catalog: Rc<RefCell<LocaleCatalog>>,
    pub tokens: Rc<RefCell<ThemeTokens>>,
    pub header: Rc<HeaderBarWidget>,
    pub stage: Rc<InteractivePreviewStage>,
    pub timeline: Rc<V4TimelineWidget>,
    pub inspector: Rc<FloatingInspectorWidget>,
    pub chat: Rc<ChatStripPanelWidget>,
    pub css_provider: gtk4::CssProvider,
}

impl OpenScreenAppWindow {
    pub fn build(
        app: &adw::Application,
        initial_doc: Option<AxcutDocument>,
        projects_root: PathBuf,
    ) -> Rc<Self> {
        let doc = Rc::new(RefCell::new(initial_doc.unwrap_or_else(|| {
            create_empty_document("linux_default", "Untitled Project", "2026-01-01T00:00:00Z")
        })));
        let theme_mode = ThemeMode::Dark;
        let tokens = Rc::new(RefCell::new(apply_adwaita_theme(theme_mode)));
        let catalog = Rc::new(RefCell::new(LocaleCatalog::load_default("en")));
        apply_gtk_locale_direction(&catalog.borrow());

        let css_provider = gtk4::CssProvider::new();
        css_provider.load_from_string(&tokens.borrow().to_gtk_css());
        if let Some(display) = gdk::Display::default() {
            gtk4::style_context_add_provider_for_display(
                &display,
                &css_provider,
                gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }

        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("OpenScreen")
            .default_width(1360)
            .default_height(840)
            .build();
        window.add_css_class("openscreen-root");

        let config_dir = projects_root.join("config");
        let vault = Rc::new(LinuxSecretServiceStore::open_default());
        let prefs_bundle = Rc::new(RefCell::new(LinuxPreferencesBundle::load_from_dir(&config_dir)));
        let export_state = Rc::new(RefCell::new(ExportDialogState::default()));
        let store = Rc::new(ProjectStore::new(projects_root));
        let timeline_sec = Rc::new(RefCell::new(0.0_f64));
        let rtl_flag = Rc::new(RefCell::new(catalog.borrow().rtl));
        let dirty_flag = Rc::new(RefCell::new(false));
        let history = Rc::new(RefCell::new(CommandHistory::new(50)));
        let audio_engine = Rc::new(RefCell::new(LiveAudioEngine::new(open_best_audio_sink())));
        audio_engine.borrow_mut().clock.mute_recording = is_recording_muted(&doc.borrow());

        // Forward references via Rc<RefCell<Option<...>>> for clean cross-widget signaling
        let timeline_slot: Rc<RefCell<Option<Rc<V4TimelineWidget>>>> = Rc::new(RefCell::new(None));
        let inspector_slot: Rc<RefCell<Option<Rc<FloatingInspectorWidget>>>> =
            Rc::new(RefCell::new(None));
        let stage_slot: Rc<RefCell<Option<Rc<InteractivePreviewStage>>>> =
            Rc::new(RefCell::new(None));
        let header_slot: Rc<RefCell<Option<Rc<HeaderBarWidget>>>> = Rc::new(RefCell::new(None));
        let chat_slot: Rc<RefCell<Option<Rc<ChatStripPanelWidget>>>> = Rc::new(RefCell::new(None));

        let on_seek: Rc<dyn Fn(f64)> = {
            let sec_ref = Rc::clone(&timeline_sec);
            let stg_slot = Rc::clone(&stage_slot);
            let tl_slot = Rc::clone(&timeline_slot);
            let aud_ref = Rc::clone(&audio_engine);
            let doc_ref = Rc::clone(&doc);
            Rc::new(move |sec: f64| {
                *sec_ref.borrow_mut() = sec;
                aud_ref.borrow_mut().clock.seek(sec, &doc_ref.borrow());
                if let Some(s) = stg_slot.borrow().as_ref() {
                    s.set_timeline_sec(sec);
                }
                if let Some(t) = tl_slot.borrow().as_ref() {
                    let playing = aud_ref.borrow().clock.playing;
                    t.refresh(sec, playing);
                }
            })
        };

        let on_doc_changed: Rc<dyn Fn()> = {
            let dirty_ref = Rc::clone(&dirty_flag);
            let hdr_slot = Rc::clone(&header_slot);
            let cat_ref = Rc::clone(&catalog);
            let tl_slot = Rc::clone(&timeline_slot);
            let stg_slot = Rc::clone(&stage_slot);
            let insp_slot = Rc::clone(&inspector_slot);
            let hist_ref = Rc::clone(&history);
            let sec_ref = Rc::clone(&timeline_sec);
            let aud_ref = Rc::clone(&audio_engine);
            let doc_ref = Rc::clone(&doc);
            let seek_ref = Rc::clone(&on_seek);
            Rc::new(move || {
                *dirty_ref.borrow_mut() = true;
                if let Some(h) = hdr_slot.borrow().as_ref() {
                    h.apply_locale(&cat_ref.borrow(), true);
                    let hist = hist_ref.borrow();
                    h.set_undo_redo_state(hist.can_undo(), hist.can_redo());
                }
                if let Some(t) = tl_slot.borrow().as_ref() {
                    t.refresh(*sec_ref.borrow(), aud_ref.borrow().clock.playing);
                }
                if let Some(s) = stg_slot.borrow().as_ref() {
                    s.overlay_canvas.queue_draw();
                }
                if let Some(i) = insp_slot.borrow().as_ref() {
                    i.transcript_pane
                        .refresh(&doc_ref, &cat_ref.borrow(), &seek_ref);
                }
            })
        };

        let do_undo: Rc<dyn Fn()> = {
            let hist_ref = Rc::clone(&history);
            let doc_ref = Rc::clone(&doc);
            let aud_ref = Rc::clone(&audio_engine);
            let changed_cb = Rc::clone(&on_doc_changed);
            Rc::new(move || {
                let applied = hist_ref
                    .borrow_mut()
                    .undo(&mut doc_ref.borrow_mut())
                    .is_some();
                if applied {
                    aud_ref.borrow_mut().clock.mute_recording = is_recording_muted(&doc_ref.borrow());
                    changed_cb();
                }
            })
        };

        let do_redo: Rc<dyn Fn()> = {
            let hist_ref = Rc::clone(&history);
            let doc_ref = Rc::clone(&doc);
            let aud_ref = Rc::clone(&audio_engine);
            let changed_cb = Rc::clone(&on_doc_changed);
            Rc::new(move || {
                let applied = hist_ref
                    .borrow_mut()
                    .redo(&mut doc_ref.borrow_mut())
                    .is_some();
                if applied {
                    aud_ref.borrow_mut().clock.mute_recording = is_recording_muted(&doc_ref.borrow());
                    changed_cb();
                }
            })
        };

        let transcript_pane = TranscriptPaneWidget::new(
            Rc::clone(&doc),
            Rc::clone(&history),
            Rc::clone(&catalog),
            Rc::clone(&on_seek),
            Rc::clone(&on_doc_changed),
        );

        let inspector = Rc::new(FloatingInspectorWidget::new(
            &catalog.borrow(),
            transcript_pane,
            Rc::new(|_facet| {}),
            {
                let insp_slot = Rc::clone(&inspector_slot);
                Rc::new(move || {
                    if let Some(i) = insp_slot.borrow().as_ref() {
                        i.show_selection(None);
                    }
                })
            },
        ));
        *inspector_slot.borrow_mut() = Some(Rc::clone(&inspector));

        let stage = Rc::new(InteractivePreviewStage::new(
            Rc::clone(&doc),
            Rc::clone(&tokens),
            {
                let insp_slot = Rc::clone(&inspector_slot);
                Rc::new(move |hit_id| {
                    if let Some(i) = insp_slot.borrow().as_ref() {
                        let sel = hit_id.map(TimelineSelection::Annotation);
                        i.show_selection(sel.as_ref());
                    }
                })
            },
            {
                let changed_cb = Rc::clone(&on_doc_changed);
                Rc::new(move |completed| {
                    if completed {
                        changed_cb();
                    }
                })
            },
        ));
        *stage_slot.borrow_mut() = Some(Rc::clone(&stage));

        let timeline = Rc::new(V4TimelineWidget::new(
            Rc::clone(&doc),
            Rc::clone(&timeline_sec),
            Rc::clone(&rtl_flag),
            Rc::clone(&tokens),
            TimelineCallbacks {
                on_seek: Rc::clone(&on_seek),
                on_select: {
                    let insp_slot = Rc::clone(&inspector_slot);
                    Rc::new(move |sel| {
                        if let Some(i) = insp_slot.borrow().as_ref() {
                            i.show_selection(sel.as_ref());
                        }
                    })
                },
                on_toggle_play: {
                    let aud_ref = Rc::clone(&audio_engine);
                    let tl_slot = Rc::clone(&timeline_slot);
                    let sec_ref = Rc::clone(&timeline_sec);
                    Rc::new(move || {
                        let mut eng = aud_ref.borrow_mut();
                        eng.clock.playing = !eng.clock.playing;
                        if let Some(t) = tl_slot.borrow().as_ref() {
                            t.refresh(*sec_ref.borrow(), eng.clock.playing);
                        }
                    })
                },
                on_toggle_mute: {
                    let aud_ref = Rc::clone(&audio_engine);
                    let doc_ref = Rc::clone(&doc);
                    let hist_ref = Rc::clone(&history);
                    let changed_cb = Rc::clone(&on_doc_changed);
                    Rc::new(move || {
                        if let Ok(muted) = toggle_mute_recording_with_history(
                            &mut hist_ref.borrow_mut(),
                            &mut doc_ref.borrow_mut(),
                        ) {
                            aud_ref.borrow_mut().clock.mute_recording = muted;
                            changed_cb();
                        }
                    })
                },
                on_split_at: {
                    let doc_ref = Rc::clone(&doc);
                    let hist_ref = Rc::clone(&history);
                    let changed_cb = Rc::clone(&on_doc_changed);
                    Rc::new(move |sec| {
                        if matches!(
                            split_clip_with_history(
                                &mut hist_ref.borrow_mut(),
                                &mut doc_ref.borrow_mut(),
                                sec,
                            ),
                            Ok(Some(_))
                        ) {
                            changed_cb();
                        }
                    })
                },
                on_add_trim: {
                    let doc_ref = Rc::clone(&doc);
                    let hist_ref = Rc::clone(&history);
                    let changed_cb = Rc::clone(&on_doc_changed);
                    Rc::new(move |sec| {
                        if add_trim_with_history(
                            &mut hist_ref.borrow_mut(),
                            &mut doc_ref.borrow_mut(),
                            sec,
                            sec + 1.5,
                        )
                        .is_ok()
                        {
                            changed_cb();
                        }
                    })
                },
                on_add_zoom: {
                    let doc_ref = Rc::clone(&doc);
                    let hist_ref = Rc::clone(&history);
                    let changed_cb = Rc::clone(&on_doc_changed);
                    Rc::new(move |sec| {
                        if add_zoom_with_history(
                            &mut hist_ref.borrow_mut(),
                            &mut doc_ref.borrow_mut(),
                            sec,
                            sec + 2.0,
                            2,
                            0.5,
                            0.5,
                        )
                        .is_ok()
                        {
                            changed_cb();
                        }
                    })
                },
                on_add_annotation: {
                    let doc_ref = Rc::clone(&doc);
                    let hist_ref = Rc::clone(&history);
                    let changed_cb = Rc::clone(&on_doc_changed);
                    Rc::new(move |sec| {
                        if add_text_annotation_with_history(
                            &mut hist_ref.borrow_mut(),
                            &mut doc_ref.borrow_mut(),
                            sec,
                            sec + 3.0,
                            "Callout",
                            25.0,
                            20.0,
                        )
                        .is_ok()
                        {
                            changed_cb();
                        }
                    })
                },
            },
        ));
        *timeline_slot.borrow_mut() = Some(Rc::clone(&timeline));

        let chat = Rc::new(ChatStripPanelWidget::new(
            Rc::clone(&doc),
            Rc::clone(&catalog),
            Rc::clone(&vault),
            Rc::clone(&prefs_bundle),
            Rc::clone(&on_doc_changed),
        ));
        *chat_slot.borrow_mut() = Some(Rc::clone(&chat));

        let title_str = doc.borrow().project.title.clone();
        let header = Rc::new(HeaderBarWidget::new(
            &title_str,
            theme_mode,
            &catalog.borrow(),
            HeaderBarCallbacks {
                on_mode_change: {
                    let ch_slot = Rc::clone(&chat_slot);
                    let insp_slot = Rc::clone(&inspector_slot);
                    let tl_slot = Rc::clone(&timeline_slot);
                    Rc::new(move |mode| {
                        let is_edit = mode == EditorMode::Edit;
                        if let Some(c) = ch_slot.borrow().as_ref() {
                            c.root.set_visible(is_edit);
                        }
                        if let Some(i) = insp_slot.borrow().as_ref() {
                            i.root.set_visible(is_edit);
                        }
                        if let Some(t) = tl_slot.borrow().as_ref() {
                            t.root.set_visible(is_edit);
                        }
                    })
                },
                on_theme_toggle: {
                    let tok_ref = Rc::clone(&tokens);
                    let css_ref = css_provider.clone();
                    let stg_ref = Rc::clone(&stage);
                    let tl_ref = Rc::clone(&timeline);
                    Rc::new(move |mode| {
                        let next = ThemeTokens::for_mode(mode);
                        *tok_ref.borrow_mut() = next;
                        css_ref.load_from_string(&next.to_gtk_css());
                        stg_ref.overlay_canvas.queue_draw();
                        tl_ref.drawing_area.queue_draw();
                    })
                },
                on_locale_change: {
                    let cat_ref = Rc::clone(&catalog);
                    let rtl_ref = Rc::clone(&rtl_flag);
                    let hdr_slot = Rc::clone(&header_slot);
                    let ch_slot = Rc::clone(&chat_slot);
                    let dirty_ref = Rc::clone(&dirty_flag);
                    let tl_slot = Rc::clone(&timeline_slot);
                    Rc::new(move |code| {
                        let next = LocaleCatalog::load_default(&code);
                        *rtl_ref.borrow_mut() = next.rtl;
                        *cat_ref.borrow_mut() = next.clone();
                        if let Some(h) = hdr_slot.borrow().as_ref() {
                            h.apply_locale(&next, *dirty_ref.borrow());
                        }
                        if let Some(c) = ch_slot.borrow().as_ref() {
                            c.refresh(&next);
                        }
                        if let Some(t) = tl_slot.borrow().as_ref() {
                            t.drawing_area.queue_draw();
                        }
                    })
                },
                on_toggle_chat: {
                    let ch_slot = Rc::clone(&chat_slot);
                    Rc::new(move |open| {
                        if let Some(c) = ch_slot.borrow().as_ref() {
                            c.root.set_visible(open);
                        }
                    })
                },
                on_save: {
                    let store_ref = Rc::clone(&store);
                    let doc_ref = Rc::clone(&doc);
                    let dirty_ref = Rc::clone(&dirty_flag);
                    let hdr_slot = Rc::clone(&header_slot);
                    let cat_ref = Rc::clone(&catalog);
                    Rc::new(move || {
                        if let Ok(saved) = store_ref.save_project(doc_ref.borrow().clone()) {
                            *doc_ref.borrow_mut() = saved;
                            *dirty_ref.borrow_mut() = false;
                            if let Some(h) = hdr_slot.borrow().as_ref() {
                                h.apply_locale(&cat_ref.borrow(), false);
                            }
                        }
                    })
                },
                on_undo: Rc::clone(&do_undo),
                on_redo: Rc::clone(&do_redo),
                on_export: {
                    let win_ref = window.clone();
                    let doc_ref = Rc::clone(&doc);
                    let exp_ref = Rc::clone(&export_state);
                    let cat_ref = Rc::clone(&catalog);
                    Rc::new(move || {
                        let dlg = build_export_dialog(
                            Rc::clone(&doc_ref),
                            Rc::clone(&exp_ref),
                            &cat_ref.borrow(),
                        );
                        dlg.present(Some(&win_ref));
                    })
                },
                on_open_preferences: {
                    let win_ref = window.clone();
                    let v_ref = Rc::clone(&vault);
                    let b_ref = Rc::clone(&prefs_bundle);
                    let dir_ref = config_dir.clone();
                    let cat_ref = Rc::clone(&catalog);
                    Rc::new(move || {
                        let dlg = build_preferences_dialog(
                            Rc::clone(&v_ref),
                            Rc::clone(&b_ref),
                            dir_ref.clone(),
                            &cat_ref.borrow(),
                        );
                        dlg.present(Some(&win_ref));
                    })
                },
            },
        ));
        *header_slot.borrow_mut() = Some(Rc::clone(&header));

        // Assemble main body: ToolbarView + horizontal workspace (Chat | Stage | Inspector) + V4Timeline
        let toolbar_view = adw::ToolbarView::new();
        toolbar_view.add_top_bar(&header.bar);

        let root_vbox = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        let main_hbox = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        main_hbox.set_vexpand(true);

        main_hbox.append(&chat.root);
        main_hbox.append(&stage.root);
        main_hbox.append(&inspector.root);

        root_vbox.append(&main_hbox);
        root_vbox.append(&timeline.root);
        toolbar_view.set_content(Some(&root_vbox));
        window.set_content(Some(&toolbar_view));

        // Keyboard shortcuts: Ctrl+Z (Undo), Ctrl+Shift+Z (Redo)
        let key_ctrl = gtk4::EventControllerKey::new();
        {
            let undo_cb = Rc::clone(&do_undo);
            let redo_cb = Rc::clone(&do_redo);
            key_ctrl.connect_key_pressed(move |_ctrl, keyval, _keycode, state| {
                let ctrl_down = state.contains(gdk::ModifierType::CONTROL_MASK);
                let shift_down = state.contains(gdk::ModifierType::SHIFT_MASK);
                if ctrl_down && (keyval == gdk::Key::z || keyval == gdk::Key::Z) {
                    if shift_down {
                        redo_cb();
                    } else {
                        undo_cb();
                    }
                    return gtk4::glib::Propagation::Stop;
                }
                gtk4::glib::Propagation::Proceed
            });
        }
        window.add_controller(key_ctrl);

        Rc::new(Self {
            window,
            doc,
            catalog,
            tokens,
            header,
            stage,
            timeline,
            inspector,
            chat,
            css_provider,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui_state::{InspectorFacet, V4TimelineModel};
    use crate::widgets::hud::HudWindowWidget;
    use crate::widgets::timeline::snapshot_timeline;
    use openscreen_core::document::{AssetKind, AxcutAsset, AxcutClip, RegionOrigin};
    use openscreen_core::store::next_unique_id;

    #[test]
    fn gtk4_libadwaita_widgets_construct_and_render_under_xvfb() {
        if gtk4::init().is_err() || adw::init().is_err() {
            // Headless container without X11/Xvfb display: skip widget instantiation safely.
            return;
        }
        let app = adw::Application::builder()
            .application_id("com.getopenscreen.OpenScreen.Test")
            .flags(gtk4::gio::ApplicationFlags::NON_UNIQUE)
            .build();
        let _ = app.register(gtk4::gio::Cancellable::NONE);
        let projects_root = std::env::temp_dir().join(format!("os_gtk_test_{}", next_unique_id("g")));
        let mut doc = create_empty_document("gtk_smoke", "GTK Smoke", "2026-01-01T00:00:00Z");
        doc.assets.push(AxcutAsset {
            id: "a1".into(),
            kind: AssetKind::Video,
            label: "Screen".into(),
            original_path: "screen.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(8.0),
            size_bytes: None,
            video: None,
            audio: None,
            transcription_failure: None,
            camera_track: None,
        });
        doc.timeline.clips.push(AxcutClip {
            id: "c1".into(),
            asset_id: "a1".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(8.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 8.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::System,
            reason: "Main".into(),
            crop_region: None,
            rotation: None,
        });

        let win = OpenScreenAppWindow::build(&app, Some(doc.clone()), projects_root.clone());
        assert_eq!(win.inspector.facet_buttons.len(), InspectorFacet::ALL.len());

        // Exercise interactive timeline buttons + Undo/Redo under Xvfb
        win.timeline.zoom_btn.emit_clicked();
        assert_eq!(win.doc.borrow().zoom_ranges.len(), 1);
        win.header.undo_btn.emit_clicked();
        assert_eq!(win.doc.borrow().zoom_ranges.len(), 0);
        win.header.redo_btn.emit_clicked();
        assert_eq!(win.doc.borrow().zoom_ranges.len(), 1);

        // Verify Snapshot rendering of V4Timeline
        let tl_model = V4TimelineModel::build(&doc, 2.0, 800.0, false, 1.0);
        let tok = ThemeTokens::dark();
        let snapshot = snapshot_timeline(&tl_model, &tok, 800.0, 210.0);
        assert!(snapshot.to_node().is_some());

        // Verify Wayland-safe HUD + 1x1 camera reduction
        let hud = HudWindowWidget::new(
            &app,
            &LocaleCatalog::load_default("en"),
            Rc::new(|| {}),
            Rc::new(|_| {}),
        );
        hud.camera_toggle_btn.set_active(true);
        assert_eq!(hud.policy.borrow().camera_preview_dimensions(), (240, 180));
        hud.hide_btn.emit_clicked();
        assert_eq!(hud.policy.borrow().camera_preview_dimensions(), (1, 1));
        assert!(!hud.window.is_visible());

        let _ = std::fs::remove_dir_all(&projects_root);
    }
}
