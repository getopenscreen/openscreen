//! Inspector facet & Rec-mode control builders extracted from ui_model.rs.

use openscreen_core::document::{Rotation3DPreset, ZoomFocusMode};

use crate::ui_model::*;

pub(crate) fn build_inspector_controls(
    state: &EditorPilotState,
    panel: RectF,
    body_rect: RectF,
) -> (Vec<PanelControl>, f32) {
    let mut controls = Vec::new();
    let ix = panel.x + 14.0;
    let iw = (panel.width - 28.0).max(160.0);
    let start_y = body_rect.y + 4.0;
    let mut y = start_y;

    if let Some(sel_id) = state.selected_id.as_deref() {
        // Contextual SelectionPane
        let is_zoom = state.doc.zoom_ranges.iter().any(|z| z.id == sel_id);
        let is_speed = sel_id.starts_with("speed_");
        let is_clip = state.doc.timeline.clips.iter().any(|c| c.id == sel_id);
        controls.push(PanelControl {
            id: "sel.header".into(),
            rect: RectF { x: ix, y, width: iw - 28.0, height: 24.0 },
            kind: PanelControlKind::SectionHeader,
            label: state.friendly_selection_label(sel_id),
            value_label: String::new(),
            active: false,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::Default,
            action: InspectorControlAction::None,
        });
        controls.push(PanelControl {
            id: "sel.closeX".into(),
            rect: RectF { x: ix + iw - 24.0, y, width: 24.0, height: 24.0 },
            kind: PanelControlKind::PillButton,
            label: "×".into(),
            value_label: String::new(),
            active: false,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::Default,
            action: InspectorControlAction::ClearSelection,
        });
        y += 30.0;

        if is_zoom {
            let sel_zoom = state.doc.zoom_ranges.iter().find(|z| z.id == sel_id);
            let cur_depth = sel_zoom.map_or(2, |z| z.depth);
            let cur_3d = sel_zoom.and_then(|z| z.rotation_preset);
            let cur_focus_mode = sel_zoom
                .and_then(|z| z.focus_mode)
                .unwrap_or(ZoomFocusMode::Manual);
            let cur_hide_cursor = sel_zoom.and_then(|z| z.hide_cursor).unwrap_or(false);

            controls.push(PanelControl {
                id: "sel.zoom.lvlHdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr("settings.zoom.level", "Zoom level").to_string(),
                value_label: format!("{:.2}×", openscreen_core::scene::zoom_scale_for_depth(cur_depth)),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 22.0;

            let bw = (iw - 18.0) / 4.0;
            for (idx, depth) in [1_u8, 2, 3, 4].iter().enumerate() {
                let scale = openscreen_core::scene::zoom_scale_for_depth(*depth);
                controls.push(PanelControl {
                    id: format!("sel.zoom.{depth}"),
                    rect: RectF {
                        x: ix + (idx as f32) * (bw + 6.0),
                        y,
                        width: bw,
                        height: 30.0,
                    },
                    kind: PanelControlKind::PillButton,
                    label: format!("{scale:.2}×"),
                    value_label: String::new(),
                    active: cur_depth == *depth,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::SetZoomDepth(*depth),
                });
            }
            y += 38.0;

            controls.push(PanelControl {
                id: "sel.zoom.3dHdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr("settings.zoom.camera3d", "3D camera").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 22.0;
            for (idx, (key, lbl, preset)) in [
                ("off", "Off", None),
                ("orbit", "Orbit", Some(Rotation3DPreset::Orbit)),
                ("left", "Left", Some(Rotation3DPreset::Left)),
                ("right", "Right", Some(Rotation3DPreset::Right)),
            ]
            .iter()
            .enumerate()
            {
                controls.push(PanelControl {
                    id: format!("sel.zoom.3d.{key}"),
                    rect: RectF {
                        x: ix + (idx as f32) * (bw + 6.0),
                        y,
                        width: bw,
                        height: 28.0,
                    },
                    kind: PanelControlKind::PillButton,
                    label: (*lbl).into(),
                    value_label: String::new(),
                    active: cur_3d == *preset,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::SetZoom3dCamera(key),
                });
            }
            y += 36.0;

            controls.push(PanelControl {
                id: "sel.zoom.focusHdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr("settings.zoom.focusMode", "Focus mode").to_string(),
                value_label: sel_zoom
                    .map(|z| format!("{:.0}% · {:.0}%", z.focus.cx * 100.0, z.focus.cy * 100.0))
                    .unwrap_or_default(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 22.0;
            let hw = (iw - 6.0) * 0.5;
            for (idx, (key, lbl, mode)) in [
                ("manual", "Manual", ZoomFocusMode::Manual),
                ("auto", "Auto", ZoomFocusMode::Auto),
            ]
            .iter()
            .enumerate()
            {
                controls.push(PanelControl {
                    id: format!("sel.zoom.mode.{key}"),
                    rect: RectF {
                        x: ix + (idx as f32) * (hw + 6.0),
                        y,
                        width: hw,
                        height: 28.0,
                    },
                    kind: PanelControlKind::SegmentedTab,
                    label: (*lbl).into(),
                    value_label: String::new(),
                    active: cur_focus_mode == *mode,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::SetZoomFocusMode(key),
                });
            }
            y += 36.0;

            controls.push(PanelControl {
                id: "sel.zoom.curHdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr("settings.cursor.title", "Cursor").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 22.0;
            for (idx, (hide, lbl)) in [(false, "Visible"), (true, "Hidden")].iter().enumerate() {
                controls.push(PanelControl {
                    id: format!("sel.zoom.cur.{idx}"),
                    rect: RectF {
                        x: ix + (idx as f32) * (hw + 6.0),
                        y,
                        width: hw,
                        height: 28.0,
                    },
                    kind: PanelControlKind::SegmentedTab,
                    label: (*lbl).into(),
                    value_label: String::new(),
                    active: cur_hide_cursor == *hide,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::SetZoomHideCursor(*hide),
                });
            }
            y += 36.0;

            controls.push(PanelControl {
                id: "sel.zoom.resetFocus".into(),
                rect: RectF { x: ix, y, width: iw, height: 30.0 },
                kind: PanelControlKind::PillButton,
                label: state.tr("settings.zoom.resetFocusPoint", "Reset focus point").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::ResetZoomFocus,
            });
            y += 38.0;
        } else if is_clip {
            controls.push(PanelControl {
                id: "sel.clip.edit".into(),
                rect: RectF { x: ix, y, width: iw, height: 34.0 },
                kind: PanelControlKind::ActionButton,
                label: state
                    .tr_bi(
                        "editor.editClipDialog.title",
                        "Edit clip (Trim / Crop / Rotate)",
                        "Éditer le clip (Trim / Crop / Rotation)",
                    )
                    .to_string(),
                value_label: String::new(),
                active: true,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::OpenEditClip(Some(sel_id.to_string())),
            });
            y += 42.0;
            controls.push(PanelControl {
                id: "sel.clip.split".into(),
                rect: RectF { x: ix, y, width: iw, height: 32.0 },
                kind: PanelControlKind::PillButton,
                label: state.tr("timeline.toolbar.splitAtPlayhead", "Split at playhead").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::SplitSelectedClip,
            });
            y += 40.0;
        } else if is_speed {
            let bw = (iw - 12.0) / 3.0;
            for (idx, mult) in [1.25_f32, 1.5, 2.0].iter().enumerate() {
                controls.push(PanelControl {
                    id: format!("sel.speed.{idx}"),
                    rect: RectF {
                        x: ix + (idx as f32) * (bw + 6.0),
                        y,
                        width: bw,
                        height: 30.0,
                    },
                    kind: PanelControlKind::PillButton,
                    label: format!("{mult:.2}×"),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::SetSpeedMultiplier(*mult),
                });
            }
            y += 40.0;
        }

        controls.push(PanelControl {
            id: "sel.delete".into(),
            rect: RectF { x: ix, y, width: iw * 0.56, height: 32.0 },
            kind: PanelControlKind::ActionButton,
            label: state.tr("settings.inspector.deleteRegion", "Delete").to_string(),
            value_label: String::new(),
            active: true,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::DangerOutline,
            action: InspectorControlAction::DeleteSelectedRegion,
        });
        controls.push(PanelControl {
            id: "sel.close".into(),
            rect: RectF {
                x: ix + iw * 0.60,
                y,
                width: iw * 0.40,
                height: 32.0,
            },
            kind: PanelControlKind::PillButton,
            label: state.tr("common.actions.done", "Done").to_string(),
            value_label: String::new(),
            active: false,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::Default,
            action: InspectorControlAction::ClearSelection,
        });
        y += 40.0;
        let content_h = (y - start_y + 18.0).max(0.0);
        let max_scroll = (content_h - body_rect.height).max(0.0);
        let scroll = state.inspector_scroll_y.clamp(0.0, max_scroll);
        if scroll > 0.0 {
            for ctrl in &mut controls {
                ctrl.rect.y -= scroll;
            }
        }
        return (controls, content_h);
    }

    match state.facet {
        InspectorFacet::Effects => {
            controls.push(PanelControl {
                id: "fx.bg.hdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr("settings.background.title", "Background").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 22.0;

            // Segmented Image | Gradient | Color tabs
            let tw = (iw - 6.0) / 3.0;
            for (i, (tab, key, fb)) in [
                (BgTabKind::Image, "settings.background.image", "Image"),
                (BgTabKind::Gradient, "settings.background.gradient", "Gradient"),
                (BgTabKind::Color, "settings.background.color", "Color"),
            ]
            .iter()
            .enumerate()
            {
                controls.push(PanelControl {
                    id: format!("fx.bgtab.{i}"),
                    rect: RectF { x: ix + (i as f32) * (tw + 3.0), y, width: tw, height: 26.0 },
                    kind: PanelControlKind::SegmentedTab,
                    label: state.tr(key, fb).to_string(),
                    value_label: String::new(),
                    active: state.bg_tab == *tab,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::SetBgTab(*tab),
                });
            }
            y += 32.0;

            // 8-column thumbnail / swatch grid matching RightPanes.tsx (.bgGrid)
            let cols = 8_usize;
            let gap = 5.0_f32;
            let sw = (iw - gap * ((cols - 1) as f32)) / (cols as f32);
            let sh = 24.0_f32;
            let mut grid_count = 0_usize;

            match state.bg_tab {
                BgTabKind::Image => {
                    // Cell 0: Upload custom wallpaper (+)
                    controls.push(PanelControl {
                        id: "fx.wp.upload".into(),
                        rect: RectF { x: ix, y, width: sw, height: sh },
                        kind: PanelControlKind::Swatch,
                        label: state
                            .tr("settings.background.uploadCustom", "Upload image")
                            .to_string(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::UploadPlus,
                        action: InspectorControlAction::UploadCustomWallpaper,
                    });
                    grid_count += 1;

                    for custom in &state.custom_wallpapers {
                        let col = grid_count % cols;
                        let row = grid_count / cols;
                        controls.push(PanelControl {
                            id: format!("fx.wp.custom.{grid_count}"),
                            rect: RectF {
                                x: ix + (col as f32) * (sw + gap),
                                y: y + (row as f32) * (sh + gap),
                                width: sw,
                                height: sh,
                            },
                            kind: PanelControlKind::Swatch,
                            label: state
                                .tr("settings.background.customWallpaper", "Custom wallpaper")
                                .to_string(),
                            value_label: String::new(),
                            active: state.wallpaper_value == *custom,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::CustomImage(custom.clone()),
                            action: InspectorControlAction::SelectCustomWallpaper(custom.clone()),
                        });
                        grid_count += 1;
                    }

                    for &wp_num in &crate::bitmap_cache::WALLPAPER_ORDER {
                        let col = grid_count % cols;
                        let row = grid_count / cols;
                        let suffix = format!("/wallpaper{wp_num}.jpg");
                        controls.push(PanelControl {
                            id: format!("fx.wp.{wp_num}"),
                            rect: RectF {
                                x: ix + (col as f32) * (sw + gap),
                                y: y + (row as f32) * (sh + gap),
                                width: sw,
                                height: sh,
                            },
                            kind: PanelControlKind::Swatch,
                            label: format!("Wallpaper {wp_num}"),
                            value_label: String::new(),
                            active: state.wallpaper_value.ends_with(&suffix),
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::WallpaperThumb(wp_num),
                            action: InspectorControlAction::SelectWallpaperNum(wp_num),
                        });
                        grid_count += 1;
                    }
                }
                BgTabKind::Gradient => {
                    for (idx, &(css, c1, c2)) in GRAD_PRESETS.iter().enumerate() {
                        let col = idx % cols;
                        let row = idx / cols;
                        controls.push(PanelControl {
                            id: format!("fx.grad.{idx}"),
                            rect: RectF {
                                x: ix + (col as f32) * (sw + gap),
                                y: y + (row as f32) * (sh + gap),
                                width: sw,
                                height: sh,
                            },
                            kind: PanelControlKind::Swatch,
                            label: format!("Gradient {}", idx + 1),
                            value_label: String::new(),
                            active: state.wallpaper_value == css,
                            slider_frac: 0.0,
                            swatch_colors: Some([c1, c2]),
                            visual: ControlVisual::GradientSwatch(c1, c2),
                            action: InspectorControlAction::SelectGradientPreset(idx),
                        });
                        grid_count += 1;
                    }
                }
                BgTabKind::Color => {
                    for (idx, &(hex_str, hex_u32)) in COLOR_PALETTE.iter().enumerate() {
                        let col = idx % cols;
                        let row = idx / cols;
                        controls.push(PanelControl {
                            id: format!("fx.color.{idx}"),
                            rect: RectF {
                                x: ix + (col as f32) * (sw + gap),
                                y: y + (row as f32) * (sh + gap),
                                width: sw,
                                height: sh,
                            },
                            kind: PanelControlKind::Swatch,
                            label: hex_str.to_string(),
                            value_label: String::new(),
                            active: state.wallpaper_value.eq_ignore_ascii_case(hex_str),
                            slider_frac: 0.0,
                            swatch_colors: Some([hex_u32, hex_u32]),
                            visual: ControlVisual::SolidSwatch(hex_u32),
                            action: InspectorControlAction::SelectSolidColor(idx),
                        });
                        grid_count += 1;
                    }
                }
            }
            let grid_rows = grid_count.div_ceil(cols).max(1);
            y += (grid_rows as f32) * (sh + gap) + 6.0;

            // Animation (shown for image / gradient wallpapers, matching RightPanes.tsx)
            if state.bg_tab != BgTabKind::Color && !state.wallpaper_value.starts_with('#') {
                controls.push(PanelControl {
                    id: "fx.motion.hdr".into(),
                    rect: RectF { x: ix, y, width: iw, height: 18.0 },
                    kind: PanelControlKind::SectionHeader,
                    label: state.tr("settings.background.motion", "Animation").to_string(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::None,
                });
                y += 20.0;

                let mw = (iw - 15.0) / 4.0;
                for (i, (mot, key, fb)) in [
                    (WallpaperMotionKind::None, "settings.background.motionNone", "None"),
                    (WallpaperMotionKind::Drift, "settings.background.motionDrift", "Drift"),
                    (WallpaperMotionKind::Aurora, "settings.background.motionAurora", "Aurora"),
                    (WallpaperMotionKind::Waves, "settings.background.motionWaves", "Waves"),
                ]
                .iter()
                .enumerate()
                {
                    controls.push(PanelControl {
                        id: format!("fx.motion.{i}"),
                        rect: RectF {
                            x: ix + (i as f32) * (mw + 5.0),
                            y,
                            width: mw,
                            height: 25.0,
                        },
                        kind: PanelControlKind::PillButton,
                        label: state.tr(key, fb).to_string(),
                        value_label: String::new(),
                        active: state.wallpaper_motion == *mot,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::SetWallpaperMotion(*mot),
                    });
                }
                y += 32.0;
            }

            // Blur background slider
            controls.push(PanelControl {
                id: "fx.blur".into(),
                rect: RectF { x: ix, y, width: iw, height: 34.0 },
                kind: PanelControlKind::Slider,
                label: state.tr("settings.effects.blurBg", "Blur background").to_string(),
                value_label: format!("{}%", state.bg_blur_pct.round() as i32),
                active: false,
                slider_frac: (state.bg_blur_pct / 100.0).clamp(0.0, 1.0),
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::SetBgBlur(state.bg_blur_pct),
            });
            y += 42.0;

            // Frame section header
            controls.push(PanelControl {
                id: "fx.frame.hdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr("settings.effects.frame", "Frame").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 22.0;

            // Format header + auto resolution readout (e.g. "960×602")
            controls.push(PanelControl {
                id: "fx.format.hdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr("settings.effects.format", "Format").to_string(),
                value_label: if state.aspect_ratio.eq_ignore_ascii_case("auto") {
                    state.auto_dims_label()
                } else {
                    state.aspect_ratio.clone()
                },
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 20.0;

            // 4x2 Aspect ratio presets grid matching RightPanes.tsx
            let rw = (iw - 15.0) / 4.0;
            for (i, &r) in ASPECT_PRESETS.iter().enumerate() {
                let col = i % 4;
                let row = i / 4;
                controls.push(PanelControl {
                    id: format!("fx.ratio.{r}"),
                    rect: RectF {
                        x: ix + (col as f32) * (rw + 5.0),
                        y: y + (row as f32) * 30.0,
                        width: rw,
                        height: 25.0,
                    },
                    kind: PanelControlKind::PillButton,
                    label: r.to_string(),
                    value_label: String::new(),
                    active: state.aspect_ratio.eq_ignore_ascii_case(r),
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::SetAspectRatio(r.to_string()),
                });
            }
            y += 64.0;

            // Original clip format row
            if let Some((orig_token, orig_label)) = state.original_format_info() {
                controls.push(PanelControl {
                    id: "fx.orig.hdr".into(),
                    rect: RectF { x: ix, y, width: iw, height: 18.0 },
                    kind: PanelControlKind::SectionHeader,
                    label: state.tr("settings.effects.formatOriginal", "Original").to_string(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::None,
                });
                y += 20.0;
                controls.push(PanelControl {
                    id: "fx.orig.0".into(),
                    rect: RectF { x: ix, y, width: (iw * 0.54).max(118.0), height: 26.0 },
                    kind: PanelControlKind::PillButton,
                    label: orig_label,
                    value_label: String::new(),
                    active: state.aspect_ratio == orig_token,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::SetAspectRatio(orig_token),
                });
                y += 34.0;
            }

            // Frame style tiles (5 options: None, Window, Browser, Laptop, Phone)
            let frame_label = match state.frame_style {
                FrameStyleKind::None => state.tr("settings.effects.frameNone", "None"),
                FrameStyleKind::Window => state.tr("settings.effects.frameWindow", "Window"),
                FrameStyleKind::Browser => state.tr("settings.effects.frameBrowser", "Browser"),
                FrameStyleKind::Laptop => state.tr("settings.effects.frameLaptop", "Laptop"),
                FrameStyleKind::Phone => state.tr("settings.effects.framePhone", "Phone"),
            };
            controls.push(PanelControl {
                id: "fx.framestyle.hdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr("settings.effects.frameStyle", "Frame style").to_string(),
                value_label: frame_label.to_string(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 22.0;

            let fw = (iw - 20.0) / 5.0;
            for (i, (style_kind, icon, lbl)) in [
                (FrameStyleKind::None, crate::lucide_data::VectorIcon::SquareDashed, "None"),
                (FrameStyleKind::Window, crate::lucide_data::VectorIcon::AppWindow, "Window"),
                (FrameStyleKind::Browser, crate::lucide_data::VectorIcon::Monitor, "Browser"),
                (FrameStyleKind::Laptop, crate::lucide_data::VectorIcon::Laptop, "Laptop"),
                (FrameStyleKind::Phone, crate::lucide_data::VectorIcon::Smartphone, "Phone"),
            ]
            .iter()
            .enumerate()
            {
                controls.push(PanelControl {
                    id: format!("fx.frame.{i}"),
                    rect: RectF { x: ix + (i as f32) * (fw + 5.0), y, width: fw, height: 34.0 },
                    kind: PanelControlKind::PillButton,
                    label: (*lbl).to_string(),
                    value_label: String::new(),
                    active: state.frame_style == *style_kind,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::FrameTile(*icon),
                    action: InspectorControlAction::SetFrameStyle(*style_kind),
                });
            }
            y += 42.0;

            if state.frame_style != FrameStyleKind::None {
                controls.push(PanelControl {
                    id: "fx.frametheme.hdr".into(),
                    rect: RectF { x: ix, y, width: iw, height: 18.0 },
                    kind: PanelControlKind::SectionHeader,
                    label: state.tr("settings.effects.frameTheme", "Frame theme").to_string(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::None,
                });
                y += 20.0;
                let btw = (iw - 6.0) / 2.0;
                for (i, (ft, lbl)) in [
                    (FrameThemeKind::Dark, state.tr("editor.topbar.dark", "Dark")),
                    (FrameThemeKind::Light, state.tr("editor.topbar.light", "Light")),
                ]
                .iter()
                .enumerate()
                {
                    controls.push(PanelControl {
                        id: format!("fx.ftheme.{i}"),
                        rect: RectF { x: ix + (i as f32) * (btw + 6.0), y, width: btw, height: 26.0 },
                        kind: PanelControlKind::PillButton,
                        label: (*lbl).to_string(),
                        value_label: String::new(),
                        active: state.frame_theme == *ft,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::SetFrameTheme(*ft),
                    });
                }
                y += 34.0;
            }

            // Shadow section
            controls.push(PanelControl {
                id: "fx.shadow.hdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr("settings.effects.shadow", "Shadow").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 20.0;
            let shw = (iw - 15.0) / 4.0;
            for (i, (sh, key, fb)) in [
                (ShadowLevelKind::None, "settings.effects.shadowNone", "None"),
                (ShadowLevelKind::Light, "settings.effects.shadowLight", "Light"),
                (ShadowLevelKind::Medium, "settings.effects.shadowMedium", "Medium"),
                (ShadowLevelKind::Strong, "settings.effects.shadowStrong", "Strong"),
            ]
            .iter()
            .enumerate()
            {
                controls.push(PanelControl {
                    id: format!("fx.shadow.{i}"),
                    rect: RectF { x: ix + (i as f32) * (shw + 5.0), y, width: shw, height: 25.0 },
                    kind: PanelControlKind::PillButton,
                    label: state.tr(key, fb).to_string(),
                    value_label: String::new(),
                    active: state.shadow_level == *sh,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::SetShadowLevel(*sh),
                });
            }
            y += 34.0;

            // Padding slider (0..100%)
            controls.push(PanelControl {
                id: "fx.padding".into(),
                rect: RectF { x: ix, y, width: iw, height: 34.0 },
                kind: PanelControlKind::Slider,
                label: state.tr("settings.effects.padding", "Padding").to_string(),
                value_label: format!("{}%", state.padding_pct.round() as i32),
                active: false,
                slider_frac: (state.padding_pct / 100.0).clamp(0.0, 1.0),
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::SetPadding(state.padding_pct),
            });
            y += 40.0;

            // Roundness slider (shown when padding > 0 or framed)
            if state.padding_pct > 0.0 || state.frame_style != FrameStyleKind::None {
                controls.push(PanelControl {
                    id: "fx.roundness".into(),
                    rect: RectF { x: ix, y, width: iw, height: 34.0 },
                    kind: PanelControlKind::Slider,
                    label: state.tr("settings.effects.roundness", "Roundness").to_string(),
                    value_label: format!("{}px", state.roundness_px.round() as i32),
                    active: false,
                    slider_frac: (state.roundness_px / 48.0).clamp(0.0, 1.0),
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::SetRoundness(state.roundness_px),
                });
                y += 40.0;
            }

            // Motion section
            controls.push(PanelControl {
                id: "fx.motionblur.hdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr("settings.effects.motion", "Motion").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 20.0;
            controls.push(PanelControl {
                id: "fx.motionblur".into(),
                rect: RectF { x: ix, y, width: iw, height: 34.0 },
                kind: PanelControlKind::Slider,
                label: state.tr("settings.effects.motionBlur", "Motion blur").to_string(),
                value_label: format!("{}%", state.motion_blur_pct.round() as i32),
                active: false,
                slider_frac: (state.motion_blur_pct / 100.0).clamp(0.0, 1.0),
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::SetMotionBlur(state.motion_blur_pct),
            });
            y += 44.0;
        }
        InspectorFacet::Layout => {
            // 1. Layout Preset (5 visual tiles: PiP | Dual | Stack | Cam | Off)
            controls.push(PanelControl {
                id: "lay.preset.hdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr_bi("settings.layout.title", "Layout", "Disposition").to_string(),
                value_label: state.cam_layout_preset.as_str().into(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 22.0;
            let presets = [
                (CamLayoutPreset::PictureInPicture, "PiP"),
                (CamLayoutPreset::DualFrame, "Dual"),
                (CamLayoutPreset::VerticalStack, "Stack"),
                (CamLayoutPreset::CameraOnly, "Cam"),
                (CamLayoutPreset::NoWebcam, "Off"),
            ];
            let pw = (iw - 16.0) / 5.0;
            for (idx, (preset, short_lbl)) in presets.iter().enumerate() {
                controls.push(PanelControl {
                    id: format!("lay.preset.{idx}"),
                    rect: RectF {
                        x: ix + (idx as f32) * (pw + 4.0),
                        y,
                        width: pw,
                        height: 44.0,
                    },
                    kind: PanelControlKind::LayoutPresetTile,
                    label: (*short_lbl).to_string(),
                    value_label: String::new(),
                    active: state.cam_layout_preset == *preset,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::CamPreset(*preset),
                    action: InspectorControlAction::SetCamPreset(*preset),
                });
            }
            y += 52.0;

            if state.cam_layout_preset != CamLayoutPreset::NoWebcam {
                let is_pip = state.cam_layout_preset == CamLayoutPreset::PictureInPicture;
                // 2. Mirror webcam & Shrink on zoom
                controls.push(PanelControl {
                    id: "lay.mirror".into(),
                    rect: RectF { x: ix, y, width: iw, height: 32.0 },
                    kind: PanelControlKind::ToggleRow,
                    label: state.tr("settings.layout.mirrorWebcam", "Mirror webcam").to_string(),
                    value_label: if state.cam_mirror { "On" } else { "Off" }.into(),
                    active: state.cam_mirror,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::ToggleCamMirror,
                });
                y += 36.0;

                if is_pip {
                    controls.push(PanelControl {
                        id: "lay.reactive".into(),
                        rect: RectF { x: ix, y, width: iw, height: 32.0 },
                        kind: PanelControlKind::ToggleRow,
                        label: state.tr_bi("settings.layout.reactiveZoom", "Shrink on zoom", "Réduire au zoom").to_string(),
                        value_label: if state.cam_reactive_zoom { "On" } else { "Off" }.into(),
                        active: state.cam_reactive_zoom,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ToggleCamReactiveZoom,
                    });
                    y += 38.0;
                }

                // 3. Interactive WebcamFraming widget (`RightPanes.tsx`)
                let zoom_pct = (100.0 / state.cam_crop_size.clamp(WEBCAM_MIN_CROP_SIZE, 1.0)).round() as i32;
                let is_cropped = state.cam_crop_size < 0.995;
                let hdr_w = if is_cropped { iw - 58.0 } else { iw };
                controls.push(PanelControl {
                    id: "lay.framing.hdr".into(),
                    rect: RectF { x: ix, y, width: hdr_w, height: 18.0 },
                    kind: PanelControlKind::SectionHeader,
                    label: state.tr_bi("settings.layout.framing", "Framing", "Cadrage").to_string(),
                    value_label: format!("{zoom_pct}%"),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::None,
                });
                if is_cropped {
                    controls.push(PanelControl {
                        id: "lay.framing.reset".into(),
                        rect: RectF { x: ix + iw - 52.0, y: y - 2.0, width: 52.0, height: 22.0 },
                        kind: PanelControlKind::PillButton,
                        label: state.tr("common.actions.reset", "Reset").to_string(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ResetCamFraming,
                    });
                }
                y += 22.0;
                let box_h = (iw * 9.0 / 16.0).clamp(108.0, 140.0);
                controls.push(PanelControl {
                    id: "lay.framing.box".into(),
                    rect: RectF { x: ix, y, width: iw, height: box_h },
                    kind: PanelControlKind::WebcamFramingBox,
                    label: state.tr_bi(
                        "settings.layout.framingHint",
                        "Drag to frame, pull a corner to zoom",
                        "Glisser pour cadrer, tirer un coin pour zoomer",
                    ).to_string(),
                    value_label: format!("{zoom_pct}%"),
                    active: is_cropped,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::None,
                });
                y += box_h + 10.0;

                // 4. Camera Background (AI ONNX Segmentation: None | Remove | Blur | Custom)
                controls.push(PanelControl {
                    id: "lay.bg.hdr".into(),
                    rect: RectF { x: ix, y, width: iw, height: 18.0 },
                    kind: PanelControlKind::SectionHeader,
                    label: state.tr_bi("settings.layout.cameraBackground", "Background", "Arrière-plan caméra").to_string(),
                    value_label: if state.onnx_ready { "ONNX OK".into() } else { "ONNX off".into() },
                    active: state.onnx_ready,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::None,
                });
                y += 22.0;
                let bw = (iw - 15.0) / 4.0;
                for (bi, (mode, label)) in [
                    (CamBackgroundMode::None, state.tr_bi("settings.layout.bgOff", "Off", "Aucun")),
                    (CamBackgroundMode::Transparent, state.tr_bi("settings.layout.bgRemove", "Remove", "Détourer")),
                    (CamBackgroundMode::Blur, state.tr_bi("settings.layout.bgBlur", "Blur", "Flouter")),
                    (CamBackgroundMode::Custom, state.tr_bi("settings.layout.bgCustom", "Custom", "Perso")),
                ]
                .iter()
                .enumerate()
                {
                    controls.push(PanelControl {
                        id: format!("lay.bg.{bi}"),
                        rect: RectF {
                            x: ix + (bi as f32) * (bw + 5.0),
                            y,
                            width: bw,
                            height: 46.0,
                        },
                        kind: PanelControlKind::CamBgModeTile,
                        label: (*label).to_string(),
                        value_label: String::new(),
                        active: state.cam_bg_mode == *mode,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::CamBgMode(*mode),
                        action: InspectorControlAction::SetCamBgMode(*mode),
                    });
                }
                y += 54.0;

                if state.cam_bg_mode == CamBackgroundMode::Blur {
                    controls.push(PanelControl {
                        id: "lay.bg.blur".into(),
                        rect: RectF { x: ix, y, width: iw, height: 34.0 },
                        kind: PanelControlKind::Slider,
                        label: state.tr_bi("settings.layout.blurIntensity", "Blur intensity", "Intensité du flou").to_string(),
                        value_label: format!("{}%", state.cam_blur_intensity_pct.round() as i32),
                        active: false,
                        slider_frac: (state.cam_blur_intensity_pct / 100.0).clamp(0.0, 1.0),
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::SetCamBlurIntensity(state.cam_blur_intensity_pct),
                    });
                    y += 40.0;
                } else if state.cam_bg_mode == CamBackgroundMode::Custom {
                    let sw = (iw - 35.0) / 8.0;
                    for (si, &(_, hex_u32)) in COLOR_PALETTE.iter().take(8).enumerate() {
                        let hex_str = COLOR_PALETTE[si].0;
                        controls.push(PanelControl {
                            id: format!("lay.bg.swatch.{si}"),
                            rect: RectF {
                                x: ix + (si as f32) * (sw + 5.0),
                                y,
                                width: sw,
                                height: 22.0,
                            },
                            kind: PanelControlKind::Swatch,
                            label: hex_str.to_string(),
                            value_label: String::new(),
                            active: state.cam_custom_bg.eq_ignore_ascii_case(hex_str),
                            slider_frac: 0.0,
                            swatch_colors: Some([hex_u32, hex_u32]),
                            visual: ControlVisual::SolidSwatch(hex_u32),
                            action: InspectorControlAction::SetCamCustomBg(hex_str.to_string()),
                        });
                    }
                    y += 28.0;
                    let img_lbl = if !state.cam_custom_bg.is_empty() && !state.cam_custom_bg.starts_with('#') {
                        state
                            .cam_custom_bg
                            .rsplit(['\\', '/'])
                            .next()
                            .unwrap_or("Custom image")
                            .to_string()
                    } else {
                        String::new()
                    };
                    controls.push(PanelControl {
                        id: "lay.bg.chooseImg".into(),
                        rect: RectF { x: ix, y, width: iw, height: 26.0 },
                        kind: PanelControlKind::PillButton,
                        label: state.tr_bi("settings.layout.chooseBgImage", "Choose image...", "Choisir une image...").to_string(),
                        value_label: img_lbl,
                        active: !state.cam_custom_bg.is_empty() && !state.cam_custom_bg.starts_with('#'),
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::UploadPlus,
                        action: InspectorControlAction::UploadCustomCamBg,
                    });
                    y += 32.0;
                }

                // 5. PiP-specific properties: Shadow (hidden on Transparent cutout), Shape, Roundness, Size, 3x3 Anchor Grid
                if is_pip {
                    if state.cam_bg_mode != CamBackgroundMode::Transparent {
                        controls.push(PanelControl {
                            id: "lay.shadow.hdr".into(),
                            rect: RectF { x: ix, y, width: iw, height: 18.0 },
                            kind: PanelControlKind::SectionHeader,
                            label: state.tr("settings.effects.shadow", "Shadow").to_string(),
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::None,
                        });
                        y += 20.0;
                        let sw = (iw - 12.0) / 4.0;
                        for (si, (lvl, lbl)) in [
                            (ShadowLevelKind::None, "None"),
                            (ShadowLevelKind::Light, "Light"),
                            (ShadowLevelKind::Medium, "Med"),
                            (ShadowLevelKind::Strong, "Strong"),
                        ]
                        .iter()
                        .enumerate()
                        {
                            controls.push(PanelControl {
                                id: format!("lay.shadow.{si}"),
                                rect: RectF { x: ix + (si as f32) * (sw + 4.0), y, width: sw, height: 26.0 },
                                kind: PanelControlKind::PillButton,
                                label: (*lbl).to_string(),
                                value_label: String::new(),
                                active: state.cam_shadow_level == *lvl,
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::Default,
                                action: InspectorControlAction::SetCamShadow(*lvl),
                            });
                        }
                        y += 34.0;
                    }

                    controls.push(PanelControl {
                        id: "lay.shape.hdr".into(),
                        rect: RectF { x: ix, y, width: iw, height: 18.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: state.tr_bi("settings.layout.shape", "Shape", "Forme").to_string(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                    y += 20.0;
                    let shw = (iw - 8.0) * 0.5;
                    for (si, (shape, lbl)) in [
                        (CamMaskShape::Square, state.tr_bi("settings.layout.shapeSquare", "Square", "Carré")),
                        (CamMaskShape::Rectangle, state.tr_bi("settings.layout.shapeOriginal", "Original", "Original")),
                    ]
                    .iter()
                    .enumerate()
                    {
                        controls.push(PanelControl {
                            id: format!("lay.shape.{si}"),
                            rect: RectF { x: ix + (si as f32) * (shw + 8.0), y, width: shw, height: 32.0 },
                            kind: PanelControlKind::PillButton,
                            label: (*lbl).to_string(),
                            value_label: String::new(),
                            active: state.cam_mask_shape == *shape,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::CamShape(*shape),
                            action: InspectorControlAction::SetCamShape(*shape),
                        });
                    }
                    y += 38.0;

                    controls.push(PanelControl {
                        id: "lay.roundness".into(),
                        rect: RectF { x: ix, y, width: iw, height: 34.0 },
                        kind: PanelControlKind::Slider,
                        label: state.tr("settings.effects.roundness", "Roundness").to_string(),
                        value_label: format!("{}%", state.cam_roundness_pct.round() as i32),
                        active: false,
                        slider_frac: (state.cam_roundness_pct / 100.0).clamp(0.0, 1.0),
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::SetCamRoundness(state.cam_roundness_pct),
                    });
                    y += 40.0;

                    controls.push(PanelControl {
                        id: "lay.size".into(),
                        rect: RectF { x: ix, y, width: iw, height: 34.0 },
                        kind: PanelControlKind::Slider,
                        label: state.tr("settings.layout.webcamSize", "Size").to_string(),
                        value_label: format!("{}%", state.cam_size_pct.round() as i32),
                        active: false,
                        slider_frac: ((state.cam_size_pct - 12.0) / 38.0).clamp(0.0, 1.0),
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::SetCamSize(state.cam_size_pct),
                    });
                    y += 42.0;

                    controls.push(PanelControl {
                        id: "lay.anchor.hdr".into(),
                        rect: RectF { x: ix, y, width: iw, height: 18.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: state.tr("settings.layout.webcamPosition", "Position").to_string(),
                        value_label: state.cam_anchor.as_str().into(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                    y += 22.0;
                    // 3x3 anchor grid centered (cell size 38x26)
                    let cell_w = ((iw - 12.0) / 3.0).min(56.0);
                    let cell_h = 26.0_f32;
                    let grid_w = cell_w * 3.0 + 12.0;
                    let gx0 = ix + (iw - grid_w) * 0.5;
                    let anchor_slots: [(usize, usize, Option<CamAnchorKind>); 9] = [
                        (0, 0, Some(CamAnchorKind::TopLeft)),
                        (1, 0, Some(CamAnchorKind::Top)),
                        (2, 0, Some(CamAnchorKind::TopRight)),
                        (0, 1, Some(CamAnchorKind::Left)),
                        (1, 1, None),
                        (2, 1, Some(CamAnchorKind::Right)),
                        (0, 2, Some(CamAnchorKind::BottomLeft)),
                        (1, 2, Some(CamAnchorKind::Bottom)),
                        (2, 2, Some(CamAnchorKind::BottomRight)),
                    ];
                    for (col, row, maybe_anchor) in anchor_slots {
                        let cx = gx0 + (col as f32) * (cell_w + 6.0);
                        let cy = y + (row as f32) * (cell_h + 5.0);
                        if let Some(anc) = maybe_anchor {
                            controls.push(PanelControl {
                                id: format!("lay.anchor.{}", anc.as_str()),
                                rect: RectF { x: cx, y: cy, width: cell_w, height: cell_h },
                                kind: PanelControlKind::AnchorCell,
                                label: anc.as_str().into(),
                                value_label: String::new(),
                                active: state.cam_anchor == anc,
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::CamAnchor(anc),
                                action: InspectorControlAction::SetCamAnchor(anc),
                            });
                        }
                    }
                    y += cell_h * 3.0 + 18.0;
                }
            }
        }
        InspectorFacet::Audio => {
            let db_val = if state.output_gain_pct <= 1.0 {
                -60.0_f32
            } else {
                20.0 * (state.output_gain_pct / 100.0).log10()
            };
            let gain_label = if db_val.abs() < 0.05 {
                "0.0 dB".to_string()
            } else {
                format!("{db_val:+.1} dB")
            };
            controls.push(PanelControl {
                id: "aud.gain".into(),
                rect: RectF { x: ix, y, width: iw, height: 34.0 },
                kind: PanelControlKind::Slider,
                label: state.tr("settings.audio.outputGain", "Volume").to_string(),
                value_label: gain_label,
                active: false,
                slider_frac: (state.output_gain_pct / 200.0).clamp(0.0, 1.0),
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::SetOutputGain(state.output_gain_pct),
            });
            y += 42.0;
            controls.push(PanelControl {
                id: "aud.mute".into(),
                rect: RectF { x: ix, y, width: iw, height: 36.0 },
                kind: PanelControlKind::ToggleRow,
                label: state.tr("settings.audio.muteRecording", "Mute recording").to_string(),
                value_label: if state.mute_recording {
                    state.tr("editor.rec.on", "On")
                } else {
                    state.tr("editor.rec.off", "Off")
                }
                .to_string(),
                active: state.mute_recording,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::ToggleMuteRecording,
            });
            y += 44.0;
            controls.push(PanelControl {
                id: "aud.enhance".into(),
                rect: RectF { x: ix, y, width: iw, height: 36.0 },
                kind: PanelControlKind::ToggleRow,
                label: state
                    .tr_bi("settings.audio.voiceEnhance", "Studio AI Voice Enhance", "Amélioration voix IA")
                    .to_string(),
                value_label: if state.voice_enhance_enabled {
                    state.tr("editor.rec.on", "On")
                } else {
                    state.tr("editor.rec.off", "Off")
                }
                .to_string(),
                active: state.voice_enhance_enabled,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::ToggleVoiceEnhance,
            });
            y += 44.0;
            controls.push(PanelControl {
                id: "aud.reset".into(),
                rect: RectF { x: ix, y, width: iw, height: 30.0 },
                kind: PanelControlKind::PillButton,
                label: state.tr("settings.audio.resetAudio", "Reset audio").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::ResetAudio,
            });
            y += 40.0;
            controls.push(PanelControl {
                id: "aud.tts.hdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 20.0 },
                kind: PanelControlKind::SectionHeader,
                label: state
                    .tr_bi("settings.audio.ttsProvider", "Voiceover TTS Provider", "Voix off TTS")
                    .to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 24.0;
            controls.push(PanelControl {
                id: "aud.tts.prov".into(),
                rect: RectF { x: ix, y, width: iw, height: 30.0 },
                kind: PanelControlKind::PillButton,
                label: TTS_PROVIDERS[state.tts_provider_idx].to_string(),
                value_label: "Switch".into(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::CycleTtsProvider,
            });
            y += 38.0;
            controls.push(PanelControl {
                id: "aud.tts.gen".into(),
                rect: RectF { x: ix, y, width: iw, height: 34.0 },
                kind: PanelControlKind::ActionButton,
                label: state.tr("timeline.audio.addVoiceover", "Generate Voiceover").to_string(),
                value_label: String::new(),
                active: true,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::GenerateVoiceover,
            });
            y += 40.0;
            controls.push(PanelControl {
                id: "aud.vo.rec".into(),
                rect: RectF { x: ix, y, width: iw, height: 32.0 },
                kind: PanelControlKind::PillButton,
                label: if state.voiceover_recording {
                    state
                        .tr_bi("timeline.audio.stopVoiceover", "Stop mic recording ●", "Arrêter micro ●")
                        .to_string()
                } else {
                    state
                        .tr_bi("timeline.audio.recordVoiceover", "Record voiceover (V)", "Enregistrer voix off (V)")
                        .to_string()
                },
                value_label: if state.voiceover_recording {
                    "REC".into()
                } else {
                    "WAV".into()
                },
                active: state.voiceover_recording,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::RecordVoiceoverToggle,
            });
            y += 38.0;
        }
        InspectorFacet::Cursor => {
            controls.push(PanelControl {
                id: "cur.show".into(),
                rect: RectF { x: ix, y, width: iw, height: 34.0 },
                kind: PanelControlKind::ToggleRow,
                label: state.tr("settings.cursor.show", "Show cursor").to_string(),
                value_label: if state.cursor_visible { "On" } else { "Off" }.into(),
                active: state.cursor_visible,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::ToggleShowCursor,
            });
            y += 40.0;
            controls.push(PanelControl {
                id: "cur.autoHide".into(),
                rect: RectF { x: ix, y, width: iw, height: 34.0 },
                kind: PanelControlKind::ToggleRow,
                label: state
                    .tr("settings.cursor.autoHide", "Auto-hide when inactive")
                    .to_string(),
                value_label: if state.cursor_auto_hide { "On" } else { "Off" }.into(),
                active: state.cursor_auto_hide,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::ToggleCursorAutoHide,
            });
            y += 42.0;
            controls.push(PanelControl {
                id: "cur.styleHdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr("settings.cursor.style", "Cursor style").to_string(),
                value_label: state.cursor_theme.clone(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 22.0;
            let tcols = 4_usize;
            let tgap = 6.0_f32;
            let tw = (iw - (tcols as f32 - 1.0) * tgap) / (tcols as f32);
            let th = 44.0_f32;
            for (ti, &(theme_id, theme_label)) in crate::settings_store::CURSOR_THEME_IDS.iter().enumerate() {
                let col = ti % tcols;
                let row = ti / tcols;
                let short_lbl = theme_label.split_whitespace().next().unwrap_or(theme_id);
                controls.push(PanelControl {
                    id: format!("cur.theme.{theme_id}"),
                    rect: RectF {
                        x: ix + (col as f32) * (tw + tgap),
                        y: y + (row as f32) * (th + tgap),
                        width: tw,
                        height: th,
                    },
                    kind: PanelControlKind::Swatch,
                    label: short_lbl.into(),
                    value_label: theme_id.into(),
                    active: state.cursor_theme == theme_id,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::CursorThemeThumb(theme_id),
                    action: InspectorControlAction::SelectCursorTheme(theme_id),
                });
            }
            let trows = crate::settings_store::CURSOR_THEME_IDS.len().div_ceil(tcols);
            y += (trows as f32) * (th + tgap) + 6.0;

            controls.push(PanelControl {
                id: "cur.size".into(),
                rect: RectF { x: ix, y, width: iw - 30.0, height: 34.0 },
                kind: PanelControlKind::Slider,
                label: state.tr("settings.cursor.size", "Cursor size").to_string(),
                value_label: format!("{:.2}×", state.cursor_size_pct / 50.0),
                active: false,
                slider_frac: ((state.cursor_size_pct - 60.0) / 120.0).clamp(0.0, 1.0),
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::SetCursorSize(state.cursor_size_pct),
            });
            controls.push(PanelControl {
                id: "cur.size.reset".into(),
                rect: RectF { x: ix + iw - 24.0, y: y + 6.0, width: 24.0, height: 22.0 },
                kind: PanelControlKind::PillButton,
                label: "↺".into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::ResetCursorSize,
            });
            y += 42.0;
            controls.push(PanelControl {
                id: "cur.smooth".into(),
                rect: RectF { x: ix, y, width: iw, height: 34.0 },
                kind: PanelControlKind::ToggleRow,
                label: state.tr("settings.cursor.smoothing", "Smoothing").to_string(),
                value_label: if state.cursor_smoothing { "On" } else { "Off" }.into(),
                active: state.cursor_smoothing,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::ToggleCursorSmooth,
            });
            y += 40.0;
            controls.push(PanelControl {
                id: "cur.bounce".into(),
                rect: RectF { x: ix, y, width: iw, height: 34.0 },
                kind: PanelControlKind::ToggleRow,
                label: state.tr("settings.cursor.clickBounce", "Click bounce").to_string(),
                value_label: if state.cursor_click_bounce { "On" } else { "Off" }.into(),
                active: state.cursor_click_bounce,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::ToggleClickBounce,
            });
            y += 40.0;
            controls.push(PanelControl {
                id: "cur.3d".into(),
                rect: RectF { x: ix, y, width: iw, height: 34.0 },
                kind: PanelControlKind::ToggleRow,
                label: state.tr("settings.cursor.3d", "3D cursor").to_string(),
                value_label: if state.cursor_3d { "On" } else { "Off" }.into(),
                active: state.cursor_3d,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::ToggleCursor3d,
            });
            y += 40.0;
            controls.push(PanelControl {
                id: "cur.impact".into(),
                rect: RectF { x: ix, y, width: iw, height: 34.0 },
                kind: PanelControlKind::ToggleRow,
                label: state.tr("settings.cursor.clickImpact", "Click impact").to_string(),
                value_label: if state.click_impact { "On" } else { "Off" }.into(),
                active: state.click_impact,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::ToggleClickImpact,
            });
            y += 42.0;
            controls.push(PanelControl {
                id: "cur.blur".into(),
                rect: RectF { x: ix, y, width: iw - 30.0, height: 34.0 },
                kind: PanelControlKind::Slider,
                label: state.tr("settings.cursor.motionBlur", "Motion blur").to_string(),
                value_label: format!("{}%", state.cursor_motion_blur_pct.round() as i32),
                active: false,
                slider_frac: (state.cursor_motion_blur_pct / 100.0).clamp(0.0, 1.0),
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::SetCursorMotionBlur(state.cursor_motion_blur_pct),
            });
            controls.push(PanelControl {
                id: "cur.blur.reset".into(),
                rect: RectF { x: ix + iw - 24.0, y: y + 6.0, width: 24.0, height: 22.0 },
                kind: PanelControlKind::PillButton,
                label: "↺".into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::ResetCursorMotionBlur,
            });
            y += 42.0;
        }
        InspectorFacet::Transcript => {
            let sub_w = (iw - 6.0) * 0.5;
            controls.push(PanelControl {
                id: "transcript.tab.transcript".into(),
                rect: RectF { x: ix, y, width: sub_w, height: 28.0 },
                kind: PanelControlKind::SegmentedTab,
                label: state.tr("settings.facets.transcript", "Transcript").to_string(),
                value_label: String::new(),
                active: state.transcript_subtab == TranscriptSubtab::Transcript,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::SetTranscriptSubtab(TranscriptSubtab::Transcript),
            });
            controls.push(PanelControl {
                id: "transcript.tab.captions".into(),
                rect: RectF { x: ix + sub_w + 6.0, y, width: sub_w, height: 28.0 },
                kind: PanelControlKind::SegmentedTab,
                label: state.tr("settings.captions.title", "Captions").to_string(),
                value_label: String::new(),
                active: state.transcript_subtab == TranscriptSubtab::Captions,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::SetTranscriptSubtab(TranscriptSubtab::Captions),
            });
            y += 36.0;

            match state.transcript_subtab {
                TranscriptSubtab::Transcript => {
                    if crate::transcript_ops::has_voiceover_lane(&state.doc) {
                        let lw = (iw - 6.0) * 0.5;
                        controls.push(PanelControl {
                            id: "tr.lane.rec".into(),
                            rect: RectF { x: ix, y, width: lw, height: 26.0 },
                            kind: PanelControlKind::SegmentedTab,
                            label: "Recording".into(),
                            value_label: String::new(),
                            active: state.caption_settings.caption_lane != "voiceover",
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::SetCaptionLane("recording"),
                        });
                        controls.push(PanelControl {
                            id: "tr.lane.vo".into(),
                            rect: RectF { x: ix + lw + 6.0, y, width: lw, height: 26.0 },
                            kind: PanelControlKind::SegmentedTab,
                            label: "Voiceover".into(),
                            value_label: String::new(),
                            active: state.caption_settings.caption_lane == "voiceover",
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::SetCaptionLane("voiceover"),
                        });
                        y += 32.0;
                    }

                    let bw = (iw - 6.0) * 0.5;
                    controls.push(PanelControl {
                        id: "tr.transcribeNow".into(),
                        rect: RectF { x: ix, y, width: bw, height: 30.0 },
                        kind: PanelControlKind::ActionButton,
                        label: state.tr("settings.transcript.transcribeNow", "Transcribe").to_string(),
                        value_label: String::new(),
                        active: true,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::TranscribeActiveClip,
                    });
                    controls.push(PanelControl {
                        id: "tr.genVoiceover".into(),
                        rect: RectF { x: ix + bw + 6.0, y, width: bw, height: 30.0 },
                        kind: PanelControlKind::PillButton,
                        label: format!("TTS ({})", TTS_PROVIDERS[state.tts_provider_idx]),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::GenerateVoiceover,
                    });
                    y += 36.0;

                    let tw = (iw - 12.0) / 3.0;
                    controls.push(PanelControl {
                        id: "tr.cutSilences".into(),
                        rect: RectF { x: ix, y, width: tw, height: 26.0 },
                        kind: PanelControlKind::PillButton,
                        label: "Cut pauses".into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::CutTranscriptSilences,
                    });
                    controls.push(PanelControl {
                        id: "tr.cutFillers".into(),
                        rect: RectF { x: ix + tw + 6.0, y, width: tw, height: 26.0 },
                        kind: PanelControlKind::PillButton,
                        label: "Cut fillers".into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::CutTranscriptFillers,
                    });
                    controls.push(PanelControl {
                        id: "tr.insertWord".into(),
                        rect: RectF { x: ix + (tw + 6.0) * 2.0, y, width: tw, height: 26.0 },
                        kind: PanelControlKind::PillButton,
                        label: "+ Word".into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::InsertSynthWord,
                    });
                    y += 32.0;

                    let words = crate::transcript_ops::build_transcript_words(
                        &state.doc,
                        &state.caption_settings.caption_lane,
                    );
                    if let Some(sel_id) = state.selected_transcript_word_id.as_deref() {
                        let is_trimmed = words
                            .iter()
                            .find(|w| w.word_id == sel_id)
                            .is_some_and(|w| w.trimmed);
                        controls.push(PanelControl {
                            id: "tr.sel.cutRestore".into(),
                            rect: RectF { x: ix, y, width: bw, height: 26.0 },
                            kind: PanelControlKind::PillButton,
                            label: if is_trimmed { "Restore word" } else { "Cut word (Del)" }.into(),
                            value_label: String::new(),
                            active: is_trimmed,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::ToggleTrimSelectedWord,
                        });
                        controls.push(PanelControl {
                            id: "tr.sel.editWord".into(),
                            rect: RectF { x: ix + bw + 6.0, y, width: bw, height: 26.0 },
                            kind: PanelControlKind::PillButton,
                            label: "Edit word".into(),
                            value_label: String::new(),
                            active: state.focused_input == Some(InputFocusTarget::TranscriptWordEdit),
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::StartEditSelectedWord,
                        });
                        y += 32.0;
                    }

                    if state.focused_input == Some(InputFocusTarget::TranscriptWordEdit) {
                        controls.push(PanelControl {
                            id: "tr.wordEdit".into(),
                            rect: RectF { x: ix, y, width: iw - 56.0, height: 28.0 },
                            kind: PanelControlKind::TextInput,
                            label: "Word".into(),
                            value_label: state.transcript_word_edit_draft.clone(),
                            active: true,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::FocusSettingsField(InputFocusTarget::TranscriptWordEdit),
                        });
                        controls.push(PanelControl {
                            id: "tr.wordEdit.ok".into(),
                            rect: RectF { x: ix + iw - 50.0, y, width: 50.0, height: 28.0 },
                            kind: PanelControlKind::ActionButton,
                            label: "Save".into(),
                            value_label: String::new(),
                            active: true,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::CommitEditSelectedWord,
                        });
                        y += 34.0;
                    }

                    if words.is_empty() {
                        controls.push(PanelControl {
                            id: "tr.empty".into(),
                            rect: RectF { x: ix, y, width: iw, height: 24.0 },
                            kind: PanelControlKind::SectionHeader,
                            label: state
                                .tr("settings.transcript.noTranscript", "No transcript yet — click Transcribe")
                                .to_string(),
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::None,
                        });
                        y += 30.0;
                    } else {
                        controls.push(PanelControl {
                            id: "tr.hint".into(),
                            rect: RectF { x: ix, y, width: iw, height: 18.0 },
                            kind: PanelControlKind::SectionHeader,
                            label: "Click: seek · Del: cut · Dbl-click: edit".into(),
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::None,
                        });
                        y += 22.0;
                        let mut cx = ix;
                        let mut cy = y;
                        let active_cue = crate::transcript_ops::active_cue_word_id(&words, state.timeline_sec);
                        for w in &words {
                            let chip_w =
                                ((w.text.chars().count() as f32) * 7.8 + 14.0).clamp(32.0, iw);
                            if cx + chip_w > ix + iw {
                                cx = ix;
                                cy += 28.0;
                            }
                            let is_now = active_cue == Some(w.word_id.as_str());
                            let is_sel =
                                state.selected_transcript_word_id.as_deref() == Some(w.word_id.as_str());
                            let tag = match (w.trimmed, w.is_synth, is_sel) {
                                (true, _, _) => "TRIM",
                                (false, true, _) => "SYNTH",
                                (false, false, true) => "SEL",
                                _ => "OK",
                            };
                            controls.push(PanelControl {
                                id: format!("tr.word.{}", w.word_id),
                                rect: RectF { x: cx, y: cy, width: chip_w, height: 23.0 },
                                kind: PanelControlKind::WordChip,
                                label: w.text.clone(),
                                value_label: format!("{tag}|{:.1}s", w.start_sec),
                                active: is_now,
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::Default,
                                action: InspectorControlAction::SelectTranscriptWord(
                                    w.word_id.clone(),
                                    w.start_sec,
                                ),
                            });
                            cx += chip_w + 4.0;
                        }
                        y = cy + 32.0;
                    }
                }
                TranscriptSubtab::Captions => {
                    let cap = &state.caption_settings;
                    let cues = openscreen_core::captions::derive_caption_cues(&state.doc, cap);
                    controls.push(PanelControl {
                        id: "tr.captions".into(),
                        rect: RectF { x: ix, y, width: iw, height: 34.0 },
                        kind: PanelControlKind::ToggleRow,
                        label: state.tr("settings.captions.show", "Show captions").to_string(),
                        value_label: if cap.enabled {
                            format!("On · {} cues", cues.len())
                        } else {
                            "Off".into()
                        },
                        active: cap.enabled,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ToggleCaptions,
                    });
                    y += 42.0;
                    controls.push(PanelControl {
                        id: "cap.style.hdr".into(),
                        rect: RectF { x: ix, y, width: iw, height: 18.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: state.tr("settings.captions.style", "Style").to_string(),
                        value_label: cap
                            .active_style_id()
                            .unwrap_or("custom")
                            .to_string(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                    y += 22.0;
                    let sw = (iw - 6.0) * 0.5;
                    for (si, &style_name) in CAPTION_STYLES.iter().enumerate() {
                        let col = si % 2;
                        let row = si / 2;
                        controls.push(PanelControl {
                            id: format!("cap.style.{style_name}"),
                            rect: RectF {
                                x: ix + (col as f32) * (sw + 6.0),
                                y: y + (row as f32) * 34.0,
                                width: sw,
                                height: 29.0,
                            },
                            kind: PanelControlKind::PillButton,
                            label: style_name.into(),
                            value_label: String::new(),
                            active: cap
                                .active_style_id()
                                .is_some_and(|s| s.eq_ignore_ascii_case(style_name)),
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::SelectCaptionStyle(si),
                        });
                    }
                    y += 74.0;

                    // Language & Translation row
                    controls.push(PanelControl {
                        id: "cap.lang".into(),
                        rect: RectF { x: ix, y, width: iw, height: 28.0 },
                        kind: PanelControlKind::PillButton,
                        label: state.tr("settings.captions.displayLanguage", "Display language").to_string(),
                        value_label: format!(
                            "{} ▾",
                            cap.language.as_deref().unwrap_or("Original")
                        ),
                        active: cap.language.is_some(),
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::CycleCaptionLanguage,
                    });
                    y += 34.0;
                    controls.push(PanelControl {
                        id: "cap.targetLang".into(),
                        rect: RectF { x: ix, y, width: iw * 0.42, height: 30.0 },
                        kind: PanelControlKind::PillButton,
                        label: format!("-> {}", state.caption_target_lang.to_ascii_uppercase()),
                        value_label: "Target".into(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::CycleCaptionTargetLang,
                    });
                    controls.push(PanelControl {
                        id: "cap.translate".into(),
                        rect: RectF { x: ix + iw * 0.42 + 6.0, y, width: iw * 0.58 - 6.0, height: 30.0 },
                        kind: PanelControlKind::ActionButton,
                        label: state.tr("settings.captions.translate", "Translate captions").to_string(),
                        value_label: String::new(),
                        active: true,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::TranslateCaptions,
                    });
                    y += 36.0;
                    if cap.language.is_some() {
                        controls.push(PanelControl {
                            id: "cap.delTrans".into(),
                            rect: RectF { x: ix, y, width: iw, height: 26.0 },
                            kind: PanelControlKind::PillButton,
                            label: "Delete selected translation".into(),
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::DeleteCaptionTranslation,
                        });
                        y += 32.0;
                    }

                    // Typography & Plate customization
                    controls.push(PanelControl {
                        id: "cap.font.hdr".into(),
                        rect: RectF { x: ix, y, width: iw, height: 18.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: "Typography & Plate".into(),
                        value_label: cap.font_family.clone(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                    y += 22.0;
                    const CAP_FONTS: &[&str] = &["Inter", "Geist", "Oswald", "Georgia"];
                    let fw = (iw - 6.0) * 0.5;
                    for (fi, &fname) in CAP_FONTS.iter().enumerate() {
                        controls.push(PanelControl {
                            id: format!("cap.font.{fname}"),
                            rect: RectF {
                                x: ix + ((fi % 2) as f32) * (fw + 6.0),
                                y: y + ((fi / 2) as f32) * 28.0,
                                width: fw,
                                height: 24.0,
                            },
                            kind: PanelControlKind::PillButton,
                            label: fname.into(),
                            value_label: String::new(),
                            active: cap.font_family.eq_ignore_ascii_case(fname),
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::SetCaptionFont(fname),
                        });
                    }
                    y += 58.0;
                    controls.push(PanelControl {
                        id: "cap.bold".into(),
                        rect: RectF { x: ix, y, width: iw, height: 30.0 },
                        kind: PanelControlKind::ToggleRow,
                        label: state.tr("settings.captions.bold", "Bold text").to_string(),
                        value_label: if cap.font_weight == "bold" { "Bold" } else { "Regular" }.into(),
                        active: cap.font_weight == "bold",
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ToggleCaptionBold,
                    });
                    y += 36.0;
                    controls.push(PanelControl {
                        id: "cap.fontSize".into(),
                        rect: RectF { x: ix, y, width: iw, height: 34.0 },
                        kind: PanelControlKind::Slider,
                        label: state.tr("settings.captions.fontSize", "Font size").to_string(),
                        value_label: format!("{}px", cap.font_size.round() as i32),
                        active: false,
                        slider_frac: ((cap.font_size - openscreen_core::captions::CAPTION_FONT_SIZE_MIN)
                            / (openscreen_core::captions::CAPTION_FONT_SIZE_MAX
                                - openscreen_core::captions::CAPTION_FONT_SIZE_MIN))
                            .clamp(0.0, 1.0),
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::SetCaptionFontSize(cap.font_size),
                    });
                    y += 40.0;
                    let pw3 = (iw - 12.0) / 3.0;
                    for (pi, (pid, plbl)) in [("none", "None"), ("dark", "Dark plate"), ("light", "Light plate")]
                        .into_iter()
                        .enumerate()
                    {
                        let active = if pid == "none" {
                            !cap.background_enabled
                        } else if pid == "light" {
                            cap.background_enabled && cap.background_color.eq_ignore_ascii_case("#ffffff")
                        } else {
                            cap.background_enabled && cap.background_color.eq_ignore_ascii_case("#000000")
                        };
                        controls.push(PanelControl {
                            id: format!("cap.plate.{pid}"),
                            rect: RectF { x: ix + (pi as f32) * (pw3 + 6.0), y, width: pw3, height: 26.0 },
                            kind: PanelControlKind::PillButton,
                            label: plbl.into(),
                            value_label: String::new(),
                            active,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::SetCaptionPlate(pid),
                        });
                    }
                    y += 32.0;
                    if cap.background_enabled {
                        controls.push(PanelControl {
                            id: "cap.plateOpacity".into(),
                            rect: RectF { x: ix, y, width: iw, height: 34.0 },
                            kind: PanelControlKind::Slider,
                            label: state.tr("settings.captions.backgroundOpacity", "Plate opacity").to_string(),
                            value_label: format!("{}%", (cap.background_opacity * 100.0).round() as i32),
                            active: false,
                            slider_frac: ((cap.background_opacity
                                - openscreen_core::captions::CAPTION_PLATE_OPACITY_MIN)
                                / (openscreen_core::captions::CAPTION_PLATE_OPACITY_MAX
                                    - openscreen_core::captions::CAPTION_PLATE_OPACITY_MIN))
                                .clamp(0.0, 1.0),
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::SetCaptionPlateOpacity(cap.background_opacity),
                        });
                        y += 40.0;
                    }
                    const CAP_COLORS: &[(&str, u32)] = &[
                        ("#ffffff", 0xffffff),
                        ("#fde047", 0xfde047),
                        ("#34d399", 0x34d399),
                        ("#38bdf8", 0x38bdf8),
                        ("#111111", 0x111111),
                    ];
                    let cw = (iw - 20.0) / 5.0;
                    for (ci, &(chex, hex_u32)) in CAP_COLORS.iter().enumerate() {
                        controls.push(PanelControl {
                            id: format!("cap.color.{ci}"),
                            rect: RectF { x: ix + (ci as f32) * (cw + 5.0), y, width: cw, height: 22.0 },
                            kind: PanelControlKind::Swatch,
                            label: String::new(),
                            value_label: chex.into(),
                            active: cap.color.eq_ignore_ascii_case(chex),
                            slider_frac: 0.0,
                            swatch_colors: Some([hex_u32, hex_u32]),
                            visual: ControlVisual::SolidSwatch(hex_u32),
                            action: InspectorControlAction::SetCaptionColor(chex),
                        });
                    }
                    y += 30.0;

                    // 6-anchor Position Grid + Insets + Line Length
                    controls.push(PanelControl {
                        id: "cap.pos.hdr".into(),
                        rect: RectF { x: ix, y, width: iw, height: 18.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: state.tr("settings.captions.position", "Position & Line length").to_string(),
                        value_label: format!("{}-{}", cap.anchor_v, cap.anchor_h),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                    y += 22.0;
                    const ANCHORS: &[(&str, &str, &str)] = &[
                        ("top", "left", "↖ Top-L"),
                        ("top", "center", "↑ Top"),
                        ("top", "right", "↗ Top-R"),
                        ("bottom", "left", "↙ Bot-L"),
                        ("bottom", "center", "↓ Bottom"),
                        ("bottom", "right", "↘ Bot-R"),
                    ];
                    for (ai, &(av, ah, albl)) in ANCHORS.iter().enumerate() {
                        controls.push(PanelControl {
                            id: format!("cap.anchor.{av}.{ah}"),
                            rect: RectF {
                                x: ix + ((ai % 3) as f32) * (pw3 + 6.0),
                                y: y + ((ai / 3) as f32) * 30.0,
                                width: pw3,
                                height: 26.0,
                            },
                            kind: PanelControlKind::PillButton,
                            label: albl.into(),
                            value_label: String::new(),
                            active: cap.anchor_v == av && cap.anchor_h == ah,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::SetCaptionAnchor(av, ah),
                        });
                    }
                    y += 64.0;
                    controls.push(PanelControl {
                        id: "cap.insetY".into(),
                        rect: RectF { x: ix, y, width: iw, height: 34.0 },
                        kind: PanelControlKind::Slider,
                        label: if cap.anchor_v == "bottom" {
                            "Distance from bottom"
                        } else {
                            "Distance from top"
                        }
                        .into(),
                        value_label: format!("{:.1}%", cap.inset_y),
                        active: false,
                        slider_frac: (cap.inset_y / openscreen_core::captions::CAPTION_INSET_Y_MAX)
                            .clamp(0.0, 1.0),
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::SetCaptionInsetY(cap.inset_y),
                    });
                    y += 38.0;
                    if cap.anchor_h != "center" {
                        controls.push(PanelControl {
                            id: "cap.insetX".into(),
                            rect: RectF { x: ix, y, width: iw, height: 34.0 },
                            kind: PanelControlKind::Slider,
                            label: if cap.anchor_h == "left" {
                                "Distance from left"
                            } else {
                                "Distance from right"
                            }
                            .into(),
                            value_label: format!("{:.1}%", cap.inset_x),
                            active: false,
                            slider_frac: (cap.inset_x / openscreen_core::captions::CAPTION_INSET_X_MAX)
                                .clamp(0.0, 1.0),
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::SetCaptionInsetX(cap.inset_x),
                        });
                        y += 38.0;
                    }
                    controls.push(PanelControl {
                        id: "cap.minWords".into(),
                        rect: RectF { x: ix, y, width: iw, height: 34.0 },
                        kind: PanelControlKind::Slider,
                        label: state.tr("settings.captions.minWords", "Min words").to_string(),
                        value_label: format!("{}", cap.min_words_per_line),
                        active: false,
                        slider_frac: ((cap.min_words_per_line as f32 - 1.0) / 11.0).clamp(0.0, 1.0),
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::SetCaptionMinWords(cap.min_words_per_line),
                    });
                    y += 38.0;
                    controls.push(PanelControl {
                        id: "cap.maxWords".into(),
                        rect: RectF { x: ix, y, width: iw, height: 34.0 },
                        kind: PanelControlKind::Slider,
                        label: state.tr("settings.captions.maxWords", "Max words").to_string(),
                        value_label: format!("{}", cap.max_words_per_line),
                        active: false,
                        slider_frac: ((cap.max_words_per_line as f32 - 1.0) / 11.0).clamp(0.0, 1.0),
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::SetCaptionMaxWords(cap.max_words_per_line),
                    });
                    y += 42.0;
                }
            }
        }
    }

    let content_height = (y - start_y + 18.0).max(0.0);
    let max_scroll = (content_height - body_rect.height).max(0.0);
    let scroll = state.inspector_scroll_y.clamp(0.0, max_scroll);
    if scroll > 0.0 {
        for ctrl in &mut controls {
            ctrl.rect.y -= scroll;
        }
    }
    (controls, content_height)
}

pub(crate) fn build_rec_controls(state: &EditorPilotState, card: RectF) -> Vec<PanelControl> {
    let ix = card.x + 14.0;
    let iw = (card.width - 28.0).max(160.0);
    let mut y = card.y + 14.0;
    let mut out = Vec::new();
    let half_w = (iw - 6.0) * 0.5;
    out.push(PanelControl {
        id: "rec.flt.display".into(),
        rect: RectF { x: ix, y, width: half_w, height: 26.0 },
        kind: PanelControlKind::SegmentedTab,
        label: state.tr_bi("editor.rec.screen", "Screen", "Écran").to_string(),
        value_label: String::new(),
        active: state.rec_source_filter != "window",
        slider_frac: 0.0,
        swatch_colors: None,
        visual: ControlVisual::Default,
        action: InspectorControlAction::RecSetSourceFilter("display"),
    });
    out.push(PanelControl {
        id: "rec.flt.window".into(),
        rect: RectF { x: ix + half_w + 6.0, y, width: half_w, height: 26.0 },
        kind: PanelControlKind::SegmentedTab,
        label: state.tr_bi("editor.rec.window", "Window", "Fenêtre").to_string(),
        value_label: String::new(),
        active: state.rec_source_filter == "window",
        slider_frac: 0.0,
        swatch_colors: None,
        visual: ControlVisual::Default,
        action: InspectorControlAction::RecSetSourceFilter("window"),
    });
    y += 32.0;
    let src_lbl = state
        .rec_sources
        .get(state.rec_source_idx)
        .map(|s| s.label.clone())
        .unwrap_or_else(|| "Display 1 · 1920×1080".into());
    out.push(PanelControl {
        id: "rec.source.row".into(),
        rect: RectF { x: ix, y, width: iw, height: 30.0 },
        kind: PanelControlKind::PillButton,
        label: state.tr("editor.rec.source", "Source").to_string(),
        value_label: src_lbl,
        active: false,
        slider_frac: 0.0,
        swatch_colors: None,
        visual: ControlVisual::Default,
        action: InspectorControlAction::RecCycleSource,
    });
    y += 35.0;
    let items = [
        (
            "rec.sys",
            state.tr("editor.rec.systemAudio", "System audio"),
            state.rec_system_audio,
            InspectorControlAction::RecToggleSystemAudio,
        ),
        (
            "rec.mic",
            state.tr("editor.rec.microphone", "Microphone"),
            state.rec_mic,
            InspectorControlAction::RecToggleMic,
        ),
        (
            "rec.cam",
            state.tr("editor.rec.camera", "Camera"),
            state.rec_camera,
            InspectorControlAction::RecToggleCamera,
        ),
        (
            "rec.cur",
            state.tr("editor.rec.editableCursor", "Editable cursor"),
            state.rec_editable_cursor,
            InspectorControlAction::RecToggleEditableCursor,
        ),
        (
            "rec.zoom",
            state.tr("editor.rec.autoZoom", "Auto-zoom after recording"),
            state.rec_auto_zoom,
            InspectorControlAction::RecToggleAutoZoom,
        ),
        (
            "rec.icons",
            state.tr("editor.rec.hideDesktopIcons", "Hide desktop icons"),
            state.rec_hide_icons,
            InspectorControlAction::RecToggleHideIcons,
        ),
    ];
    for (id, lbl, active, action) in items {
        if y + 72.0 > card.y + card.height {
            break;
        }
        let val = if id == "rec.mic" && active {
            format!("On · {}%", (state.rec_mic_level * 100.0).round() as i32)
        } else if active {
            state.tr("editor.rec.on", "On").to_string()
        } else {
            state.tr("editor.rec.off", "Off").to_string()
        };
        out.push(PanelControl {
            id: id.into(),
            rect: RectF { x: ix, y, width: iw, height: 32.0 },
            kind: PanelControlKind::ToggleRow,
            label: lbl.to_string(),
            value_label: val,
            active,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::Default,
            action,
        });
        y += 35.0;
    }
    if y + 68.0 <= card.y + card.height {
        out.push(PanelControl {
            id: "rec.countdown".into(),
            rect: RectF { x: ix, y, width: iw, height: 30.0 },
            kind: PanelControlKind::ToggleRow,
            label: state.tr_bi("editor.rec.countdown", "3s countdown", "Compte à rebours 3s").to_string(),
            value_label: if state.rec_countdown_sec > 0 { "3s".into() } else { "Off".into() },
            active: state.rec_countdown_sec > 0,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::Default,
            action: InspectorControlAction::RecToggleCountdown,
        });
        y += 34.0;
    }
    if y + 66.0 <= card.y + card.height {
        let rec_dir = state.effective_recordings_dir().display().to_string();
        let char_count = rec_dir.chars().count();
        let short_dir: String = if char_count > 19 {
            let tail: String = rec_dir
                .chars()
                .rev()
                .take(18)
                .collect::<String>()
                .chars()
                .rev()
                .collect();
            format!("…{tail}")
        } else {
            rec_dir
        };
        out.push(PanelControl {
            id: "rec.folder.row".into(),
            rect: RectF { x: ix, y, width: iw, height: 28.0 },
            kind: PanelControlKind::PillButton,
            label: state
                .tr("editor.rec.recordingsFolder", "Recordings folder")
                .to_string(),
            value_label: short_dir,
            active: false,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::Default,
            action: InspectorControlAction::RecChangeFolder,
        });
        let bw = (iw - 6.0) * 0.5;
        out.push(PanelControl {
            id: "rec.folder.open".into(),
            rect: RectF { x: ix, y: y + 34.0, width: bw, height: 28.0 },
            kind: PanelControlKind::PillButton,
            label: "Open".into(),
            value_label: String::new(),
            active: false,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::Default,
            action: InspectorControlAction::RecOpenFolder,
        });
        out.push(PanelControl {
            id: "rec.folder.reset".into(),
            rect: RectF { x: ix + bw + 6.0, y: y + 34.0, width: bw, height: 28.0 },
            kind: PanelControlKind::PillButton,
            label: "Reset".into(),
            value_label: String::new(),
            active: false,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::Default,
            action: InspectorControlAction::RecResetFolder,
        });
    }
    out
}

