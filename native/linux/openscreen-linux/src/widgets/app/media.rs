//! The Media strip uses the same raw clip order and undo stack as Edit.
use std::{cell::RefCell, rc::Rc};

use anyhow::{Context, Result};
use gtk4::{gdk, glib, prelude::*};
use openscreen_core::{
    commands::CommandHistory,
    document::{AssetKind, AxcutDocument},
    timeline::append_video_asset,
};

use super::{timeline_span_duration_sec, TimelineEdit};
use crate::widgets::timeline::attach_audio;

pub(super) const MARGIN: f64 = 18.;
pub(super) const TOP: f64 = 62.;
pub(super) const HEIGHT: f64 = 66.;

pub(super) fn usable_width(width: f64) -> f64 {
    (width - MARGIN * 2.).max(120.)
}

fn time_at(doc: &AxcutDocument, width: f64, x: f64) -> f64 {
    ((x - MARGIN) / usable_width(width)).clamp(0., 1.) * timeline_span_duration_sec(doc).max(1.)
}

// Keep the payload private to the application. External filenames and text
// must continue to go through the normal importer.
#[derive(Clone, glib::Boxed)]
#[boxed_type(name = "OpenScreenMediaDrag")]
enum Item {
    Asset(String),
    Clip(String),
}

impl Item {
    fn apply(self, doc: &mut AxcutDocument, history: &mut CommandHistory, at: f64) -> Result<bool> {
        match self {
            Self::Asset(id) => {
                let asset = doc
                    .assets
                    .iter()
                    .find(|a| a.id == id)
                    .context("Media unavailable.")?;
                if asset.kind == AssetKind::Audio
                    && doc.audio_tracks.iter().any(|t| t.asset_id == id)
                {
                    return Ok(false);
                }
                let mut next = doc.clone();
                let label = match asset.kind {
                    // A library drop appends a full, independent occurrence,
                    // regardless of the position of the pointer on the strip.
                    AssetKind::Video => {
                        append_video_asset(&mut next, &id).context("Video unavailable.")?;
                        "Add media clip"
                    }
                    AssetKind::Audio => {
                        attach_audio(&mut next, 0., asset)?;
                        "Add audio"
                    }
                };
                history.push_snapshot(label, std::mem::replace(doc, next));
            }
            Self::Clip(id) => {
                let clips = &doc.timeline.clips;
                let from = clips
                    .iter()
                    .position(|c| c.id == id)
                    .context("Clip unavailable.")?;
                let to = clips
                    .iter()
                    .filter(|c| {
                        c.id != id && at >= (c.timeline_start_sec + c.timeline_end_sec) * 0.5
                    })
                    .count();
                if from == to {
                    return Ok(false);
                }
                TimelineEdit::Reorder(id, to).apply(doc, history)?;
            }
        }
        Ok(true)
    }
}

pub(super) fn bind_card(card: &gtk4::Box, asset_id: &str) {
    let source = gtk4::DragSource::new();
    source.set_actions(gdk::DragAction::COPY);
    let id = asset_id.to_owned();
    source.connect_prepare(move |source, x, y| {
        let widget = source.widget()?;
        source.set_icon(
            Some(&gtk4::WidgetPaintable::new(Some(&widget))),
            x as i32,
            y as i32,
        );
        Some(gdk::ContentProvider::for_value(
            &Item::Asset(id.clone()).to_value(),
        ))
    });
    card.add_controller(source);
}

pub(super) fn bind_strip(
    canvas: &gtk4::DrawingArea,
    parent: &libadwaita::ApplicationWindow,
    doc: Rc<RefCell<AxcutDocument>>,
    history: Rc<RefCell<CommandHistory>>,
    changed: Rc<dyn Fn()>,
) {
    let source = gtk4::DragSource::new();
    source.set_actions(gdk::DragAction::MOVE);
    let current = doc.clone();
    source.connect_prepare(move |source, x, y| {
        if !(TOP..=TOP + HEIGHT).contains(&y) {
            return None;
        }
        let doc = current.borrow();
        let at = time_at(&doc, source.widget()?.width() as f64, x);
        let clip = doc
            .timeline
            .clips
            .iter()
            .find(|c| (c.timeline_start_sec..c.timeline_end_sec).contains(&at))?;
        Some(gdk::ContentProvider::for_value(
            &Item::Clip(clip.id.clone()).to_value(),
        ))
    });
    canvas.add_controller(source);

    let drop = gtk4::DropTarget::new(
        Item::static_type(),
        gdk::DragAction::COPY | gdk::DragAction::MOVE,
    );
    let parent = parent.downgrade();
    drop.connect_drop(move |target, value, x, _| {
        let (Ok(item), Some(widget)) = (value.get::<Item>(), target.widget()) else {
            return false;
        };
        let at = time_at(&doc.borrow(), widget.width() as f64, x);
        let outcome = item.apply(&mut doc.borrow_mut(), &mut history.borrow_mut(), at);
        match outcome {
            Ok(modified) => {
                if modified {
                    // Media refresh rebuilds the drag source. Let GTK finish
                    // the drop first, including its cursor and drag icon.
                    let changed = changed.clone();
                    glib::idle_add_local_once(move || changed());
                }
                true
            }
            Err(err) => {
                gtk4::AlertDialog::builder()
                    .message(err.to_string())
                    .build()
                    .show(parent.upgrade().as_ref());
                false
            }
        }
    });
    canvas.add_controller(drop);
}

#[cfg(test)]
mod tests {
    use super::*;
    use openscreen_core::document::create_empty_document;

    #[test]
    fn library_adds_full_clips_once_per_drop_and_reorders_without_copying() -> Result<()> {
        let mut doc = create_empty_document("qa", "QA", "2026-01-01T00:00:00Z");
        let mut history = CommandHistory::default();
        for (id, kind) in [("a", "video"), ("b", "audio")] {
            doc.assets.push(serde_json::from_value(serde_json::json!({
                "id":id, "kind":kind, "label":id, "originalPath":id, "durationSec":5.
            }))?);
        }
        assert!(Item::Asset("a".into()).apply(&mut doc, &mut history, 0.)?);
        assert!(Item::Asset("a".into()).apply(&mut doc, &mut history, 0.)?);
        let second = doc.timeline.clips[1].id.clone();
        assert_ne!(second, doc.timeline.clips[0].id);
        assert_eq!(doc.timeline.clips[1].timeline_start_sec, 5.);
        assert_eq!(time_at(&doc, 236., 118.), 5.);
        assert!(Item::Clip(second.clone()).apply(&mut doc, &mut history, 0.)?);
        assert_eq!(doc.timeline.clips.len(), 2);
        assert_eq!(doc.timeline.clips[0].id, second);
        assert!(!Item::Clip(second.clone()).apply(&mut doc, &mut history, 0.)?);
        assert!(Item::Asset("b".into()).apply(&mut doc, &mut history, 0.)?);
        assert!(!Item::Asset("b".into()).apply(&mut doc, &mut history, 0.)?);
        assert_eq!(doc.audio_tracks.len(), 1);
        assert_eq!(doc.timeline.clips.len(), 2);
        assert_eq!(doc.assets.len(), 2);
        history.undo(&mut doc);
        assert!(doc.audio_tracks.is_empty());
        history.undo(&mut doc);
        assert_eq!(doc.timeline.clips[1].id, second);
        history.undo(&mut doc);
        assert_eq!(doc.timeline.clips.len(), 1);
        Ok(())
    }
}
