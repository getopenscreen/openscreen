//! Native Windows UI Automation (UIA) COM provider (`#[cfg(windows)]`)
//! powered by `accesskit` + `accesskit_windows`, exposing the full `openscreen-win`
//! editor accessibility tree (buttons, tabs, sliders, toggles, inputs, timeline pills)
//! with real screen-space coordinates and `Action::Click` / `Invoke` support.

#[cfg(windows)]
use std::collections::{HashMap, VecDeque};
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
        self.initial
            .lock()
            .ok()
            .and_then(|mut g| g.take())
    }
}

#[cfg(windows)]
pub struct WindowsAccessKitHost {
    adapter: Adapter,
    queue: Arc<Mutex<SharedActionQueue>>,
    snapshot: Arc<Mutex<Option<TreeUpdate>>>,
    last_signature: String,
}

#[cfg(windows)]
impl WindowsAccessKitHost {
    pub fn new(hwnd: HWND, state: &EditorPilotState, layout: &EditorLayout, origin: (f32, f32), scale: f32) -> Self {
        let queue = Arc::new(Mutex::new(SharedActionQueue {
            id_to_automation: HashMap::new(),
            pending: VecDeque::new(),
        }));
        let (initial_update, map) = build_accesskit_update(state, layout, origin, scale);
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
            last_signature: String::new(),
        }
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
        let (fresh, map) = build_accesskit_update(state, layout, origin, scale);
        if let Ok(mut g) = self.queue.lock() {
            g.id_to_automation = map;
        }
        if let Ok(mut snap) = self.snapshot.lock() {
            *snap = Some(fresh);
        }
        let mut activation = OpenScreenActivationHandler {
            initial: Arc::clone(&self.snapshot),
        };
        self.adapter
            .handle_wm_getobject(
                accesskit_windows::WPARAM(wparam.0),
                accesskit_windows::LPARAM(lparam.0),
                &mut activation,
            )
            .map(|res| {
                let lres: accesskit_windows::LRESULT = res.into();
                LRESULT(lres.0)
            })
    }

    pub fn sync_tree(
        &mut self,
        state: &EditorPilotState,
        layout: &EditorLayout,
        origin: (f32, f32),
        scale: f32,
    ) {
        let zoom_sig: Vec<u8> = state.doc.zoom_ranges.iter().map(|z| z.depth).collect();
        let sig = format!(
            "{:?}:{:?}:{:?}:{:?}:{}:{}:{}:{}:{}:{:.1}x{:.1}:{}:{}:{}:{}:{:?}:{}:{:.1}:{:.1}:{:.1}:{:?}:{:.1}:{}:{}:{}",
            state.mode,
            state.facet,
            state.dialog,
            state.settings_tab,
            state.presets_menu_open,
            state.chat_open,
            state.inspector_open,
            state.app_menu_open,
            state.doc.audio_tracks.len(),
            layout.width,
            layout.height,
            state.playing,
            state.locale,
            state.doc.project.title,
            state.selected_id.as_deref().unwrap_or(""),
            state.bg_tab,
            state.wallpaper_value,
            state.padding_pct,
            state.roundness_px,
            state.inspector_scroll_y,
            zoom_sig,
            (state.timeline_sec * 10.0).round() / 10.0,
            state.llm_provider_idx,
            state.whisper_model_idx,
            state.tts_provider_idx,
        );
        if sig == self.last_signature {
            return;
        }
        self.last_signature = sig;

        let (update, map) = build_accesskit_update(state, layout, origin, scale);
        if let Ok(mut g) = self.queue.lock() {
            g.id_to_automation = map;
        }
        if let Ok(mut snap) = self.snapshot.lock() {
            *snap = Some(update.clone());
        }
        if let Some(events) = self.adapter.update_if_active(|| update) {
            events.raise();
        }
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
fn build_accesskit_update(
    state: &EditorPilotState,
    layout: &EditorLayout,
    client_origin_px: (f32, f32),
    scale: f32,
) -> (TreeUpdate, HashMap<u64, String>) {
    let uia_root = build_uia_tree(state, layout);
    let mut nodes: Vec<(NodeId, Node)> = Vec::new();
    let mut id_map: HashMap<u64, String> = HashMap::new();
    let mut next_id = 2_u64;

    let root_node_id = ROOT_NODE_ID;
    push_uia_recursive(
        &uia_root,
        Some(root_node_id),
        &mut next_id,
        client_origin_px,
        scale,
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
    next_id: &mut u64,
    origin: (f32, f32),
    scale: f32,
    out_nodes: &mut Vec<(NodeId, Node)>,
    id_map: &mut HashMap<u64, String>,
) -> NodeId {
    let id = forced_id.unwrap_or_else(|| {
        let cur = *next_id;
        *next_id += 1;
        NodeId(cur)
    });
    id_map.insert(id.0, uia.automation_id.clone());

    let mut child_ids = Vec::with_capacity(uia.children.len());
    for child in &uia.children {
        let cid = push_uia_recursive(child, None, next_id, origin, scale, out_nodes, id_map);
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
    node.set_bounds(AkRect {
        x0: (origin.0 + uia.bounds.x * scale) as f64,
        y0: (origin.1 + uia.bounds.y * scale) as f64,
        x1: (origin.0 + (uia.bounds.x + uia.bounds.width) * scale) as f64,
        y1: (origin.1 + (uia.bounds.y + uia.bounds.height) * scale) as f64,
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
        UiaRole::Button | UiaRole::Tab | UiaRole::ListItem
    ) {
        node.add_action(Action::Click);
    }
    if uia.role == UiaRole::Slider {
        node.add_action(Action::Click);
    }
    if !child_ids.is_empty() {
        node.set_children(child_ids);
    }

    out_nodes.push((id, node));
    id
}
