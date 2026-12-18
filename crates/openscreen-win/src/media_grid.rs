//! Scrolling is local to the media list. The header, detail drawer and timeline stay put.
use crate::ui_model::{EditorLayout, RectF};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MediaGrid {
    pub viewport: RectF,
    pub offset: f32,
    pub max_scroll: f32,
    pub thumb: Option<RectF>,
}

impl MediaGrid {
    pub fn new(viewport: RectF, content_bottom: f32, right_edge: f32, requested: f32) -> Self {
        let content_height = content_bottom + 16.0 - viewport.y;
        let max_scroll = (content_height - viewport.height).max(0.0);
        let offset = requested.clamp(0.0, max_scroll);
        let thumb = (max_scroll > 0.0).then(|| {
            let height = (viewport.height * viewport.height / content_height)
                .max(32.0)
                .min(viewport.height);
            RectF {
                x: right_edge + 12.0,
                y: viewport.y + (viewport.height - height) * (offset / max_scroll),
                width: 4.0,
                height,
            }
        });
        Self {
            viewport,
            offset,
            max_scroll,
            thumb,
        }
    }

    pub fn visible(self, rect: RectF) -> Option<RectF> {
        let v = self.viewport;
        let x = rect.x.max(v.x);
        let y = rect.y.max(v.y);
        let width = (rect.x + rect.width).min(v.x + v.width) - x;
        let height = (rect.y + rect.height).min(v.y + v.height) - y;
        (width > 0.0 && height > 0.0).then_some(RectF {
            x,
            y,
            width,
            height,
        })
    }

    pub fn wheel(self, lines: f32) -> f32 {
        (self.offset - lines * 54.0).clamp(0.0, self.max_scroll)
    }

    // The thin indicator has a wider hit area in the empty margin beside the cards.
    pub fn grab(self, x: f32, y: f32) -> Option<f32> {
        let thumb = self.thumb?;
        if !self.viewport.contains(x, y) || x < thumb.x - 5.0 || x > thumb.x + thumb.width + 5.0 {
            return None;
        }
        Some(if (thumb.y..=thumb.y + thumb.height).contains(&y) {
            y - thumb.y
        } else {
            thumb.height * 0.5
        })
    }

    pub fn drag(self, y: f32, grab_y: f32) -> f32 {
        let Some(thumb) = self.thumb else { return 0.0 };
        let travel = (self.viewport.height - thumb.height).max(1.0);
        ((y - self.viewport.y - grab_y) / travel).clamp(0.0, 1.0) * self.max_scroll
    }
}

impl EditorLayout {
    /// Click, context menu and drag must agree even for a partially visible row.
    pub fn media_card_at(&self, x: f32, y: f32) -> Option<&str> {
        if !self.media_grid.viewport.contains(x, y) {
            return None;
        }
        self.media_cards
            .iter()
            .find(|(_, _, rect)| rect.contains(x, y))
            .map(|(id, _, _)| id.as_str())
    }
}

#[cfg(test)]
mod tests {
    use crate::theme::ThemeMode;
    use crate::ui_model::{
        build_uia_tree, compute_editor_layout, create_demo_project_document,
        find_editable_text_box_at, hit_test_editor_ui, EditorPilotState, EditorWorkspaceMode,
        InputFocusTarget, UiControlHit,
    };

    fn library(count: usize) -> EditorPilotState {
        let mut doc = create_demo_project_document();
        let first = doc.assets[0].clone();
        for i in 2..=count {
            let mut asset = first.clone();
            asset.id = format!("asset_{i}");
            asset.label = format!("movie_{i:02}.mp4");
            doc.assets.push(asset);
        }
        let mut state = EditorPilotState::new(doc, ThemeMode::Dark, "fr");
        state.mode = EditorWorkspaceMode::Media;
        state
    }

    #[test]
    fn thirteenth_card_scrolls_into_view_without_moving_search_or_timeline() {
        let mut state = library(13);
        let top = compute_editor_layout(&state, 1802., 1024.);
        let card = top.media_cards[12].2;
        let visible = top.media_grid.visible(card).unwrap();
        assert!(visible.height < card.height);
        assert_eq!(
            top.media_card_at(card.x + 5., card.y + 5.),
            Some("asset_13")
        );
        let hidden_y = top.timeline_dock.y + 16.;
        assert!(card.contains(card.x + 5., hidden_y));
        assert_eq!(top.media_card_at(card.x + 5., hidden_y), None);
        assert!(!matches!(
            hit_test_editor_ui(&state, &top, card.x + 5., hidden_y),
            Some(UiControlHit::MediaSelectAsset(_))
        ));
        let tree = build_uia_tree(&state, &top);
        let controls = tree.children.iter().flat_map(|node| &node.children);
        assert_eq!(
            controls
                .clone()
                .find(|node| node.automation_id == "media.card.12")
                .unwrap()
                .bounds,
            visible
        );
        assert!(!controls
            .into_iter()
            .any(|node| node.automation_id == "media.import"));
        state.media_scroll_y = top.media_grid.wheel(-100.);
        let end = compute_editor_layout(&state, 1802., 1024.);
        assert_eq!(end.media_grid.offset, end.media_grid.max_scroll);
        assert_eq!(top.timeline_dock, end.timeline_dock);
        assert_eq!(top.media_search_rect, end.media_search_rect);
        let last = end.media_cards[12].2;
        assert_eq!(end.media_grid.visible(last), Some(last));
        assert_eq!(
            end.media_card_at(last.x + 4., last.y + 40.),
            Some("asset_13")
        );
        assert_eq!(
            hit_test_editor_ui(&state, &end, last.x + 4., last.y + 40.),
            Some(UiControlHit::MediaSelectAsset("asset_13".into()))
        );
        let button = end.media_import_btn;
        assert_eq!(
            hit_test_editor_ui(&state, &end, button.x + 4., button.y + 4.),
            Some(UiControlHit::MediaImport)
        );
        let search = end.media_search_rect;
        assert_eq!(end.media_card_at(search.x + 12., search.y + 12.), None);
        assert_eq!(
            find_editable_text_box_at(&state, &end, search.x + 12., search.y + 12.)
                .unwrap()
                .target,
            InputFocusTarget::MediaSearch
        );
        assert_eq!(end.media_grid.wheel(100.), 0.);
    }

    #[test]
    fn scroll_range_tracks_filtering_resizing_and_detail_drawer() {
        let mut state = library(21);
        let first = compute_editor_layout(&state, 960., 680.);
        let thumb = first.media_grid.thumb.unwrap();
        let grip = first.media_grid.grab(thumb.x + 1., thumb.y + 10.).unwrap();
        assert_eq!(first.media_grid.drag(thumb.y + 10., grip), 0.);
        state.media_scroll_y = first.media_grid.drag(3000., grip);
        assert_eq!(state.media_scroll_y, first.media_grid.max_scroll);
        let large = compute_editor_layout(&state, 1920., 1800.);
        assert_eq!(large.media_grid.offset, 0.);
        assert!(large.media_grid.thumb.is_none());
        state.media_selected_asset_id = Some("asset_13".into());
        let detail = compute_editor_layout(&state, 960., 680.);
        let drawer = detail.media_detail_panel.unwrap();
        assert!(!detail
            .media_grid
            .viewport
            .contains(drawer.x + 10., drawer.y + 150.));
        assert!(detail.media_grid.max_scroll > first.media_grid.max_scroll);
        state.focus_text_input(InputFocusTarget::MediaSearch, None, true);
        assert!(state.text_insert_str("movie_13"));
        assert_eq!(state.media_scroll_y, 0.);
        let filtered = compute_editor_layout(&state, 960., 680.);
        assert_eq!(filtered.media_cards.len(), 1);
        assert_eq!(filtered.media_cards[0].0, "asset_13");
        assert!(filtered.media_grid.thumb.is_none());
    }

    #[cfg(windows)]
    #[test]
    fn scrolling_only_repaints_pixels_inside_the_grid() {
        let gpu = crate::win_gpu::ZeroCopyGpuPipeline::new().unwrap();
        let mut state = library(13);
        let (before, top) = gpu.render_to_bgra_pixels(1802, 1024, 96., &state).unwrap();
        state.media_scroll_y = top.media_grid.max_scroll;
        let (after, _) = gpu.render_to_bgra_pixels(1802, 1024, 96., &state).unwrap();
        let viewport = top.media_grid.viewport;
        let start = viewport.y as usize * 1802 * 4;
        let end = (viewport.y + viewport.height) as usize * 1802 * 4;
        assert!(before[..start] == after[..start]);
        assert!(before[start..end] != after[start..end]);
        assert!(before[end..] == after[end..]);
    }
}
