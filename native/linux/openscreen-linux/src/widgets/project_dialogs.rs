//! Native GTK4 + Libadwaita Project Management Modals (`dlg.projects.full`):
//! - **Open Project Modal**: Scans `projects_root` + `recordings_dir` via
//!   `openscreen_app::recordings_store::scan_open_projects`, live search filter,
//!   inline Delete with confirmation + owned-recordings trash toggle, and Browse files.
//! - **New Project Modal**: Project name input + Create / Import media / Screen recording actions.
//! - **Unsaved Changes Confirmation Modal**: Cancel, Discard, Save & continue.

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use adw::prelude::*;
use gtk4::gdk;
use libadwaita as adw;
use openscreen_app::lucide_data::VectorIcon;
use openscreen_app::recordings_store::{
    delete_project_chat_file, format_bytes_human, move_to_trash, normalize_path_key,
    scan_open_projects, OpenProjectEntry,
};
use openscreen_core::document::AxcutDocument;

use crate::i18n::LocaleCatalog;
use crate::icons::lucide_image;

type VoidCallback = Rc<dyn Fn()>;
type RebuildSlot = Rc<RefCell<Option<VoidCallback>>>;

fn attach_escape_close(widget: &impl IsA<gtk4::Widget>, dialog: &adw::Dialog) {
    let key_ctrl = gtk4::EventControllerKey::new();
    let d_weak = dialog.downgrade();
    key_ctrl.connect_key_pressed(move |_, keyval, _, _| {
        if keyval == gdk::Key::Escape {
            if let Some(d) = d_weak.upgrade() {
                d.close();
            }
            return gtk4::glib::Propagation::Stop;
        }
        gtk4::glib::Propagation::Proceed
    });
    widget.add_controller(key_ctrl);
}

/// Starting workflow chosen inside the New Project modal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewProjectStartMode {
    Empty,
    ImportMedia,
    ScreenRecording,
}

/// Scan both `projects_root` and `recordings_dir`, deduplicating by normalized file path
/// and sorting newest-modified first.
pub fn collect_open_project_entries(
    projects_root: &Path,
    recordings_dir: &Path,
    open_project_path: Option<&Path>,
    open_doc: Option<&AxcutDocument>,
) -> Vec<OpenProjectEntry> {
    let mut seen = HashSet::new();
    let mut merged = Vec::new();
    for dir in [projects_root, recordings_dir] {
        for entry in scan_open_projects(dir, &[], open_project_path, open_doc) {
            let key = normalize_path_key(&entry.path);
            if seen.insert(key) {
                merged.push(entry);
            }
        }
    }
    merged.sort_by(|a, b| {
        b.modified_epoch_secs
            .cmp(&a.modified_epoch_secs)
            .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
    });
    merged
}

/// Case-insensitive filter for Open Project search queries (matches project title or path).
pub fn filter_project_entries<'a>(
    entries: &'a [OpenProjectEntry],
    query: &str,
) -> Vec<&'a OpenProjectEntry> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return entries.iter().collect();
    }
    entries
        .iter()
        .filter(|e| {
            e.title.to_ascii_lowercase().contains(&q)
                || e.path.to_string_lossy().to_ascii_lowercase().contains(&q)
        })
        .collect()
}

/// Unsaved Changes confirmation dialog (`Cancel` | `Discard` | `Save & continue`).
pub fn build_unsaved_changes_dialog(
    project_title: &str,
    catalog: &LocaleCatalog,
    on_save: Rc<dyn Fn()>,
    on_continue: Rc<dyn Fn()>,
) -> adw::Dialog {
    let fr = catalog.locale.starts_with("fr");
    let dialog = adw::Dialog::new();
    let title = catalog.t_or(
        "dialogs.unsavedChanges.title",
        if fr {
            "Modifications non enregistrées"
        } else {
            "Unsaved changes"
        },
    );
    dialog.set_title(&title);
    dialog.set_content_width(460);

    let root = gtk4::Box::new(gtk4::Orientation::Vertical, 14);
    root.add_css_class("openscreen-modal-card");
    root.set_margin_top(20);
    root.set_margin_bottom(20);
    root.set_margin_start(22);
    root.set_margin_end(22);
    attach_escape_close(&root, &dialog);

    let hdr = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let title_lbl = gtk4::Label::new(Some(&title));
    title_lbl.add_css_class("title-3");
    title_lbl.set_hexpand(true);
    title_lbl.set_xalign(0.0);
    let close_b = gtk4::Button::new();
    close_b.add_css_class("flat");
    close_b.set_tooltip_text(Some(&catalog.t_or("common.actions.close", "Close")));
    close_b.set_child(Some(&lucide_image(
        VectorIcon::Close,
        15,
        "#8b95a3",
        "window-close-symbolic",
    )));
    {
        let d_ref = dialog.clone();
        close_b.connect_clicked(move |_| {
            d_ref.close();
        });
    }
    hdr.append(&title_lbl);
    hdr.append(&close_b);
    root.append(&hdr);

    let display_title = if project_title.trim().is_empty() {
        "Untitled Project"
    } else {
        project_title.trim()
    };
    let msg_lbl = gtk4::Label::new(Some(&if fr {
        format!(
            "Vous avez des modifications non enregistrées dans « {display_title} ». Enregistrer avant de continuer ?"
        )
    } else {
        format!(
            "You have unsaved changes in “{display_title}”. Save before continuing?"
        )
    }));
    msg_lbl.add_css_class("openscreen-muted");
    msg_lbl.set_wrap(true);
    msg_lbl.set_xalign(0.0);
    root.append(&msg_lbl);

    let actions = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    actions.set_margin_top(6);

    let cancel_btn = gtk4::Button::with_label(&catalog.t_or("common.actions.cancel", "Cancel"));
    cancel_btn.add_css_class("openscreen-seg-btn");

    let spacer = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);

    let discard_btn = gtk4::Button::with_label(if fr { "Ignorer" } else { "Discard" });
    discard_btn.add_css_class("openscreen-danger-btn");

    let save_btn = gtk4::Button::with_label(if fr {
        "Enregistrer et continuer"
    } else {
        "Save & continue"
    });
    save_btn.add_css_class("openscreen-export-btn");

    {
        let d_ref = dialog.clone();
        cancel_btn.connect_clicked(move |_| {
            d_ref.close();
        });
    }
    {
        let d_ref = dialog.clone();
        let cont = Rc::clone(&on_continue);
        discard_btn.connect_clicked(move |_| {
            d_ref.close();
            cont();
        });
    }
    {
        let d_ref = dialog.clone();
        let save_cb = Rc::clone(&on_save);
        let cont = Rc::clone(&on_continue);
        save_btn.connect_clicked(move |_| {
            save_cb();
            d_ref.close();
            cont();
        });
    }

    actions.append(&cancel_btn);
    actions.append(&spacer);
    actions.append(&discard_btn);
    actions.append(&save_btn);
    root.append(&actions);

    crate::theme::apply_interactive_cursors(&root);
    dialog.set_child(Some(&root));
    dialog
}

/// New Project modal with project title input + Create / Import media / Screen recording actions.
pub fn build_new_project_dialog(
    catalog: &LocaleCatalog,
    on_create: Rc<dyn Fn(String, NewProjectStartMode)>,
) -> adw::Dialog {
    let fr = catalog.locale.starts_with("fr");
    let dialog = adw::Dialog::new();
    let title = catalog.t_or(
        "editor.newProjectDialog.title",
        if fr { "Nouveau projet" } else { "New project" },
    );
    dialog.set_title(&title);
    dialog.set_content_width(480);

    let root = gtk4::Box::new(gtk4::Orientation::Vertical, 14);
    root.add_css_class("openscreen-modal-card");
    root.set_margin_top(20);
    root.set_margin_bottom(20);
    root.set_margin_start(22);
    root.set_margin_end(22);
    attach_escape_close(&root, &dialog);

    let hdr = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    hdr.append(&lucide_image(
        VectorIcon::FolderPlus,
        18,
        "#10b981",
        "folder-new-symbolic",
    ));
    let title_lbl = gtk4::Label::new(Some(&title));
    title_lbl.add_css_class("title-3");
    title_lbl.set_hexpand(true);
    title_lbl.set_xalign(0.0);
    let close_b = gtk4::Button::new();
    close_b.add_css_class("flat");
    close_b.set_tooltip_text(Some(&catalog.t_or("common.actions.close", "Close")));
    close_b.set_child(Some(&lucide_image(
        VectorIcon::Close,
        15,
        "#8b95a3",
        "window-close-symbolic",
    )));
    {
        let d_ref = dialog.clone();
        close_b.connect_clicked(move |_| {
            d_ref.close();
        });
    }
    hdr.append(&title_lbl);
    hdr.append(&close_b);
    root.append(&hdr);

    let name_lbl = gtk4::Label::new(Some(if fr {
        "Nom du projet"
    } else {
        "Project name"
    }));
    name_lbl.add_css_class("heading");
    name_lbl.set_xalign(0.0);
    root.append(&name_lbl);

    let default_title = catalog.t_or("editor.newProjectDialog.defaultTitle", "Untitled Project");
    let name_entry = gtk4::Entry::new();
    name_entry.set_placeholder_text(Some(&default_title));
    name_entry.set_hexpand(true);
    root.append(&name_entry);

    let start_lbl = gtk4::Label::new(Some(if fr {
        "Commencer par"
    } else {
        "Start with"
    }));
    start_lbl.add_css_class("caption");
    start_lbl.add_css_class("openscreen-muted");
    start_lbl.set_xalign(0.0);
    root.append(&start_lbl);

    let cards_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
    cards_row.set_homogeneous(true);

    let make_start_card = |icon: VectorIcon, heading: &str, subtitle: &str| {
        let btn = gtk4::Button::new();
        btn.add_css_class("openscreen-seg-btn");
        btn.set_height_request(72);
        let vb = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        vb.set_valign(gtk4::Align::Center);
        vb.set_halign(gtk4::Align::Center);
        let top = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        top.set_halign(gtk4::Align::Center);
        top.append(&lucide_image(icon, 16, "#10b981", "video-x-generic-symbolic"));
        let h = gtk4::Label::new(Some(heading));
        h.add_css_class("heading");
        top.append(&h);
        let s = gtk4::Label::new(Some(subtitle));
        s.add_css_class("caption");
        s.add_css_class("openscreen-muted");
        vb.append(&top);
        vb.append(&s);
        btn.set_child(Some(&vb));
        btn
    };

    let import_card = make_start_card(
        VectorIcon::Film,
        &catalog.t_or("editor.mediaStage.importMedia", "Import media"),
        if fr {
            "Partir d'une vidéo"
        } else {
            "Start from video or audio"
        },
    );
    let record_card = make_start_card(
        VectorIcon::Camera,
        if fr {
            "Enregistrer l'écran"
        } else {
            "Screen recording"
        },
        if fr {
            "Capturer écran ou fenêtre"
        } else {
            "Capture display or window"
        },
    );
    cards_row.append(&import_card);
    cards_row.append(&record_card);
    root.append(&cards_row);

    let footer = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    footer.set_halign(gtk4::Align::End);
    footer.set_margin_top(6);
    let cancel_btn = gtk4::Button::with_label(&catalog.t_or("common.actions.cancel", "Cancel"));
    cancel_btn.add_css_class("openscreen-seg-btn");
    let create_btn = gtk4::Button::with_label(if fr {
        "Créer le projet"
    } else {
        "Create project"
    });
    create_btn.add_css_class("openscreen-export-btn");

    let trigger_create = {
        let entry_ref = name_entry.clone();
        let def = default_title.clone();
        let dlg_ref = dialog.clone();
        let cb = Rc::clone(&on_create);
        Rc::new(move |mode: NewProjectStartMode| {
            let raw = entry_ref.text().trim().to_string();
            let chosen = if raw.is_empty() { def.clone() } else { raw };
            dlg_ref.close();
            cb(chosen, mode);
        })
    };

    {
        let trig = Rc::clone(&trigger_create);
        name_entry.connect_activate(move |_| trig(NewProjectStartMode::Empty));
    }
    {
        let trig = Rc::clone(&trigger_create);
        create_btn.connect_clicked(move |_| trig(NewProjectStartMode::Empty));
    }
    {
        let trig = Rc::clone(&trigger_create);
        import_card.connect_clicked(move |_| trig(NewProjectStartMode::ImportMedia));
    }
    {
        let trig = Rc::clone(&trigger_create);
        record_card.connect_clicked(move |_| trig(NewProjectStartMode::ScreenRecording));
    }
    {
        let d_ref = dialog.clone();
        cancel_btn.connect_clicked(move |_| {
            d_ref.close();
        });
    }

    footer.append(&cancel_btn);
    footer.append(&create_btn);
    root.append(&footer);

    crate::theme::apply_interactive_cursors(&root);
    dialog.set_child(Some(&root));
    dialog
}

/// Dependencies for the Open Project modal.
pub struct OpenProjectDialogDeps {
    pub projects_root: PathBuf,
    pub recordings_dir: PathBuf,
    pub config_dir: PathBuf,
    pub open_project_path: Rc<RefCell<Option<PathBuf>>>,
    pub doc: Rc<RefCell<AxcutDocument>>,
    pub on_open_path: Rc<dyn Fn(PathBuf)>,
}

/// Full Open Project modal with project list, live search filter, inline delete with
/// confirmation (+ optional owned recordings trash), and native Browse files button.
pub fn build_open_project_dialog(
    deps: OpenProjectDialogDeps,
    catalog: &LocaleCatalog,
) -> adw::Dialog {
    let fr = catalog.locale.starts_with("fr");
    let dialog = adw::Dialog::new();
    let title = catalog.t_or("dialogs.fileDialogs.openProject", "Open project");
    dialog.set_title(&title);
    dialog.set_content_width(600);
    dialog.set_content_height(560);

    let root = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
    root.add_css_class("openscreen-modal-card");
    root.set_margin_top(18);
    root.set_margin_bottom(18);
    root.set_margin_start(20);
    root.set_margin_end(20);
    attach_escape_close(&root, &dialog);

    // Header
    let hdr = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    hdr.append(&lucide_image(
        VectorIcon::FolderOpen,
        18,
        "#10b981",
        "folder-open-symbolic",
    ));
    let title_lbl = gtk4::Label::new(Some(&title));
    title_lbl.add_css_class("title-3");
    title_lbl.set_hexpand(true);
    title_lbl.set_xalign(0.0);
    let close_b = gtk4::Button::new();
    close_b.add_css_class("flat");
    close_b.set_tooltip_text(Some(&catalog.t_or("common.actions.close", "Close")));
    close_b.set_child(Some(&lucide_image(
        VectorIcon::Close,
        15,
        "#8b95a3",
        "window-close-symbolic",
    )));
    {
        let d_ref = dialog.clone();
        close_b.connect_clicked(move |_| {
            d_ref.close();
        });
    }
    hdr.append(&title_lbl);
    hdr.append(&close_b);
    root.append(&hdr);

    // Search filter
    let search_entry = gtk4::SearchEntry::new();
    search_entry.set_placeholder_text(Some(if fr {
        "Filtrer les projets par nom…"
    } else {
        "Filter projects by name…"
    }));
    search_entry.set_hexpand(true);
    root.append(&search_entry);

    let status_lbl = gtk4::Label::new(None);
    status_lbl.add_css_class("caption");
    status_lbl.add_css_class("openscreen-muted");
    status_lbl.set_xalign(0.0);
    status_lbl.set_visible(false);

    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_vexpand(true);
    scroll.set_min_content_height(0);
    scroll.set_hscrollbar_policy(gtk4::PolicyType::Never);
    let list_box = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    scroll.set_child(Some(&list_box));
    root.append(&scroll);
    root.append(&status_lbl);

    let entries_state: Rc<RefCell<Vec<OpenProjectEntry>>> = Rc::new(RefCell::new(
        collect_open_project_entries(
            &deps.projects_root,
            &deps.recordings_dir,
            deps.open_project_path.borrow().as_deref(),
            Some(&deps.doc.borrow()),
        ),
    ));
    let query_state: Rc<RefCell<String>> = Rc::new(RefCell::new(String::new()));
    let confirm_delete_path: Rc<RefCell<Option<PathBuf>>> = Rc::new(RefCell::new(None));

    let rebuild_slot: RebuildSlot = Rc::new(RefCell::new(None));
    let rebuild: Rc<dyn Fn()> = {
        let lb = list_box.clone();
        let st_lbl = status_lbl.clone();
        let entries_ref = Rc::clone(&entries_state);
        let q_ref = Rc::clone(&query_state);
        let conf_ref = Rc::clone(&confirm_delete_path);
        let projects_root = deps.projects_root.clone();
        let recordings_dir = deps.recordings_dir.clone();
        let config_dir = deps.config_dir.clone();
        let open_path_ref = Rc::clone(&deps.open_project_path);
        let doc_ref = Rc::clone(&deps.doc);
        let on_open = Rc::clone(&deps.on_open_path);
        let dlg_ref = dialog.clone();
        let self_slot = Rc::clone(&rebuild_slot);
        let open_txt = catalog.t_or("common.actions.open", "Open");
        let cancel_txt = catalog.t_or("common.actions.cancel", "Cancel");

        Rc::new(move || {
            while let Some(ch) = lb.first_child() {
                lb.remove(&ch);
            }
            let all = entries_ref.borrow();
            let q = q_ref.borrow().clone();
            let filtered: Vec<OpenProjectEntry> =
                filter_project_entries(&all, &q).into_iter().cloned().collect();
            drop(all);

            if filtered.is_empty() {
                let empty = gtk4::Label::new(Some(if fr {
                    "Aucun projet trouvé. Utilisez « Parcourir… » pour ouvrir un fichier .openscreen."
                } else {
                    "No saved projects found. Use “Browse files…” to open a .openscreen project."
                }));
                empty.add_css_class("openscreen-muted");
                empty.set_wrap(true);
                empty.set_margin_top(24);
                lb.append(&empty);
                return;
            }

            let cur_confirm = conf_ref.borrow().clone();
            for entry in filtered {
                let card = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
                card.add_css_class("openscreen-card");

                let top = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
                let info = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
                info.set_hexpand(true);

                let title_l = gtk4::Label::new(Some(&entry.title));
                title_l.add_css_class("heading");
                title_l.set_xalign(0.0);
                title_l.set_ellipsize(gtk4::pango::EllipsizeMode::End);

                let meta = if entry.is_currently_open {
                    format!(
                        "{} · {}",
                        format_bytes_human(entry.size_bytes),
                        if fr {
                            "Ouvert actuellement"
                        } else {
                            "Currently open"
                        }
                    )
                } else {
                    format!(
                        "{} · {}",
                        format_bytes_human(entry.size_bytes),
                        entry.path.display()
                    )
                };
                let meta_l = gtk4::Label::new(Some(&meta));
                meta_l.add_css_class("caption");
                meta_l.add_css_class("openscreen-muted");
                meta_l.set_xalign(0.0);
                meta_l.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);

                info.append(&title_l);
                info.append(&meta_l);
                top.append(&info);

                let open_b = gtk4::Button::with_label(&open_txt);
                open_b.add_css_class("openscreen-seg-btn");
                {
                    let p = entry.path.clone();
                    let cb = Rc::clone(&on_open);
                    let d = dlg_ref.clone();
                    open_b.connect_clicked(move |_| {
                        d.close();
                        cb(p.clone());
                    });
                }
                top.append(&open_b);

                let del_b = gtk4::Button::new();
                del_b.add_css_class("openscreen-danger-btn");
                del_b.set_sensitive(!entry.is_currently_open);
                del_b.set_tooltip_text(Some(if entry.is_currently_open {
                    if fr {
                        "Impossible de supprimer le projet ouvert"
                    } else {
                        "Cannot delete the currently open project"
                    }
                } else if fr {
                    "Supprimer le projet"
                } else {
                    "Delete project"
                }));
                del_b.set_child(Some(&lucide_image(
                    VectorIcon::Trash2,
                    14,
                    "#ef4444",
                    "user-trash-symbolic",
                )));
                {
                    let p = entry.path.clone();
                    let cf = Rc::clone(&conf_ref);
                    let slot = Rc::clone(&self_slot);
                    del_b.connect_clicked(move |_| {
                        let toggle_off = cf.borrow().as_ref() == Some(&p);
                        *cf.borrow_mut() = if toggle_off { None } else { Some(p.clone()) };
                        if let Some(f) = slot.borrow().clone() {
                            f();
                        }
                    });
                }
                top.append(&del_b);
                card.append(&top);

                // Inline delete confirmation box when requested for this project
                if cur_confirm.as_ref() == Some(&entry.path) && !entry.is_currently_open {
                    let confirm_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
                    confirm_box.set_margin_top(4);
                    let warn_lbl = gtk4::Label::new(Some(&if fr {
                        format!("Déplacer « {} » vers la corbeille ?", entry.title)
                    } else {
                        format!("Move “{}” to Trash?", entry.title)
                    }));
                    warn_lbl.add_css_class("caption");
                    warn_lbl.set_xalign(0.0);
                    confirm_box.append(&warn_lbl);

                    let del_recs_chk = if !entry.owned_recordings.is_empty() {
                        let chk = gtk4::CheckButton::with_label(&if fr {
                            format!(
                                "Supprimer aussi ses enregistrements exclusifs ({})",
                                format_bytes_human(entry.owned_recordings_bytes)
                            )
                        } else {
                            format!(
                                "Also move its exclusive recordings to Trash ({})",
                                format_bytes_human(entry.owned_recordings_bytes)
                            )
                        });
                        chk.set_active(false);
                        confirm_box.append(&chk);
                        Some(chk)
                    } else {
                        None
                    };

                    if entry.shared_recordings_count > 0 {
                        let shared_l = gtk4::Label::new(Some(&if fr {
                            format!(
                                "{} enregistrement(s) partagé(s) avec d'autres projets seront conservés.",
                                entry.shared_recordings_count
                            )
                        } else {
                            format!(
                                "{} recording(s) shared with other projects will be kept.",
                                entry.shared_recordings_count
                            )
                        }));
                        shared_l.add_css_class("caption");
                        shared_l.add_css_class("openscreen-muted");
                        shared_l.set_xalign(0.0);
                        confirm_box.append(&shared_l);
                    }

                    let c_btns = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
                    let c_cancel = gtk4::Button::with_label(&cancel_txt);
                    c_cancel.add_css_class("openscreen-seg-btn");
                    {
                        let cf = Rc::clone(&conf_ref);
                        let slot = Rc::clone(&self_slot);
                        c_cancel.connect_clicked(move |_| {
                            *cf.borrow_mut() = None;
                            if let Some(f) = slot.borrow().clone() {
                                f();
                            }
                        });
                    }
                    let c_confirm = gtk4::Button::with_label(if fr {
                        "Confirmer la suppression"
                    } else {
                        "Delete project"
                    });
                    c_confirm.add_css_class("openscreen-danger-btn");
                    {
                        let target_path = entry.path.clone();
                        let target_title = entry.title.clone();
                        let target_id = entry.project_id.clone();
                        let owned = entry.owned_recordings.clone();
                        let chk_opt = del_recs_chk;
                        let cf = Rc::clone(&conf_ref);
                        let entries_c = Rc::clone(&entries_ref);
                        let pr = projects_root.clone();
                        let rd = recordings_dir.clone();
                        let cfg = config_dir.clone();
                        let op = Rc::clone(&open_path_ref);
                        let dc = Rc::clone(&doc_ref);
                        let sl = st_lbl.clone();
                        let slot = Rc::clone(&self_slot);
                        c_confirm.connect_clicked(move |_| {
                            match move_to_trash(&target_path) {
                                Ok(()) => {
                                    if let Some(ref pid) = target_id {
                                        delete_project_chat_file(&cfg, pid);
                                    }
                                    if chk_opt.as_ref().is_some_and(|c| c.is_active()) {
                                        for rec in &owned {
                                            let _ = move_to_trash(rec);
                                        }
                                    }
                                    sl.set_text(&if fr {
                                        format!("Projet « {target_title} » déplacé vers la corbeille.")
                                    } else {
                                        format!("Moved project “{target_title}” to Trash.")
                                    });
                                    sl.set_visible(true);
                                }
                                Err(err) => {
                                    sl.set_text(&format!("Delete failed: {err}"));
                                    sl.set_visible(true);
                                }
                            }
                            *cf.borrow_mut() = None;
                            *entries_c.borrow_mut() = collect_open_project_entries(
                                &pr,
                                &rd,
                                op.borrow().as_deref(),
                                Some(&dc.borrow()),
                            );
                            if let Some(f) = slot.borrow().clone() {
                                f();
                            }
                        });
                    }
                    c_btns.append(&c_cancel);
                    c_btns.append(&c_confirm);
                    confirm_box.append(&c_btns);
                    card.append(&confirm_box);
                }

                lb.append(&card);
            }
            crate::theme::apply_interactive_cursors(&lb);
        })
    };
    *rebuild_slot.borrow_mut() = Some(Rc::clone(&rebuild));
    rebuild();

    // Wire SearchEntry live filter
    {
        let q_ref = Rc::clone(&query_state);
        let rb = Rc::clone(&rebuild);
        search_entry.connect_search_changed(move |se| {
            *q_ref.borrow_mut() = se.text().to_string();
            rb();
        });
    }

    // Footer: [Browse files…] ... [Cancel]
    let footer = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let browse_btn = gtk4::Button::with_label(&catalog.t_or(
        "editor.openProjectDialog.browseFiles",
        "Browse files…",
    ));
    browse_btn.add_css_class("openscreen-seg-btn");
    {
        let on_open = Rc::clone(&deps.on_open_path);
        let d_ref = dialog.clone();
        let browse_title = title.clone();
        browse_btn.connect_clicked(move |btn| {
            let filter = gtk4::FileFilter::new();
            filter.set_name(Some("OpenScreen Projects"));
            filter.add_pattern("*.openscreen");
            filter.add_pattern("*.axcut");
            let chooser = gtk4::FileDialog::builder()
                .title(&browse_title)
                .default_filter(&filter)
                .build();
            let parent = btn.root().and_then(|r| r.downcast::<gtk4::Window>().ok());
            let cb = Rc::clone(&on_open);
            let dlg = d_ref.clone();
            chooser.open(parent.as_ref(), gtk4::gio::Cancellable::NONE, move |res| {
                if let Some(path) = res.ok().and_then(|f| f.path()) {
                    dlg.close();
                    cb(path);
                }
            });
        });
    }

    let spacer = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    let cancel_btn = gtk4::Button::with_label(&catalog.t_or("common.actions.cancel", "Cancel"));
    cancel_btn.add_css_class("openscreen-seg-btn");
    {
        let d_ref = dialog.clone();
        cancel_btn.connect_clicked(move |_| {
            d_ref.close();
        });
    }

    footer.append(&browse_btn);
    footer.append(&spacer);
    footer.append(&cancel_btn);
    root.append(&footer);

    crate::theme::apply_interactive_cursors(&root);
    dialog.set_child(Some(&root));
    dialog
}

#[cfg(test)]
mod tests {
    use super::*;
    use openscreen_core::document::create_empty_document;
    use openscreen_core::store::next_unique_id;

    #[test]
    fn open_projects_collect_deduplicates_and_filters() {
        let root = std::env::temp_dir().join(format!("os_proj_dlg_{}", next_unique_id("pd")));
        let rec_dir = root.join("recordings");
        std::fs::create_dir_all(&rec_dir).unwrap();

        let doc_a = create_empty_document("pa", "Product Launch Demo", "2026-01-01T00:00:00Z");
        let doc_b = create_empty_document("pb", "Onboarding Walkthrough", "2026-01-01T00:00:00Z");
        let path_a = root.join("pa.openscreen");
        let path_b = rec_dir.join("pb.openscreen");
        std::fs::write(&path_a, serde_json::to_string_pretty(&doc_a).unwrap()).unwrap();
        std::fs::write(&path_b, serde_json::to_string_pretty(&doc_b).unwrap()).unwrap();

        let entries = collect_open_project_entries(&root, &rec_dir, Some(&path_a), Some(&doc_a));
        assert_eq!(entries.len(), 2);
        assert!(entries.iter().any(|e| e.title == "Product Launch Demo" && e.is_currently_open));
        assert!(entries.iter().any(|e| e.title == "Onboarding Walkthrough" && !e.is_currently_open));

        let filtered = filter_project_entries(&entries, "launch");
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].title, "Product Launch Demo");

        let _ = std::fs::remove_dir_all(&root);
    }
}
