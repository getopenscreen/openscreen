//! v2.5.0 Top HeaderBar (`adw::HeaderBar`) featuring:
//! - Left: AI Chat sidebar toggle, OpenScreen brand emblem + Wordmark dropdown menu
//!   (New/Open Project, Recordings Manager, Save, Keyboard Shortcuts, AI Settings, Theme,
//!   18 Locales, Save Diagnostics ZIP, About), Project title + Saved/Unsaved indicator dot
//! - Center: Segmented `[Media | Edit | Record]` pill
//! - Right: Undo, Redo, Style Presets CRUD popover (`StylePresetStore`), Mint `Export` button.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::AdwDialogExt;
use openscreen_app::lucide_data::VectorIcon;
use openscreen_app::presets_store::{StylePresetAppearance, StylePresetStore};

use crate::i18n::{apply_gtk_locale_direction, locale_display_name, LocaleCatalog, SUPPORTED_LOCALES};
use crate::icons::{brand_logo_image, lucide_image};
use crate::theme::{apply_adwaita_theme, ThemeMode};
use crate::ui_state::EditorMode;

pub struct HeaderBarCallbacks {
    pub on_mode_change: Rc<dyn Fn(EditorMode)>,
    pub on_theme_toggle: Rc<dyn Fn(ThemeMode)>,
    pub on_locale_change: Rc<dyn Fn(String)>,
    pub on_toggle_chat: Rc<dyn Fn(bool)>,
    pub on_new_project: Rc<dyn Fn()>,
    pub on_open_project: Rc<dyn Fn()>,
    pub on_open_recordings: Rc<dyn Fn()>,
    pub on_save: Rc<dyn Fn()>,
    pub on_save_diagnostics: Rc<dyn Fn()>,
    pub on_undo: Rc<dyn Fn()>,
    pub on_redo: Rc<dyn Fn()>,
    pub on_export: Rc<dyn Fn()>,
    pub on_open_preferences: Rc<dyn Fn()>,
    pub on_open_shortcuts: Rc<dyn Fn()>,
    pub on_apply_preset: Rc<dyn Fn(StylePresetAppearance)>,
    pub get_current_style: Rc<dyn Fn() -> StylePresetAppearance>,
}

pub struct HeaderBarWidget {
    pub bar: adw::HeaderBar,
    pub mode_media_btn: gtk4::ToggleButton,
    pub mode_edit_btn: gtk4::ToggleButton,
    pub mode_rec_btn: gtk4::ToggleButton,
    pub chat_toggle_btn: gtk4::ToggleButton,
    pub wordmark_btn: gtk4::MenuButton,
    pub presets_btn: gtk4::MenuButton,
    pub undo_btn: gtk4::Button,
    pub redo_btn: gtk4::Button,
    pub theme_btn: gtk4::Button,
    pub locale_dropdown: gtk4::DropDown,
    pub title_label: gtk4::Label,
    pub dirty_badge: gtk4::Box,
    pub export_btn: gtk4::Button,
    pub prefs_btn: gtk4::Button,
    pub preset_store: Rc<RefCell<StylePresetStore>>,
}

impl HeaderBarWidget {
    pub fn new(
        title: &str,
        initial_theme: ThemeMode,
        initial_locale: &LocaleCatalog,
        config_dir: PathBuf,
        callbacks: HeaderBarCallbacks,
    ) -> Self {
        let bar = adw::HeaderBar::new();
        bar.add_css_class("openscreen-header");
        bar.set_decoration_layout(Some(":minimize,maximize,close"));

        // Left: Chat sidebar toggle
        let chat_toggle_btn = gtk4::ToggleButton::new();
        chat_toggle_btn.add_css_class("flat");
        chat_toggle_btn.set_child(Some(&lucide_image(
            VectorIcon::PanelLeft,
            16,
            "#8b95a3",
            "sidebar-show-symbolic",
        )));
        chat_toggle_btn.set_active(false);
        chat_toggle_btn.set_tooltip_text(Some(&initial_locale.t("editor.topbar.toggleChatPanel")));
        {
            let cb = Rc::clone(&callbacks.on_toggle_chat);
            chat_toggle_btn.connect_toggled(move |btn| cb(btn.is_active()));
        }
        bar.pack_start(&chat_toggle_btn);

        let sep_l1 = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        sep_l1.add_css_class("openscreen-header-sep");
        sep_l1.set_valign(gtk4::Align::Center);
        bar.pack_start(&sep_l1);

        // OpenScreen Logo + Wordmark Dropdown Menu (03_wordmark_menu.png parity)
        let wordmark_btn = gtk4::MenuButton::new();
        wordmark_btn.add_css_class("flat");
        let wm_inner = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        wm_inner.append(&brand_logo_image(20));
        let wm_lbl = gtk4::Label::new(Some("OpenScreen"));
        wm_lbl.add_css_class("heading");
        wm_inner.append(&wm_lbl);
        wm_inner.append(&lucide_image(
            VectorIcon::ChevronDown,
            14,
            "#8b95a3",
            "pan-down-symbolic",
        ));
        wordmark_btn.set_child(Some(&wm_inner));

        let wordmark_popover = gtk4::Popover::new();
        let wm_menu = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        wm_menu.set_margin_top(6);
        wm_menu.set_margin_bottom(6);
        wm_menu.set_margin_start(6);
        wm_menu.set_margin_end(6);
        wm_menu.set_width_request(230);

        let add_menu_item =
            |menu: &gtk4::Box, pop: &gtk4::Popover, icon: VectorIcon, label: &str, cb: Rc<dyn Fn()>| {
                let btn = gtk4::Button::new();
                btn.add_css_class("flat");
                let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
                row.append(&lucide_image(icon, 15, "#8b95a3", "document-open-symbolic"));
                let l = gtk4::Label::new(Some(label));
                l.set_xalign(0.0);
                l.set_hexpand(true);
                row.append(&l);
                btn.set_child(Some(&row));
                let p = pop.clone();
                btn.connect_clicked(move |_| {
                    p.popdown();
                    cb();
                });
                menu.append(&btn);
            };

        add_menu_item(
            &wm_menu,
            &wordmark_popover,
            VectorIcon::FolderPlus,
            "New project",
            Rc::clone(&callbacks.on_new_project),
        );
        add_menu_item(
            &wm_menu,
            &wordmark_popover,
            VectorIcon::FolderOpen,
            "Open project",
            Rc::clone(&callbacks.on_open_project),
        );
        add_menu_item(
            &wm_menu,
            &wordmark_popover,
            VectorIcon::HardDrive,
            "Manage recordings",
            Rc::clone(&callbacks.on_open_recordings),
        );
        add_menu_item(
            &wm_menu,
            &wordmark_popover,
            VectorIcon::Save,
            "Save project",
            Rc::clone(&callbacks.on_save),
        );
        wm_menu.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
        add_menu_item(
            &wm_menu,
            &wordmark_popover,
            VectorIcon::Keyboard,
            "Keyboard Shortcuts",
            Rc::clone(&callbacks.on_open_shortcuts),
        );
        add_menu_item(
            &wm_menu,
            &wordmark_popover,
            VectorIcon::Sparkles,
            "AI settings",
            Rc::clone(&callbacks.on_open_preferences),
        );

        // Theme toggle & 18-locale selector inside Wordmark menu
        let theme_state = Rc::new(RefCell::new(initial_theme));
        let theme_btn = gtk4::Button::with_label(match initial_theme {
            ThemeMode::Dark => "Switch to Light Theme",
            ThemeMode::Light => "Switch to Dark Theme",
        });
        theme_btn.add_css_class("flat");
        {
            let st = Rc::clone(&theme_state);
            let cb = Rc::clone(&callbacks.on_theme_toggle);
            let pop = wordmark_popover.clone();
            theme_btn.connect_clicked(move |btn| {
                let next = {
                    let mut cur = st.borrow_mut();
                    *cur = match *cur {
                        ThemeMode::Dark => ThemeMode::Light,
                        ThemeMode::Light => ThemeMode::Dark,
                    };
                    *cur
                };
                btn.set_label(match next {
                    ThemeMode::Dark => "Switch to Light Theme",
                    ThemeMode::Light => "Switch to Dark Theme",
                });
                let _ = apply_adwaita_theme(next);
                cb(next);
                pop.popdown();
            });
        }
        wm_menu.append(&theme_btn);

        let locale_labels: Vec<&str> = SUPPORTED_LOCALES
            .iter()
            .map(|c| locale_display_name(c))
            .collect();
        let locale_dropdown = gtk4::DropDown::from_strings(&locale_labels);
        if let Some(pos) = SUPPORTED_LOCALES
            .iter()
            .position(|&c| c == initial_locale.locale)
        {
            locale_dropdown.set_selected(pos as u32);
        }
        {
            let cb = Rc::clone(&callbacks.on_locale_change);
            locale_dropdown.connect_selected_notify(move |dd| {
                let idx = dd.selected() as usize;
                if let Some(&code) = SUPPORTED_LOCALES.get(idx) {
                    let catalog = LocaleCatalog::load_default(code);
                    apply_gtk_locale_direction(&catalog);
                    cb(code.to_string());
                }
            });
        }
        let loc_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        loc_row.set_margin_start(6);
        loc_row.set_margin_end(6);
        loc_row.append(&lucide_image(
            VectorIcon::Languages,
            15,
            "#8b95a3",
            "preferences-desktop-locale-symbolic",
        ));
        locale_dropdown.set_hexpand(true);
        loc_row.append(&locale_dropdown);
        wm_menu.append(&loc_row);
        wm_menu.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
        add_menu_item(
            &wm_menu,
            &wordmark_popover,
            VectorIcon::RefreshCw,
            "Check for Updates",
            Rc::new(|| {}),
        );
        add_menu_item(
            &wm_menu,
            &wordmark_popover,
            VectorIcon::Info,
            concat!("About OpenScreen   ", env!("CARGO_PKG_VERSION")),
            {
                let anchor = wordmark_btn.downgrade();
                Rc::new(move || {
                    if let Some(widget) = anchor.upgrade() {
                        adw::AboutDialog::builder()
                            .application_name("OpenScreen")
                            .version(env!("CARGO_PKG_VERSION"))
                            .website("https://getopenscreen.com/")
                            .license_type(gtk4::License::MitX11)
                            .build()
                            .present(Some(&widget));
                    }
                })
            },
        );
        add_menu_item(
            &wm_menu,
            &wordmark_popover,
            VectorIcon::LifeBuoy,
            "Save Diagnostics",
            Rc::clone(&callbacks.on_save_diagnostics),
        );
        add_menu_item(
            &wm_menu,
            &wordmark_popover,
            VectorIcon::Star,
            "Star on GitHub",
            Rc::new(|| {}),
        );

        wordmark_popover.set_child(Some(&wm_menu));
        wordmark_btn.set_popover(Some(&wordmark_popover));
        bar.pack_start(&wordmark_btn);

        let sep_l2 = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        sep_l2.add_css_class("openscreen-header-sep");
        sep_l2.set_valign(gtk4::Align::Center);
        bar.pack_start(&sep_l2);

        // Project title + crisp 7x7 Saved dot matching 02_editor_dark.png
        let title_label = gtk4::Label::new(Some(title));
        title_label.set_margin_start(4);
        let dirty_badge = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        dirty_badge.add_css_class("openscreen-saved-dot");
        dirty_badge.set_size_request(7, 7);
        dirty_badge.set_valign(gtk4::Align::Center);
        dirty_badge.set_halign(gtk4::Align::Center);
        dirty_badge.set_tooltip_text(Some(&initial_locale.t("editor.topbar.saved")));
        bar.pack_start(&title_label);
        bar.pack_start(&dirty_badge);

        // Center: Segmented [Media | Edit | Record] pill
        let mode_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
        mode_box.set_homogeneous(true);
        mode_box.add_css_class("openscreen-mode-pill");
        let mode_media_btn =
            gtk4::ToggleButton::with_label(&initial_locale.t("editor.topbar.modes.media"));
        let mode_edit_btn =
            gtk4::ToggleButton::with_label(&initial_locale.t("editor.topbar.modes.edit"));
        let mode_rec_btn =
            gtk4::ToggleButton::with_label(&initial_locale.t("editor.topbar.modes.rec"));
        mode_edit_btn.set_group(Some(&mode_media_btn));
        mode_rec_btn.set_group(Some(&mode_media_btn));
        mode_edit_btn.set_active(true);

        {
            let cb = Rc::clone(&callbacks.on_mode_change);
            mode_media_btn.connect_toggled(move |b| {
                if b.is_active() {
                    cb(EditorMode::Media);
                }
            });
        }
        {
            let cb = Rc::clone(&callbacks.on_mode_change);
            mode_edit_btn.connect_toggled(move |b| {
                if b.is_active() {
                    cb(EditorMode::Edit);
                }
            });
        }
        {
            let cb = Rc::clone(&callbacks.on_mode_change);
            mode_rec_btn.connect_toggled(move |b| {
                if b.is_active() {
                    cb(EditorMode::Rec);
                }
            });
        }

        mode_box.append(&mode_media_btn);
        mode_box.append(&mode_edit_btn);
        mode_box.append(&mode_rec_btn);
        bar.set_title_widget(Some(&mode_box));

        // Right side (packed from right to left): Export, Presets, Settings, Redo, Undo
        let export_btn = gtk4::Button::new();
        export_btn.add_css_class("openscreen-export-btn");
        export_btn.set_valign(gtk4::Align::Center);
        export_btn.set_margin_end(20);
        let exp_inner = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        exp_inner.append(&lucide_image(
            VectorIcon::Download,
            15,
            "#0a0d12",
            "document-save-symbolic",
        ));
        let exp_lbl = gtk4::Label::new(Some(&initial_locale.t("editor.topbar.export")));
        exp_inner.append(&exp_lbl);
        export_btn.set_child(Some(&exp_inner));
        {
            let cb = Rc::clone(&callbacks.on_export);
            export_btn.connect_clicked(move |_| cb());
        }
        bar.pack_end(&export_btn);

        // Style Presets Popover (04_presets_menu.png — direct openscreen_app::presets_store::StylePresetStore CRUD)
        let preset_store = Rc::new(RefCell::new(StylePresetStore::new(&config_dir)));
        let presets_btn = gtk4::MenuButton::new();
        presets_btn.add_css_class("flat");
        let pres_inner = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        pres_inner.append(&lucide_image(
            VectorIcon::SwatchBook,
            15,
            "#8b95a3",
            "applications-graphics-symbolic",
        ));
        pres_inner.append(&gtk4::Label::new(Some("Presets")));
        presets_btn.set_child(Some(&pres_inner));

        let presets_popover = gtk4::Popover::new();
        let presets_root = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        presets_root.set_margin_top(10);
        presets_root.set_margin_bottom(10);
        presets_root.set_margin_start(10);
        presets_root.set_margin_end(10);
        presets_root.set_width_request(280);

        let presets_list = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        let new_preset_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let new_preset_entry = gtk4::Entry::new();
        new_preset_entry.set_placeholder_text(Some("New preset name…"));
        new_preset_entry.set_hexpand(true);
        let save_preset_btn = gtk4::Button::with_label("Save");
        save_preset_btn.add_css_class("suggested-action");
        new_preset_row.append(&new_preset_entry);
        new_preset_row.append(&save_preset_btn);

        let pres_hdr = gtk4::Label::new(Some("Style Presets"));
        pres_hdr.add_css_class("heading");
        pres_hdr.set_xalign(0.0);
        presets_root.append(&pres_hdr);
        presets_root.append(&presets_list);
        presets_root.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
        presets_root.append(&new_preset_row);
        presets_popover.set_child(Some(&presets_root));
        presets_btn.set_popover(Some(&presets_popover));

        let rebuild_presets_list: Rc<dyn Fn()> = {
            let store_ref = Rc::clone(&preset_store);
            let list_ref = presets_list.clone();
            let pop_ref = presets_popover.clone();
            let apply_cb = Rc::clone(&callbacks.on_apply_preset);
            Rc::new(move || {
                while let Some(ch) = list_ref.first_child() {
                    list_ref.remove(&ch);
                }
                let entries = store_ref.borrow().list();
                let default_id = store_ref.borrow().default_preset_id();
                for entry in entries {
                    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
                    let is_def = default_id.as_deref() == Some(entry.id.as_str());
                    let apply_btn = gtk4::Button::with_label(&if is_def {
                        format!("★ {}", entry.name)
                    } else {
                        entry.name.clone()
                    });
                    apply_btn.add_css_class("flat");
                    apply_btn.set_hexpand(true);
                    {
                        let style = entry.appearance.clone();
                        let cb = Rc::clone(&apply_cb);
                        let p = pop_ref.clone();
                        apply_btn.connect_clicked(move |_| {
                            cb(style.clone());
                            p.popdown();
                        });
                    }
                    row.append(&apply_btn);

                    let def_btn = gtk4::Button::from_icon_name("starred-symbolic");
                    def_btn.add_css_class("flat");
                    def_btn.set_tooltip_text(Some("Set as default preset"));
                    {
                        let st_ref = Rc::clone(&store_ref);
                        let eid = entry.id.clone();
                        def_btn.connect_clicked(move |_| {
                            let _ = st_ref.borrow().set_default_for_new(Some(&eid));
                        });
                    }
                    row.append(&def_btn);

                    if !entry.builtin {
                        let del_btn = gtk4::Button::from_icon_name("user-trash-symbolic");
                        del_btn.add_css_class("flat");
                        del_btn.set_tooltip_text(Some("Delete preset"));
                        {
                            let st_ref = Rc::clone(&store_ref);
                            let eid = entry.id.clone();
                            let row_ref = row.clone();
                            del_btn.connect_clicked(move |_| {
                                if st_ref.borrow().delete(&eid).is_ok() {
                                    row_ref.set_visible(false);
                                }
                            });
                        }
                        row.append(&del_btn);
                    }
                    list_ref.append(&row);
                }
            })
        };
        rebuild_presets_list();

        {
            let store_ref = Rc::clone(&preset_store);
            let entry_ref = new_preset_entry.clone();
            let get_style = Rc::clone(&callbacks.get_current_style);
            let rebuild_fn = Rc::clone(&rebuild_presets_list);
            save_preset_btn.connect_clicked(move |_| {
                let name = entry_ref.text().to_string();
                if name.trim().is_empty() {
                    return;
                }
                let style = get_style();
                if store_ref.borrow().create(&name, style).is_ok() {
                    entry_ref.set_text("");
                    rebuild_fn();
                }
            });
        }
        bar.pack_end(&presets_btn);

        let prefs_btn = gtk4::Button::new();
        prefs_btn.add_css_class("flat");
        prefs_btn.set_visible(false); // Accessed via Wordmark menu "AI settings" matching v2.5.0 TopBar
        prefs_btn.set_child(Some(&lucide_image(
            VectorIcon::Settings,
            16,
            "#8b95a3",
            "preferences-system-symbolic",
        )));
        prefs_btn.set_tooltip_text(Some(&initial_locale.t("editor.providerSettings.title")));
        {
            let cb = Rc::clone(&callbacks.on_open_preferences);
            prefs_btn.connect_clicked(move |_| cb());
        }
        bar.pack_end(&prefs_btn);

        let redo_btn = gtk4::Button::new();
        redo_btn.add_css_class("flat");
        redo_btn.set_child(Some(&lucide_image(
            VectorIcon::Redo2,
            16,
            "#8b95a3",
            "edit-redo-symbolic",
        )));
        redo_btn.set_tooltip_text(Some("Redo (Ctrl+Shift+Z)"));
        redo_btn.set_sensitive(false);
        {
            let cb = Rc::clone(&callbacks.on_redo);
            redo_btn.connect_clicked(move |_| cb());
        }
        bar.pack_end(&redo_btn);

        let undo_btn = gtk4::Button::new();
        undo_btn.add_css_class("flat");
        undo_btn.set_child(Some(&lucide_image(
            VectorIcon::Undo2,
            16,
            "#8b95a3",
            "edit-undo-symbolic",
        )));
        undo_btn.set_tooltip_text(Some("Undo (Ctrl+Z)"));
        undo_btn.set_sensitive(false);
        {
            let cb = Rc::clone(&callbacks.on_undo);
            undo_btn.connect_clicked(move |_| cb());
        }
        bar.pack_end(&undo_btn);

        Self {
            bar,
            mode_media_btn,
            mode_edit_btn,
            mode_rec_btn,
            chat_toggle_btn,
            wordmark_btn,
            presets_btn,
            undo_btn,
            redo_btn,
            theme_btn,
            locale_dropdown,
            title_label,
            dirty_badge,
            export_btn,
            prefs_btn,
            preset_store,
        }
    }

    pub fn set_undo_redo_state(&self, can_undo: bool, can_redo: bool) {
        self.undo_btn.set_sensitive(can_undo);
        self.redo_btn.set_sensitive(can_redo);
    }

    pub fn apply_locale(&self, catalog: &LocaleCatalog, dirty: bool) {
        self.mode_media_btn
            .set_label(&catalog.t("editor.topbar.modes.media"));
        self.mode_edit_btn
            .set_label(&catalog.t("editor.topbar.modes.edit"));
        self.mode_rec_btn
            .set_label(&catalog.t("editor.topbar.modes.rec"));
        self.dirty_badge.remove_css_class("openscreen-saved-dot");
        self.dirty_badge.remove_css_class("openscreen-saved-dot-warn");
        if dirty {
            self.dirty_badge.add_css_class("openscreen-saved-dot-warn");
            self.dirty_badge
                .set_tooltip_text(Some(&catalog.t("editor.topbar.unsaved")));
        } else {
            self.dirty_badge.add_css_class("openscreen-saved-dot");
            self.dirty_badge
                .set_tooltip_text(Some(&catalog.t("editor.topbar.saved")));
        }
    }
}
