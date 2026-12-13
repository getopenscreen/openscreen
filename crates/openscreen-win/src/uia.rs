//! Native Windows UI Automation (UIA) COM provider (`#[cfg(windows)]`)
//! powered by `accesskit` + `accesskit_windows`, exposing the full `openscreen-win`
//! editor accessibility tree (buttons, tabs, sliders, toggles, inputs, timeline pills)
//! with accurate window-client coordinates (AccessKit adds `ClientToScreen` once!)
//! and deterministic `NodeId`s for reliable `Action::Click` / `Invoke` support.

#[cfg(windows)]
use std::collections::{HashMap, HashSet, VecDeque};
#[cfg(windows)]
use std::sync::{Arc, Mutex};

#[cfg(windows)]
use accesskit::{
    Action, ActionHandler, ActionRequest, ActivationHandler, Node, NodeId, Rect as AkRect, Role,
    Toggled, TreeId, TreeInfo, TreeUpdate,
};
#[cfg(windows)]
use accesskit_windows::Adapter;
#[cfg(windows)]
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};

#[cfg(windows)]
use crate::ui_model::{build_uia_tree, EditorLayout, EditorPilotState, UiAutomationNode, UiaRole};

#[cfg(windows)]
const ROOT_NODE_ID: NodeId = NodeId(1);

#[cfg(windows)]
#[derive(Debug, Clone)]
pub struct PendingUiaAction {
    pub automation_id: String,
    pub action: Action,
}

#[cfg(windows)]
struct SharedActionQueue {
    id_to_automation: HashMap<u64, String>,
    pending: VecDeque<PendingUiaAction>,
}

#[cfg(windows)]
struct OpenScreenActionHandler {
    queue: Arc<Mutex<SharedActionQueue>>,
}

#[cfg(windows)]
impl ActionHandler for OpenScreenActionHandler {
    fn do_action(&mut self, request: ActionRequest) {
        if let Ok(mut guard) = self.queue.lock() {
            if let Some(auto_id) = guard.id_to_automation.get(&request.target_node.0).cloned() {
                guard.pending.push_back(PendingUiaAction {
                    automation_id: auto_id,
                    action: request.action,
                });
            }
        }
    }
}

#[cfg(windows)]
struct OpenScreenActivationHandler {
    initial: Arc<Mutex<Option<TreeUpdate>>>,
}

#[cfg(windows)]
impl ActivationHandler for OpenScreenActivationHandler {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        self.initial.lock().ok().and_then(|mut g| g.take())
    }
}

#[cfg(windows)]
pub struct WindowsAccessKitHost {
    adapter: Adapter,
    queue: Arc<Mutex<SharedActionQueue>>,
    snapshot: Arc<Mutex<Option<TreeUpdate>>>,
    last_tree_hash: u64,
    uia_activated: bool,
}

#[cfg(windows)]
impl WindowsAccessKitHost {
    pub fn new(
        hwnd: HWND,
        state: &EditorPilotState,
        layout: &EditorLayout,
        origin: (f32, f32),
        scale: f32,
    ) -> Self {
        let uia_root = build_uia_tree(state, layout);
        Self::new_from_root(hwnd, &uia_root, origin, scale)
    }

    pub fn new_from_root(
        hwnd: HWND,
        uia_root: &UiAutomationNode,
        origin: (f32, f32),
        scale: f32,
    ) -> Self {
        let queue = Arc::new(Mutex::new(SharedActionQueue {
            id_to_automation: HashMap::new(),
            pending: VecDeque::new(),
        }));
        let initial_hash = hash_uia_tree(uia_root, origin, scale);
        let (initial_update, map) = build_accesskit_update_from_root(uia_root, scale);
        if let Ok(mut g) = queue.lock() {
            g.id_to_automation = map;
        }
        let snapshot = Arc::new(Mutex::new(Some(initial_update)));
        let adapter = Adapter::new(
            accesskit_windows::HWND(hwnd.0),
            true,
            OpenScreenActionHandler {
                queue: Arc::clone(&queue),
            },
        );
        Self {
            adapter,
            queue,
            snapshot,
            last_tree_hash: initial_hash,
            uia_activated: false,
        }
    }

    pub fn is_activated(&self) -> bool {
        self.uia_activated
    }

    pub fn handle_wm_getobject(
        &mut self,
        wparam: WPARAM,
        lparam: LPARAM,
        state: &EditorPilotState,
        layout: &EditorLayout,
        origin: (f32, f32),
        scale: f32,
    ) -> Option<LRESULT> {
        let uia_root = build_uia_tree(state, layout);
        self.handle_wm_getobject_root(wparam, lparam, &uia_root, origin, scale)
    }

    pub fn handle_wm_getobject_root(
        &mut self,
        wparam: WPARAM,
        lparam: LPARAM,
        uia_root: &UiAutomationNode,
        origin: (f32, f32),
        scale: f32,
    ) -> Option<LRESULT> {
        let tree_hash = hash_uia_tree(uia_root, origin, scale);
        let was_activated = self.uia_activated;
        let fresh_if_changed = if !was_activated || tree_hash != self.last_tree_hash {
            let (fresh, map) = build_accesskit_update_from_root(uia_root, scale);
            if let Ok(mut g) = self.queue.lock() {
                g.id_to_automation = map;
            }
            if let Ok(mut snap) = self.snapshot.lock() {
                *snap = Some(fresh.clone());
            }
            Some(fresh)
        } else {
            None
        };
        let mut activation = OpenScreenActivationHandler {
            initial: Arc::clone(&self.snapshot),
        };
        let res = self
            .adapter
            .handle_wm_getobject(
                accesskit_windows::WPARAM(wparam.0),
                accesskit_windows::LPARAM(lparam.0),
                &mut activation,
            )
            .map(|res| {
                let lres: accesskit_windows::LRESULT = res.into();
                LRESULT(lres.0)
            });
        if res.is_some() {
            if was_activated {
                if let Some(fresh) = fresh_if_changed {
                    if let Some(events) = self.adapter.update_if_active(|| fresh) {
                        events.raise();
                    }
                }
            }
            self.uia_activated = true;
            self.last_tree_hash = tree_hash;
        }
        res
    }

    pub fn sync_tree(
        &mut self,
        state: &EditorPilotState,
        layout: &EditorLayout,
        origin: (f32, f32),
        scale: f32,
    ) -> bool {
        if !self.uia_activated {
            return false;
        }
        let uia_root = build_uia_tree(state, layout);
        self.sync_root(&uia_root, origin, scale)
    }

    pub fn sync_root(
        &mut self,
        uia_root: &UiAutomationNode,
        origin: (f32, f32),
        scale: f32,
    ) -> bool {
        if !self.uia_activated {
            return false;
        }
        let tree_hash = hash_uia_tree(uia_root, origin, scale);
        if tree_hash == self.last_tree_hash {
            return false;
        }
        self.last_tree_hash = tree_hash;

        let (update, map) = build_accesskit_update_from_root(uia_root, scale);
        if let Ok(mut g) = self.queue.lock() {
            g.id_to_automation = map;
        }
        if let Ok(mut snap) = self.snapshot.lock() {
            *snap = Some(update.clone());
        }
        if let Some(events) = self.adapter.update_if_active(|| update) {
            events.raise();
        }
        true
    }

    pub fn drain_actions(&self) -> Vec<PendingUiaAction> {
        let mut out = Vec::new();
        if let Ok(mut g) = self.queue.lock() {
            while let Some(act) = g.pending.pop_front() {
                out.push(act);
            }
        }
        out
    }
}

#[cfg(windows)]
fn fnv1a_mix(h: &mut u64, bytes: &[u8]) {
    for &b in bytes {
        *h ^= b as u64;
        *h = h.wrapping_mul(0x100_0000_01b3);
    }
}

#[cfg(windows)]
fn hash_uia_tree(root: &UiAutomationNode, origin: (f32, f32), scale: f32) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    fnv1a_mix(&mut h, &(origin.0.round() as i32).to_le_bytes());
    fnv1a_mix(&mut h, &(origin.1.round() as i32).to_le_bytes());
    fnv1a_mix(&mut h, &((scale * 100.0).round() as i32).to_le_bytes());
    hash_uia_node_recursive(root, &mut h);
    h
}

#[cfg(windows)]
fn hash_uia_node_recursive(node: &UiAutomationNode, h: &mut u64) {
    fnv1a_mix(h, node.automation_id.as_bytes());
    fnv1a_mix(h, &[0xff]);
    let role_tag: u8 = match node.role {
        UiaRole::Window => 1,
        UiaRole::Button => 2,
        UiaRole::Slider => 3,
        UiaRole::Pane => 4,
        UiaRole::Text => 5,
        UiaRole::ListItem => 6,
        UiaRole::Tab => 7,
        UiaRole::TextInput => 8,
    };
    fnv1a_mix(h, &[role_tag]);
    fnv1a_mix(h, node.name.as_bytes());
    fnv1a_mix(h, &[0xfe]);
    if let Some(val) = &node.value {
        fnv1a_mix(h, val.as_bytes());
    }
    fnv1a_mix(h, &[0xfd]);
    for coord in [
        node.bounds.x,
        node.bounds.y,
        node.bounds.width,
        node.bounds.height,
    ] {
        fnv1a_mix(h, &((coord * 2.0).round() as i32).to_le_bytes());
    }
    fnv1a_mix(h, &(node.children.len() as u32).to_le_bytes());
    for child in &node.children {
        hash_uia_node_recursive(child, h);
    }
}

/// Deterministic stable `NodeId` derived from `automation_id`, avoiding reserved IDs `0` and `1`
/// (`ROOT_NODE_ID`) and disambiguating any duplicate IDs deterministically.
#[cfg(windows)]
fn stable_node_id(automation_id: &str, used: &mut HashSet<u64>) -> NodeId {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    fnv1a_mix(&mut h, automation_id.as_bytes());
    // Keep within positive i64/u64 space and never collide with 0 or ROOT_NODE_ID (1).
    let mut candidate = (h & 0x7fff_ffff_ffff_ffff).max(2);
    while candidate < 2 || !used.insert(candidate) {
        candidate = candidate.wrapping_add(1).max(2);
    }
    NodeId(candidate)
}

#[cfg(windows)]
fn build_accesskit_update_from_root(
    uia_root: &UiAutomationNode,
    scale: f32,
) -> (TreeUpdate, HashMap<u64, String>) {
    let mut nodes: Vec<(NodeId, Node)> = Vec::new();
    let mut id_map: HashMap<u64, String> = HashMap::new();
    let mut used_ids: HashSet<u64> = HashSet::new();
    used_ids.insert(ROOT_NODE_ID.0);

    let root_node_id = ROOT_NODE_ID;
    push_uia_recursive(
        uia_root,
        Some(root_node_id),
        scale,
        &mut used_ids,
        &mut nodes,
        &mut id_map,
    );

    let update = TreeUpdate {
        nodes,
        tree: Some(TreeInfo::new(root_node_id)),
        tree_id: TreeId::ROOT,
        focus: root_node_id,
    };
    (update, id_map)
}

#[cfg(windows)]
fn push_uia_recursive(
    uia: &UiAutomationNode,
    forced_id: Option<NodeId>,
    scale: f32,
    used_ids: &mut HashSet<u64>,
    out_nodes: &mut Vec<(NodeId, Node)>,
    id_map: &mut HashMap<u64, String>,
) -> NodeId {
    let id = forced_id.unwrap_or_else(|| stable_node_id(&uia.automation_id, used_ids));
    id_map.insert(id.0, uia.automation_id.clone());

    let mut child_ids = Vec::with_capacity(uia.children.len());
    for child in &uia.children {
        let cid = push_uia_recursive(child, None, scale, used_ids, out_nodes, id_map);
        child_ids.push(cid);
    }

    let role = match uia.role {
        UiaRole::Window => Role::Window,
        UiaRole::Button => Role::Button,
        UiaRole::Slider => Role::Slider,
        UiaRole::Pane => Role::Pane,
        UiaRole::Text => Role::Label,
        UiaRole::ListItem => Role::ListItem,
        UiaRole::Tab => Role::Tab,
        UiaRole::TextInput => Role::TextInput,
    };

    let mut node = Node::new(role);
    node.set_label(uia.name.clone());
    node.set_author_id(uia.automation_id.clone());
    // IMPORTANT: `accesskit_windows::Adapter` adds `ClientToScreen(hwnd, (0, 0))` itself in
    // `IRawElementProviderFragment::BoundingRectangle`. Passing window-client physical coordinates
    // here prevents double-adding the window screen origin!
    node.set_bounds(AkRect {
        x0: (uia.bounds.x * scale) as f64,
        y0: (uia.bounds.y * scale) as f64,
        x1: ((uia.bounds.x + uia.bounds.width) * scale) as f64,
        y1: ((uia.bounds.y + uia.bounds.height) * scale) as f64,
    });
    if let Some(val) = &uia.value {
        if val == "true" {
            node.set_toggled(Toggled::True);
        } else if val == "false" {
            node.set_toggled(Toggled::False);
        } else {
            node.set_value(val.clone());
        }
    }
    if matches!(
        uia.role,
        UiaRole::Button | UiaRole::Tab | UiaRole::ListItem | UiaRole::Slider
    ) {
        node.add_action(Action::Click);
    }
    if !child_ids.is_empty() {
        node.set_children(child_ids);
    }

    out_nodes.push((id, node));
    id
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::theme::ThemeMode;
    use crate::ui_model::{compute_editor_layout, EditorPilotState, InspectorFacet};
    use openscreen_core::document::create_empty_document;

    #[test]
    fn accesskit_bounds_are_client_relative_and_node_ids_stay_stable_across_popovers_and_tabs() {
        let doc = create_empty_document("uia_test", "UIA Test", "2026-01-01T00:00:00Z");
        let mut state = EditorPilotState::new(doc, ThemeMode::Dark, "en");
        let layout1 = compute_editor_layout(&state, 1440.0, 900.0);
        let root1 = build_uia_tree(&state, &layout1);
        let (upd1, map1) = build_accesskit_update_from_root(&root1, 1.0);

        let rail_id_1 = map1
            .iter()
            .find_map(|(k, v)| (v == "rail.Effects").then_some(*k))
            .expect("rail.Effects node");
        let rail_node_1 = upd1
            .nodes
            .iter()
            .find_map(|(id, n)| (id.0 == rail_id_1).then_some(n))
            .expect("rail.Effects accesskit node");
        let bounds1 = rail_node_1.bounds().expect("bounds");
        assert!(
            bounds1.x1 <= 1440.0,
            "rail.Effects must stay inside 1440px client bounds (no double-added origin): {bounds1:?}"
        );

        let h1 = hash_uia_tree(&root1, (80.0, 40.0), 1.0);
        let h_moved = hash_uia_tree(&root1, (120.0, 60.0), 1.0);
        assert_ne!(h1, h_moved, "window move must change UIA tree hash");

        // Open app menu + switch facet -> rail.Effects NodeId must remain identical!
        state.app_menu_open = true;
        state.facet = InspectorFacet::Audio;
        let layout2 = compute_editor_layout(&state, 1440.0, 900.0);
        let root2 = build_uia_tree(&state, &layout2);
        let h2 = hash_uia_tree(&root2, (80.0, 40.0), 1.0);
        assert_ne!(h1, h2, "popover/facet change must change UIA tree hash");
        let (_upd2, map2) = build_accesskit_update_from_root(&root2, 1.0);
        let rail_id_2 = map2
            .iter()
            .find_map(|(k, v)| (v == "rail.Effects").then_some(*k))
            .expect("rail.Effects node after switch");
        assert_eq!(
            rail_id_1, rail_id_2,
            "rail.Effects NodeId must stay deterministic across popover/facet switches"
        );
    }
}
