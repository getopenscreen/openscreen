//! v2.5.0 Top HeaderBar (`adw::HeaderBar`) featuring:
//! - Left: AI Chat sidebar toggle, OpenScreen brand emblem + Wordmark dropdown menu
//!   (New/Open Project, Recordings Manager, Save, Settings…, Keyboard Shortcuts, Theme,
//!   18 Locales, Save Diagnostics ZIP, About), Click-to-rename Project title + Saved/Unsaved dot
//! - Center: Segmented `[Media | Edit | Record]` pill
//! - Right: Undo, Redo, Style Presets CRUD popover (`StylePresetStore`), Settings gear button (`Ctrl+,`), Mint `Export` button.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use gtk4::gdk;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::AdwDialogExt;
use openscreen_app::lucide_data::VectorIcon;
use openscreen_app::presets_store::{StylePresetAppearance, StylePresetStore};
use openscreen_app::updater::InstallChannel;

use crate::i18n::{
    apply_gtk_locale_direction, locale_display_name, LocaleCatalog, LocaleRegistry,
    SUPPORTED_LOCALES,
};
use crate::icons::{brand_logo_image, lucide_image};
use crate::theme::{apply_adwaita_theme, apply_interactive_cursors, ThemeMode};
use crate::ui_state::EditorMode;

type PresetRebuildSlot = Rc<RefCell<Option<Rc<dyn Fn()>>>>;
pub type LocaleMenuButtonRow = (&'static str, gtk4::Label, gtk4::Button);

pub struct HeaderBarCallbacks {
    pub on_mode_change: Rc<dyn Fn(EditorMode)>,
    pub on_theme_toggle: Rc<dyn Fn(ThemeMode)>,
    pub on_locale_change: Rc<dyn Fn(String)>,
    pub on_toggle_chat: Rc<dyn Fn(bool)>,
    pub on_rename_project: Rc<dyn Fn(String)>,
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
    pub lang_toggle_btn: gtk4::Button,
    pub lang_list_revealer: gtk4::Revealer,
    pub lang_buttons: Rc<Vec<LocaleMenuButtonRow>>,
    pub title_label: gtk4::Label,
    pub dirty_badge: gtk4::Box,
    pub export_btn: gtk4::Button,
    pub prefs_btn: gtk4::Button,
    pub preset_store: Rc<RefCell<StylePresetStore>>,
    pub presets_list: gtk4::Box,
    pub prepared_update: Rc<RefCell<Option<openscreen_app::updater::PreparedUpdate>>>,
    locale_reg: LocaleRegistry,
    theme_state: Rc<RefCell<ThemeMode>>,
    theme_label: gtk4::Label,
    theme_icon_box: gtk4::Box,
    lang_current_label: gtk4::Label,
    presets_btn_label: gtk4::Label,
    current_catalog: Rc<RefCell<LocaleCatalog>>,
}

impl HeaderBarWidget {
    pub fn new(
        title: &str,
        initial_theme: ThemeMode,
        initial_locale: &LocaleCatalog,
        config_dir: PathBuf,
        callbacks: HeaderBarCallbacks,
    ) -> Self {
        let locale_reg = LocaleRegistry::new();
        let current_catalog = Rc::new(RefCell::new(initial_locale.clone()));

        let bar = adw::HeaderBar::new();
        bar.set_show_back_button(false);
        bar.add_css_class("openscreen-header");
        // Respect the desktop's native `gtk-decoration-layout` (Ubuntu/GNOME right, left if configured, KDE).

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
        locale_reg.bind_tooltip(
            &chat_toggle_btn,
            "editor.topbar.toggleChatPanel",
            "Chat panel",
        );
        {
            let cb = Rc::clone(&callbacks.on_toggle_chat);
            chat_toggle_btn.connect_toggled(move |btn| cb(btn.is_active()));
        }
        bar.pack_start(&chat_toggle_btn);

        let sep_l1 = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        sep_l1.add_css_class("openscreen-header-sep");
        sep_l1.set_valign(gtk4::Align::Center);
        bar.pack_start(&sep_l1);

        // OpenScreen Logo + Wordmark Dropdown Menu
        let wordmark_btn = gtk4::MenuButton::new();
        wordmark_btn.add_css_class("flat");
        wordmark_btn.set_tooltip_text(Some(
            &initial_locale.t_or("editor.topbar.openScreenMenu", "OpenScreen menu"),
        ));
        locale_reg.bind_tooltip(
            &wordmark_btn,
            "editor.topbar.openScreenMenu",
            "OpenScreen menu",
        );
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
        wm_menu.set_width_request(248);

        let add_menu_item = |menu: &gtk4::Box,
                             pop: &gtk4::Popover,
                             icon: VectorIcon,
                             key: &'static str,
                             fallback: &'static str,
                             suffix: Option<&'static str>,
                             cb: Rc<dyn Fn()>| {
            let btn = gtk4::Button::new();
            btn.add_css_class("flat");
            let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
            row.append(&lucide_image(icon, 15, "#8b95a3", "document-open-symbolic"));
            let init_txt = initial_locale.t_or(key, fallback);
            let full_init = if let Some(s) = suffix {
                format!("{init_txt}   {s}")
            } else {
                init_txt
            };
            let l = gtk4::Label::new(Some(&full_init));
            l.set_xalign(0.0);
            l.set_hexpand(true);
            if let Some(s) = suffix {
                let lw = l.downgrade();
                locale_reg.bind_custom(move |cat| {
                    if let Some(lbl) = lw.upgrade() {
                        lbl.set_text(&format!("{}   {s}", cat.t_or(key, fallback)));
                    }
                });
            } else {
                locale_reg.bind_label(&l, key, fallback);
            }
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
            "editor.topbar.newProject",
            "New project",
            None,
            Rc::clone(&callbacks.on_new_project),
        );
        add_menu_item(
            &wm_menu,
            &wordmark_popover,
            VectorIcon::FolderOpen,
            "editor.topbar.openProject",
            "Open project",
            None,
            Rc::clone(&callbacks.on_open_project),
        );
        add_menu_item(
            &wm_menu,
            &wordmark_popover,
            VectorIcon::HardDrive,
            "editor.recordingsDialog.title",
            "Manage recordings",
            None,
            Rc::clone(&callbacks.on_open_recordings),
        );
        add_menu_item(
            &wm_menu,
            &wordmark_popover,
            VectorIcon::Save,
            "editor.topbar.saveProject",
            "Save project",
            None,
            Rc::clone(&callbacks.on_save),
        );
        wm_menu.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
        {
            let btn = gtk4::Button::new();
            btn.add_css_class("flat");
            let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
            row.append(&lucide_image(
                VectorIcon::Settings,
                15,
                "#8b95a3",
                "preferences-system-symbolic",
            ));
            fn settings_menu_item_label(cat: &LocaleCatalog) -> &'static str {
                if cat.locale.starts_with("fr") {
                    "Paramètres…   Ctrl+,"
                } else {
                    "Settings…   Ctrl+,"
                }
            }
            let l = gtk4::Label::new(Some(settings_menu_item_label(initial_locale)));
            l.set_xalign(0.0);
            l.set_hexpand(true);
            {
                let lw = l.downgrade();
                locale_reg.bind_custom(move |cat| {
                    if let Some(lbl) = lw.upgrade() {
                        lbl.set_text(settings_menu_item_label(cat));
                    }
                });
            }
            row.append(&l);
            btn.set_child(Some(&row));
            let p = wordmark_popover.clone();
            let cb = Rc::clone(&callbacks.on_open_preferences);
            btn.connect_clicked(move |_| {
                p.popdown();
                cb();
            });
            wm_menu.append(&btn);
        }
        add_menu_item(
            &wm_menu,
            &wordmark_popover,
            VectorIcon::Keyboard,
            "shortcuts.title",
            "Keyboard Shortcuts",
            None,
            Rc::clone(&callbacks.on_open_shortcuts),
        );

        // Theme toggle row (left-aligned with icon matching all other Wordmark items!)
        let theme_state = Rc::new(RefCell::new(initial_theme));
        let theme_btn = gtk4::Button::new();
        theme_btn.add_css_class("flat");
        let theme_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let theme_icon_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        theme_icon_box.append(&lucide_image(
            match initial_theme {
                ThemeMode::Dark => VectorIcon::Sun,
                ThemeMode::Light => VectorIcon::Moon,
            },
            15,
            "#8b95a3",
            "weather-clear-symbolic",
        ));
        let theme_label = gtk4::Label::new(Some(&match initial_theme {
            ThemeMode::Dark => {
                initial_locale.t_or("editor.topbar.switchToLightTheme", "Switch to Light Theme")
            }
            ThemeMode::Light => {
                initial_locale.t_or("editor.topbar.switchToDarkTheme", "Switch to Dark Theme")
            }
        }));
        theme_label.set_xalign(0.0);
        theme_label.set_hexpand(true);
        theme_row.append(&theme_icon_box);
        theme_row.append(&theme_label);
        theme_btn.set_child(Some(&theme_row));
        {
            let st = Rc::clone(&theme_state);
            let cb = Rc::clone(&callbacks.on_theme_toggle);
            let pop = wordmark_popover.clone();
            let tl = theme_label.clone();
            let tib = theme_icon_box.clone();
            let cat_ref = Rc::clone(&current_catalog);
            theme_btn.connect_clicked(move |_| {
                let next = {
                    let mut cur = st.borrow_mut();
                    *cur = match *cur {
                        ThemeMode::Dark => ThemeMode::Light,
                        ThemeMode::Light => ThemeMode::Dark,
                    };
                    *cur
                };
                let cat = cat_ref.borrow();
                tl.set_text(&match next {
                    ThemeMode::Dark => {
                        cat.t_or("editor.topbar.switchToLightTheme", "Switch to Light Theme")
                    }
                    ThemeMode::Light => {
                        cat.t_or("editor.topbar.switchToDarkTheme", "Switch to Dark Theme")
                    }
                });
                while let Some(ch) = tib.first_child() {
                    tib.remove(&ch);
                }
                tib.append(&lucide_image(
                    match next {
                        ThemeMode::Dark => VectorIcon::Sun,
                        ThemeMode::Light => VectorIcon::Moon,
                    },
                    15,
                    "#8b95a3",
                    "weather-clear-symbolic",
                ));
                let _ = apply_adwaita_theme(next);
                cb(next);
                pop.popdown();
            });
        }
        wm_menu.append(&theme_btn);

        // Wayland-safe inline expandable language selector inside `wordmark_popover`:
        // avoids nesting a `gtk4::DropDown` popover inside `wordmark_popover` (which GNOME
        // Wayland / Mutter refuses to map on click or Space/Return).
        let lang_toggle_btn = gtk4::Button::new();
        lang_toggle_btn.add_css_class("flat");
        let lang_toggle_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        lang_toggle_row.append(&lucide_image(
            VectorIcon::Languages,
            15,
            "#8b95a3",
            "preferences-desktop-locale-symbolic",
        ));
        let lang_current_label = gtk4::Label::new(Some(locale_display_name(&initial_locale.locale)));
        lang_current_label.set_xalign(0.0);
        lang_current_label.set_hexpand(true);
        let lang_chevron_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        lang_chevron_box.append(&lucide_image(
            VectorIcon::ChevronRight,
            14,
            "#8b95a3",
            "pan-end-symbolic",
        ));
        lang_toggle_row.append(&lang_current_label);
        lang_toggle_row.append(&lang_chevron_box);
        lang_toggle_btn.set_child(Some(&lang_toggle_row));

        let lang_list_revealer = gtk4::Revealer::new();
        lang_list_revealer.set_transition_type(gtk4::RevealerTransitionType::SlideDown);
        lang_list_revealer.set_transition_duration(120);
        lang_list_revealer.set_reveal_child(false);

        let lang_scroll = gtk4::ScrolledWindow::new();
        lang_scroll.set_min_content_width(210);
        lang_scroll.set_min_content_height(200);
        lang_scroll.set_max_content_height(260);
        lang_scroll.set_propagate_natural_height(true);
        lang_scroll.set_hscrollbar_policy(gtk4::PolicyType::Never);
        let lang_list = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        lang_list.set_margin_start(12);
        lang_list.set_margin_end(4);
        lang_list.set_margin_top(2);
        lang_list.set_margin_bottom(4);

        let lang_buttons: Rc<Vec<LocaleMenuButtonRow>> = Rc::new(
            SUPPORTED_LOCALES
                .iter()
                .map(|&code| {
                    let item = gtk4::Button::new();
                    item.add_css_class("flat");
                    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
                    row.set_hexpand(true);
                    let name_lbl = gtk4::Label::new(Some(locale_display_name(code)));
                    name_lbl.set_xalign(0.0);
                    name_lbl.set_hexpand(true);
                    let check_lbl = gtk4::Label::new(Some(if code == initial_locale.locale {
                        "✓"
                    } else {
                        ""
                    }));
                    check_lbl.add_css_class("openscreen-badge-accent");
                    check_lbl.set_width_chars(2);
                    if code == initial_locale.locale {
                        item.add_css_class("openscreen-hud-btn-active");
                    }
                    row.append(&name_lbl);
                    row.append(&check_lbl);
                    item.set_child(Some(&row));
                    lang_list.append(&item);
                    (code, check_lbl, item)
                })
                .collect(),
        );
        lang_scroll.set_child(Some(&lang_list));
        lang_list_revealer.set_child(Some(&lang_scroll));

        fn set_lang_chevron(chev: &gtk4::Box, expanded: bool) {
            while let Some(ch) = chev.first_child() {
                chev.remove(&ch);
            }
            chev.append(&lucide_image(
                if expanded {
                    VectorIcon::ChevronDown
                } else {
                    VectorIcon::ChevronRight
                },
                14,
                "#8b95a3",
                if expanded {
                    "pan-down-symbolic"
                } else {
                    "pan-end-symbolic"
                },
            ));
        }

        {
            let rev = lang_list_revealer.clone();
            let chev = lang_chevron_box.clone();
            lang_toggle_btn.connect_clicked(move |_| {
                let open = !rev.reveals_child();
                rev.set_reveal_child(open);
                set_lang_chevron(&chev, open);
            });
        }
        {
            let rev = lang_list_revealer.clone();
            let chev = lang_chevron_box.clone();
            wordmark_popover.connect_closed(move |_| {
                rev.set_reveal_child(false);
                set_lang_chevron(&chev, false);
            });
        }
        for &(code, _, ref item) in lang_buttons.iter() {
            let cb = Rc::clone(&callbacks.on_locale_change);
            let pop = wordmark_popover.clone();
            let rev = lang_list_revealer.clone();
            let chev = lang_chevron_box.clone();
            let cur_lbl = lang_current_label.clone();
            let btns = Rc::clone(&lang_buttons);
            item.connect_clicked(move |_| {
                cur_lbl.set_text(locale_display_name(code));
                for &(c, ref chk, ref btn) in btns.iter() {
                    if c == code {
                        chk.set_text("✓");
                        btn.add_css_class("openscreen-hud-btn-active");
                    } else {
                        chk.set_text("");
                        btn.remove_css_class("openscreen-hud-btn-active");
                    }
                }
                rev.set_reveal_child(false);
                set_lang_chevron(&chev, false);
                let catalog = LocaleCatalog::load_default(code);
                apply_gtk_locale_direction(&catalog);
                cb(code.to_string());
                pop.popdown();
            });
        }
        wm_menu.append(&lang_toggle_btn);
        wm_menu.append(&lang_list_revealer);
        wm_menu.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

        let install_channel = openscreen_app::updater::probe_install_channel();
        if !install_channel.platform_owns_updates() {
            add_menu_item(
                &wm_menu,
                &wordmark_popover,
                VectorIcon::RefreshCw,
                "common.actions.checkForUpdates",
                "Check for Updates",
                None,
                {
                    let anchor = wordmark_btn.downgrade();
                    let cat_ref = Rc::clone(&current_catalog);
                    Rc::new(move || {
                        if let Some(widget) = anchor.upgrade() {
                            present_update_check_dialog(&widget, &cat_ref.borrow(), install_channel);
                        }
                    })
                },
            );
        }
        add_menu_item(
            &wm_menu,
            &wordmark_popover,
            VectorIcon::Info,
            "common.actions.about",
            "About OpenScreen",
            Some(env!("CARGO_PKG_VERSION")),
            {
                let anchor = wordmark_btn.downgrade();
                let cat_ref = Rc::clone(&current_catalog);
                let diag_cb = Rc::clone(&callbacks.on_save_diagnostics);
                Rc::new(move || {
                    if let Some(widget) = anchor.upgrade() {
                        present_about_dialog(&widget, &cat_ref.borrow(), Some(Rc::clone(&diag_cb)));
                    }
                })
            },
        );
        add_menu_item(
            &wm_menu,
            &wordmark_popover,
            VectorIcon::LifeBuoy,
            "common.actions.saveDiagnostics",
            "Save Diagnostics",
            None,
            Rc::clone(&callbacks.on_save_diagnostics),
        );
        add_menu_item(
            &wm_menu,
            &wordmark_popover,
            VectorIcon::Star,
            "common.actions.starOnGithub",
            "Star on GitHub",
            None,
            Rc::new(|| {
                open_external_url("https://github.com/getopenscreen/openscreen");
            }),
        );

        wordmark_popover.set_child(Some(&wm_menu));
        wordmark_btn.set_popover(Some(&wordmark_popover));
        bar.pack_start(&wordmark_btn);

        let sep_l2 = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        sep_l2.add_css_class("openscreen-header-sep");
        sep_l2.set_valign(gtk4::Align::Center);
        bar.pack_start(&sep_l2);

        // Clickable inline-renamable Project title (`P1-8`) + crisp 7x7 Saved dot
        let title_stack = gtk4::Stack::new();
        title_stack.set_vhomogeneous(false);
        title_stack.set_hhomogeneous(false);
        title_stack.set_valign(gtk4::Align::Center);

        let title_label = gtk4::Label::new(Some(title));
        title_label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        title_label.set_width_chars(4);
        title_label.set_max_width_chars(20);
        let title_btn = gtk4::Button::new();
        title_btn.add_css_class("flat");
        title_btn.add_css_class("openscreen-title-btn");
        title_btn.set_child(Some(&title_label));
        title_btn.set_tooltip_text(Some(
            &initial_locale.t_or("editor.topbar.renameProject", "Rename project"),
        ));
        locale_reg.bind_tooltip(&title_btn, "editor.topbar.renameProject", "Rename project");

        let title_entry = gtk4::Entry::new();
        title_entry.set_width_chars(12);
        title_entry.set_max_width_chars(22);

        title_stack.add_named(&title_btn, Some("view"));
        title_stack.add_named(&title_entry, Some("edit"));
        title_stack.set_visible_child_name("view");

        let editing_title = Rc::new(Cell::new(false));
        let commit_rename: Rc<dyn Fn()> = {
            let ed_flag = Rc::clone(&editing_title);
            let ts = title_stack.clone();
            let te = title_entry.clone();
            let tl = title_label.clone();
            let cb = Rc::clone(&callbacks.on_rename_project);
            Rc::new(move || {
                if !ed_flag.replace(false) {
                    return;
                }
                let next = te.text().trim().to_string();
                ts.set_visible_child_name("view");
                if !next.is_empty() && next != tl.text().as_str() {
                    tl.set_text(&next);
                    cb(next);
                }
            })
        };
        {
            let ed_flag = Rc::clone(&editing_title);
            let ts = title_stack.clone();
            let te = title_entry.clone();
            let tl = title_label.clone();
            title_btn.connect_clicked(move |_| {
                ed_flag.set(true);
                te.set_text(tl.text().as_str());
                ts.set_visible_child_name("edit");
                te.grab_focus();
                te.select_region(0, -1);
            });
        }
        {
            let commit = Rc::clone(&commit_rename);
            title_entry.connect_activate(move |_| commit());
        }
        {
            let ed_flag = Rc::clone(&editing_title);
            let ts = title_stack.clone();
            let key_c = gtk4::EventControllerKey::new();
            key_c.connect_key_pressed(move |_, keyval, _, _| {
                if keyval == gdk::Key::Escape {
                    ed_flag.set(false);
                    ts.set_visible_child_name("view");
                    return gtk4::glib::Propagation::Stop;
                }
                gtk4::glib::Propagation::Proceed
            });
            title_entry.add_controller(key_c);
        }
        {
            let commit = Rc::clone(&commit_rename);
            let focus_c = gtk4::EventControllerFocus::new();
            focus_c.connect_leave(move |_| commit());
            title_entry.add_controller(focus_c);
        }

        let dirty_badge = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        dirty_badge.add_css_class("openscreen-saved-dot");
        dirty_badge.set_size_request(7, 7);
        dirty_badge.set_valign(gtk4::Align::Center);
        dirty_badge.set_halign(gtk4::Align::Center);
        dirty_badge.set_tooltip_text(Some(&initial_locale.t("editor.topbar.saved")));
        bar.pack_start(&title_stack);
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
            let chat_btn = chat_toggle_btn.clone();
            let sep = sep_l1.clone();
            mode_media_btn.connect_toggled(move |b| {
                if b.is_active() {
                    chat_btn.set_visible(false);
                    sep.set_visible(false);
                    cb(EditorMode::Media);
                }
            });
        }
        {
            let cb = Rc::clone(&callbacks.on_mode_change);
            let chat_btn = chat_toggle_btn.clone();
            let sep = sep_l1.clone();
            mode_edit_btn.connect_toggled(move |b| {
                if b.is_active() {
                    chat_btn.set_visible(true);
                    sep.set_visible(true);
                    cb(EditorMode::Edit);
                }
            });
        }
        {
            let cb = Rc::clone(&callbacks.on_mode_change);
            let chat_btn = chat_toggle_btn.clone();
            let sep = sep_l1.clone();
            mode_rec_btn.connect_toggled(move |b| {
                if b.is_active() {
                    chat_btn.set_visible(false);
                    sep.set_visible(false);
                    cb(EditorMode::Rec);
                }
            });
        }

        mode_box.append(&mode_media_btn);
        mode_box.append(&mode_edit_btn);
        mode_box.append(&mode_rec_btn);
        bar.set_title_widget(Some(&mode_box));

        // Right side (packed from right to left): Export, Update, Settings, Presets, Redo, Undo
        let export_btn = gtk4::Button::new();
        export_btn.add_css_class("openscreen-export-btn");
        export_btn.set_valign(gtk4::Align::Center);
        export_btn.set_margin_end(8);
        export_btn.set_sensitive(false);
        let exp_inner = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        exp_inner.append(&lucide_image(
            VectorIcon::Download,
            15,
            "#0a0d12",
            "document-save-symbolic",
        ));
        let exp_lbl = gtk4::Label::new(Some(&initial_locale.t_or("editor.topbar.export", "Export")));
        locale_reg.bind_label(&exp_lbl, "editor.topbar.export", "Export");
        exp_inner.append(&exp_lbl);
        export_btn.set_child(Some(&exp_inner));
        {
            let cb = Rc::clone(&callbacks.on_export);
            export_btn.connect_clicked(move |_| cb());
        }
        bar.pack_end(&export_btn);

        // Blue self-update pill right before Export (`manual-e2e-checklist.md:987`);
        // hidden until background check finds a newer version and never shown on Flatpak/Snap/Nix.
        let update_btn = gtk4::Button::new();
        update_btn.add_css_class("openscreen-update-btn");
        update_btn.set_valign(gtk4::Align::Center);
        update_btn.set_margin_end(8);
        update_btn.set_visible(false);
        let prepared_update_slot: Rc<RefCell<Option<openscreen_app::updater::PreparedUpdate>>> =
            Rc::new(RefCell::new(None));
        {
            let slot_ref = Rc::clone(&prepared_update_slot);
            let cat_ref = Rc::clone(&current_catalog);
            let btn_weak = update_btn.downgrade();
            update_btn.connect_clicked(move |_| {
                if let (Some(prepared), Some(widget)) =
                    (slot_ref.borrow().clone(), btn_weak.upgrade())
                {
                    trigger_linux_update_install(&widget, &cat_ref.borrow(), install_channel, &prepared);
                }
            });
        }
        bar.pack_end(&update_btn);

        if openscreen_app::updater::should_start_background_updates(install_channel) {
            let (tx, rx) = std::sync::mpsc::channel::<openscreen_app::updater::PreparedUpdate>();
            std::thread::Builder::new()
                .name("openscreen-linux-bg-updater".into())
                .spawn(move || {
                    let first_ms = openscreen_app::updater::configured_first_check_delay_ms();
                    std::thread::sleep(std::time::Duration::from_millis(first_ms));
                    loop {
                        let cache = openscreen_app::updater::default_updater_cache_dir();
                        match openscreen_app::updater::check_and_prepare_update(
                            env!("CARGO_PKG_VERSION"),
                            install_channel,
                            &cache,
                            None,
                        ) {
                            Ok(Some(prepared)) => {
                                if tx.send(prepared).is_err() {
                                    break;
                                }
                            }
                            Ok(None) => {}
                            Err(err) => {
                                eprintln!("[updates] background check failed: {err:#}");
                            }
                        }
                        std::thread::sleep(std::time::Duration::from_millis(
                            openscreen_app::updater::BACKGROUND_UPDATE_INTERVAL_MS,
                        ));
                    }
                })
                .ok();
            let btn_weak = update_btn.downgrade();
            let slot_ref = Rc::clone(&prepared_update_slot);
            let cat_ref = Rc::clone(&current_catalog);
            gtk4::glib::timeout_add_local(std::time::Duration::from_millis(500), move || {
                let Some(btn) = btn_weak.upgrade() else {
                    return gtk4::glib::ControlFlow::Break;
                };
                while let Ok(prepared) = rx.try_recv() {
                    let is_fr = cat_ref.borrow().locale.starts_with("fr");
                    let label = if is_fr {
                        format!("Maj v{}", prepared.version)
                    } else {
                        format!("Update v{}", prepared.version)
                    };
                    let inner = gtk4::Box::new(gtk4::Orientation::Horizontal, 5);
                    inner.append(&lucide_image(
                        VectorIcon::Download,
                        14,
                        "#ffffff",
                        "software-update-available-symbolic",
                    ));
                    inner.append(&gtk4::Label::new(Some(&label)));
                    btn.set_child(Some(&inner));
                    btn.set_tooltip_text(Some(&format!("Update to v{}", prepared.version)));
                    btn.set_visible(true);
                    *slot_ref.borrow_mut() = Some(prepared);
                }
                gtk4::glib::ControlFlow::Continue
            });
        }

        // Promoted Settings gear icon button (`topbar.settings`, Ctrl+,) positioned
        // between `Presets` and `Export` in the TopBar right cluster (preserves `.flat` hover/active CSS).
        let prefs_btn = gtk4::Button::new();
        prefs_btn.set_widget_name("topbar-settings-btn");
        prefs_btn.add_css_class("flat");
        prefs_btn.set_valign(gtk4::Align::Center);
        prefs_btn.set_child(Some(&lucide_image(
            VectorIcon::Settings,
            16,
            "#8b95a3",
            "preferences-system-symbolic",
        )));
        fn settings_btn_tooltip(cat: &LocaleCatalog) -> &'static str {
            if cat.locale.starts_with("fr") {
                "Paramètres (Ctrl+,)"
            } else {
                "Settings (Ctrl+,)"
            }
        }
        prefs_btn.set_tooltip_text(Some(settings_btn_tooltip(initial_locale)));
        {
            let pw = prefs_btn.downgrade();
            locale_reg.bind_custom(move |cat| {
                if let Some(b) = pw.upgrade() {
                    b.set_tooltip_text(Some(settings_btn_tooltip(cat)));
                }
            });
        }
        {
            let cb = Rc::clone(&callbacks.on_open_preferences);
            prefs_btn.connect_clicked(move |_| cb());
        }
        bar.pack_end(&prefs_btn);

        // Style Presets Popover (localized!)
        let preset_store = Rc::new(RefCell::new(StylePresetStore::new(&config_dir)));
        let presets_btn = gtk4::MenuButton::new();
        presets_btn.add_css_class("flat");
        presets_btn.set_tooltip_text(Some(
            &initial_locale.t_or("settings.stylePresets.menuLabel", "Style presets"),
        ));
        locale_reg.bind_tooltip(
            &presets_btn,
            "settings.stylePresets.menuLabel",
            "Style presets",
        );
        let pres_inner = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        pres_inner.append(&lucide_image(
            VectorIcon::SwatchBook,
            15,
            "#8b95a3",
            "applications-graphics-symbolic",
        ));
        let pres_btn_lbl =
            gtk4::Label::new(Some(&initial_locale.t_or("settings.stylePresets.button", "Presets")));
        locale_reg.bind_label(&pres_btn_lbl, "settings.stylePresets.button", "Presets");
        pres_inner.append(&pres_btn_lbl);
        presets_btn.set_child(Some(&pres_inner));

        let presets_popover = gtk4::Popover::new();
        let presets_root = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        presets_root.set_margin_top(10);
        presets_root.set_margin_bottom(10);
        presets_root.set_margin_start(10);
        presets_root.set_margin_end(10);
        presets_root.set_width_request(332);

        let presets_list = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        let presets_status_lbl = gtk4::Label::new(None);
        presets_status_lbl.add_css_class("caption");
        presets_status_lbl.add_css_class("openscreen-muted");
        presets_status_lbl.set_xalign(0.0);
        presets_status_lbl.set_wrap(true);
        presets_status_lbl.set_visible(false);

        let new_preset_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let new_preset_entry = gtk4::Entry::new();
        new_preset_entry.set_placeholder_text(Some(
            &initial_locale.t_or("settings.stylePresets.namePlaceholder", "New preset name…"),
        ));
        {
            let ew = new_preset_entry.downgrade();
            locale_reg.bind_custom(move |cat| {
                if let Some(e) = ew.upgrade() {
                    e.set_placeholder_text(Some(&cat.t_or(
                        "settings.stylePresets.namePlaceholder",
                        "New preset name…",
                    )));
                }
            });
        }
        new_preset_entry.set_hexpand(true);
        let save_preset_btn = gtk4::Button::with_label(
            &initial_locale.t_or("settings.stylePresets.save", "Save"),
        );
        locale_reg.bind_button(&save_preset_btn, "settings.stylePresets.save", "Save");
        save_preset_btn.add_css_class("suggested-action");
        new_preset_row.append(&new_preset_entry);
        new_preset_row.append(&save_preset_btn);

        let pres_hdr_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let pres_hdr = gtk4::Label::new(Some(&initial_locale.t_or(
            "settings.stylePresets.menuLabel",
            "Style Presets",
        )));
        pres_hdr.add_css_class("heading");
        pres_hdr.set_xalign(0.0);
        pres_hdr.set_hexpand(true);
        locale_reg.bind_label(&pres_hdr, "settings.stylePresets.menuLabel", "Style Presets");
        let clear_default_btn = gtk4::Button::with_label(&initial_locale.t_or(
            "settings.stylePresets.clearDefault",
            "Clear default",
        ));
        clear_default_btn.add_css_class("flat");
        clear_default_btn.add_css_class("caption");
        clear_default_btn.set_tooltip_text(Some("Clear default style preset for new projects"));
        clear_default_btn.set_visible(false);
        pres_hdr_row.append(&pres_hdr);
        pres_hdr_row.append(&clear_default_btn);

        presets_root.append(&pres_hdr_row);
        presets_root.append(&presets_list);
        presets_root.append(&presets_status_lbl);
        presets_root.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
        presets_root.append(&new_preset_row);
        presets_popover.set_child(Some(&presets_root));
        presets_btn.set_popover(Some(&presets_popover));

        let renaming_id: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
        let confirm_delete_id: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
        let rebuild_slot: PresetRebuildSlot = Rc::new(RefCell::new(None));

        let rebuild_presets_list: Rc<dyn Fn()> = {
            let store_ref = Rc::clone(&preset_store);
            let list_ref = presets_list.clone();
            let pop_ref = presets_popover.clone();
            let status_ref = presets_status_lbl.clone();
            let clear_def_ref = clear_default_btn.clone();
            let apply_cb = Rc::clone(&callbacks.on_apply_preset);
            let get_style_cb = Rc::clone(&callbacks.get_current_style);
            let rename_slot = Rc::clone(&renaming_id);
            let del_slot = Rc::clone(&confirm_delete_id);
            let self_slot = Rc::clone(&rebuild_slot);
            Rc::new(move || {
                while let Some(ch) = list_ref.first_child() {
                    list_ref.remove(&ch);
                }
                let entries = store_ref.borrow().list();
                let default_id = store_ref.borrow().default_preset_id();
                clear_def_ref.set_visible(default_id.is_some());
                let active_rename = rename_slot.borrow().clone();
                let active_confirm_del = del_slot.borrow().clone();

                for entry in entries {
                    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
                    let is_def = default_id.as_deref() == Some(entry.id.as_str());

                    if active_confirm_del.as_deref() == Some(entry.id.as_str()) {
                        let prompt = gtk4::Label::new(Some(&format!(
                            "Delete \"{}\"?",
                            entry.name
                        )));
                        prompt.set_xalign(0.0);
                        prompt.set_hexpand(true);
                        prompt.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                        row.append(&prompt);

                        let cancel_btn = gtk4::Button::with_label("Cancel");
                        cancel_btn.add_css_class("openscreen-seg-btn");
                        {
                            let ds = Rc::clone(&del_slot);
                            let rb = Rc::clone(&self_slot);
                            cancel_btn.connect_clicked(move |_| {
                                *ds.borrow_mut() = None;
                                trigger_preset_rebuild(&rb);
                            });
                        }
                        row.append(&cancel_btn);

                        let confirm_btn = gtk4::Button::with_label("Delete");
                        confirm_btn.add_css_class("openscreen-danger-btn");
                        {
                            let st_ref = Rc::clone(&store_ref);
                            let ds = Rc::clone(&del_slot);
                            let rb = Rc::clone(&self_slot);
                            let st_lbl = status_ref.clone();
                            let eid = entry.id.clone();
                            let ename = entry.name.clone();
                            confirm_btn.connect_clicked(move |_| {
                                let res = st_ref.borrow().delete(&eid);
                                match res {
                                    Ok(()) => {
                                        *ds.borrow_mut() = None;
                                        st_lbl.set_text(&format!("Deleted \"{ename}\""));
                                        st_lbl.set_visible(true);
                                        trigger_preset_rebuild(&rb);
                                    }
                                    Err(err) => {
                                        st_lbl.set_text(&err.to_string());
                                        st_lbl.set_visible(true);
                                    }
                                }
                            });
                        }
                        row.append(&confirm_btn);
                        list_ref.append(&row);
                        continue;
                    }

                    if active_rename.as_deref() == Some(entry.id.as_str()) {
                        let rename_entry = gtk4::Entry::new();
                        rename_entry.set_text(&entry.name);
                        rename_entry.set_hexpand(true);

                        let commit_rename: Rc<dyn Fn()> = {
                            let st_ref = Rc::clone(&store_ref);
                            let rs = Rc::clone(&rename_slot);
                            let rb = Rc::clone(&self_slot);
                            let st_lbl = status_ref.clone();
                            let re = rename_entry.clone();
                            let eid = entry.id.clone();
                            Rc::new(move || {
                                let next_name = re.text().to_string();
                                let res = st_ref.borrow().rename(&eid, &next_name);
                                match res {
                                    Ok(updated) => {
                                        *rs.borrow_mut() = None;
                                        st_lbl.set_text(&format!("Renamed to \"{}\"", updated.name));
                                        st_lbl.set_visible(true);
                                        trigger_preset_rebuild(&rb);
                                    }
                                    Err(err) => {
                                        st_lbl.set_text(&err.to_string());
                                        st_lbl.set_visible(true);
                                    }
                                }
                            })
                        };
                        {
                            let commit = Rc::clone(&commit_rename);
                            rename_entry.connect_activate(move |_| commit());
                        }
                        {
                            let rs = Rc::clone(&rename_slot);
                            let rb = Rc::clone(&self_slot);
                            let key_c = gtk4::EventControllerKey::new();
                            key_c.connect_key_pressed(move |_, keyval, _, _| {
                                if keyval == gdk::Key::Escape {
                                    *rs.borrow_mut() = None;
                                    trigger_preset_rebuild(&rb);
                                    return gtk4::glib::Propagation::Stop;
                                }
                                gtk4::glib::Propagation::Proceed
                            });
                            rename_entry.add_controller(key_c);
                        }

                        let ok_btn = gtk4::Button::new();
                        ok_btn.add_css_class("openscreen-seg-btn");
                        ok_btn.set_tooltip_text(Some("Save preset name"));
                        ok_btn.set_child(Some(&lucide_image(
                            VectorIcon::Check,
                            14,
                            crate::theme::BRAND_HEX,
                            "object-select-symbolic",
                        )));
                        {
                            let commit = Rc::clone(&commit_rename);
                            ok_btn.connect_clicked(move |_| commit());
                        }

                        let cancel_btn = gtk4::Button::new();
                        cancel_btn.add_css_class("flat");
                        cancel_btn.set_tooltip_text(Some("Cancel rename"));
                        cancel_btn.set_child(Some(&lucide_image(
                            VectorIcon::Close,
                            14,
                            "#8b95a3",
                            "window-close-symbolic",
                        )));
                        {
                            let rs = Rc::clone(&rename_slot);
                            let rb = Rc::clone(&self_slot);
                            cancel_btn.connect_clicked(move |_| {
                                *rs.borrow_mut() = None;
                                trigger_preset_rebuild(&rb);
                            });
                        }

                        row.append(&rename_entry);
                        row.append(&ok_btn);
                        row.append(&cancel_btn);
                        list_ref.append(&row);
                        rename_entry.grab_focus();
                        rename_entry.select_region(0, -1);
                        continue;
                    }

                    let apply_btn = gtk4::Button::new();
                    apply_btn.add_css_class("flat");
                    apply_btn.set_hexpand(true);
                    let apply_lbl = gtk4::Label::new(Some(&if is_def {
                        format!("★ {}", entry.name)
                    } else {
                        entry.name.clone()
                    }));
                    apply_lbl.set_xalign(0.0);
                    apply_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                    apply_btn.set_child(Some(&apply_lbl));
                    apply_btn.set_tooltip_text(Some("Apply style preset"));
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

                    let def_btn = gtk4::Button::new();
                    def_btn.add_css_class("flat");
                    def_btn.set_child(Some(&lucide_image(
                        VectorIcon::Star,
                        14,
                        if is_def { "#f59e0b" } else { "#8b95a3" },
                        "starred-symbolic",
                    )));
                    def_btn.set_tooltip_text(Some(if is_def {
                        "Clear default preset"
                    } else {
                        "Set as default preset"
                    }));
                    {
                        let st_ref = Rc::clone(&store_ref);
                        let rb = Rc::clone(&self_slot);
                        let st_lbl = status_ref.clone();
                        let eid = entry.id.clone();
                        let ename = entry.name.clone();
                        def_btn.connect_clicked(move |_| {
                            let target = if is_def { None } else { Some(eid.as_str()) };
                            let ok = st_ref.borrow().set_default_for_new(target).is_ok();
                            if ok {
                                if is_def {
                                    st_lbl.set_text("Cleared default preset");
                                } else {
                                    st_lbl.set_text(&format!("Default set to \"{ename}\""));
                                }
                                st_lbl.set_visible(true);
                                trigger_preset_rebuild(&rb);
                            }
                        });
                    }
                    row.append(&def_btn);

                    if !entry.builtin {
                        let upd_btn = gtk4::Button::new();
                        upd_btn.add_css_class("flat");
                        upd_btn.set_child(Some(&lucide_image(
                            VectorIcon::Save,
                            14,
                            "#8b95a3",
                            "document-save-symbolic",
                        )));
                        upd_btn.set_tooltip_text(Some("Update preset with current style"));
                        {
                            let st_ref = Rc::clone(&store_ref);
                            let get_style = Rc::clone(&get_style_cb);
                            let rb = Rc::clone(&self_slot);
                            let st_lbl = status_ref.clone();
                            let eid = entry.id.clone();
                            let ename = entry.name.clone();
                            upd_btn.connect_clicked(move |_| {
                                let style = get_style();
                                let res = st_ref.borrow().update(&eid, style);
                                match res {
                                    Ok(_) => {
                                        st_lbl.set_text(&format!("Updated \"{ename}\""));
                                        st_lbl.set_visible(true);
                                        trigger_preset_rebuild(&rb);
                                    }
                                    Err(err) => {
                                        st_lbl.set_text(&err.to_string());
                                        st_lbl.set_visible(true);
                                    }
                                }
                            });
                        }
                        row.append(&upd_btn);

                        let ren_btn = gtk4::Button::new();
                        ren_btn.add_css_class("flat");
                        ren_btn.set_child(Some(&lucide_image(
                            VectorIcon::Pencil,
                            14,
                            "#8b95a3",
                            "document-edit-symbolic",
                        )));
                        ren_btn.set_tooltip_text(Some("Rename preset"));
                        {
                            let rs = Rc::clone(&rename_slot);
                            let ds = Rc::clone(&del_slot);
                            let rb = Rc::clone(&self_slot);
                            let st_lbl = status_ref.clone();
                            let eid = entry.id.clone();
                            ren_btn.connect_clicked(move |_| {
                                *ds.borrow_mut() = None;
                                *rs.borrow_mut() = Some(eid.clone());
                                st_lbl.set_visible(false);
                                trigger_preset_rebuild(&rb);
                            });
                        }
                        row.append(&ren_btn);

                        let del_btn = gtk4::Button::new();
                        del_btn.add_css_class("flat");
                        del_btn.set_child(Some(&lucide_image(
                            VectorIcon::Trash2,
                            14,
                            "#f87171",
                            "user-trash-symbolic",
                        )));
                        del_btn.set_tooltip_text(Some("Delete preset"));
                        {
                            let rs = Rc::clone(&rename_slot);
                            let ds = Rc::clone(&del_slot);
                            let rb = Rc::clone(&self_slot);
                            let st_lbl = status_ref.clone();
                            let eid = entry.id;
                            del_btn.connect_clicked(move |_| {
                                *rs.borrow_mut() = None;
                                *ds.borrow_mut() = Some(eid.clone());
                                st_lbl.set_visible(false);
                                trigger_preset_rebuild(&rb);
                            });
                        }
                        row.append(&del_btn);
                    }
                    list_ref.append(&row);
                }
                apply_interactive_cursors(&list_ref);
            })
        };
        *rebuild_slot.borrow_mut() = Some(Rc::clone(&rebuild_presets_list));
        rebuild_presets_list();

        {
            let st_ref = Rc::clone(&preset_store);
            let rb = Rc::clone(&rebuild_slot);
            let st_lbl = presets_status_lbl.clone();
            clear_default_btn.connect_clicked(move |_| {
                let ok = st_ref.borrow().set_default_for_new(None).is_ok();
                if ok {
                    st_lbl.set_text("Cleared default preset");
                    st_lbl.set_visible(true);
                    trigger_preset_rebuild(&rb);
                }
            });
        }
        {
            let rs = Rc::clone(&renaming_id);
            let ds = Rc::clone(&confirm_delete_id);
            let st_lbl = presets_status_lbl.clone();
            let rebuild_fn = Rc::clone(&rebuild_presets_list);
            presets_popover.connect_show(move |_| {
                *rs.borrow_mut() = None;
                *ds.borrow_mut() = None;
                st_lbl.set_visible(false);
                rebuild_fn();
            });
        }

        let create_new_preset: Rc<dyn Fn()> = {
            let store_ref = Rc::clone(&preset_store);
            let entry_ref = new_preset_entry.clone();
            let get_style = Rc::clone(&callbacks.get_current_style);
            let rebuild_fn = Rc::clone(&rebuild_presets_list);
            let st_lbl = presets_status_lbl.clone();
            Rc::new(move || {
                let name = entry_ref.text().to_string();
                if name.trim().is_empty() {
                    return;
                }
                let style = get_style();
                let res = store_ref.borrow().create(&name, style);
                match res {
                    Ok(created) => {
                        entry_ref.set_text("");
                        st_lbl.set_text(&format!("Saved \"{}\"", created.name));
                        st_lbl.set_visible(true);
                        rebuild_fn();
                    }
                    Err(err) => {
                        st_lbl.set_text(&err.to_string());
                        st_lbl.set_visible(true);
                    }
                }
            })
        };
        {
            let create = Rc::clone(&create_new_preset);
            save_preset_btn.connect_clicked(move |_| create());
        }
        {
            let create = Rc::clone(&create_new_preset);
            new_preset_entry.connect_activate(move |_| create());
        }
        bar.pack_end(&presets_btn);

        let redo_btn = gtk4::Button::new();
        redo_btn.add_css_class("flat");
        redo_btn.set_child(Some(&lucide_image(
            VectorIcon::Redo2,
            16,
            "#8b95a3",
            "edit-redo-symbolic",
        )));
        redo_btn.set_tooltip_text(Some(&format!(
            "{} (Ctrl+Shift+Z)",
            initial_locale.t_or("common.actions.redo", "Redo")
        )));
        {
            let rw = redo_btn.downgrade();
            locale_reg.bind_custom(move |cat| {
                if let Some(b) = rw.upgrade() {
                    b.set_tooltip_text(Some(&format!(
                        "{} (Ctrl+Shift+Z)",
                        cat.t_or("common.actions.redo", "Redo")
                    )));
                }
            });
        }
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
        undo_btn.set_tooltip_text(Some(&format!(
            "{} (Ctrl+Z)",
            initial_locale.t_or("common.actions.undo", "Undo")
        )));
        {
            let uw = undo_btn.downgrade();
            locale_reg.bind_custom(move |cat| {
                if let Some(b) = uw.upgrade() {
                    b.set_tooltip_text(Some(&format!(
                        "{} (Ctrl+Z)",
                        cat.t_or("common.actions.undo", "Undo")
                    )));
                }
            });
        }
        undo_btn.set_sensitive(false);
        {
            let cb = Rc::clone(&callbacks.on_undo);
            undo_btn.connect_clicked(move |_| cb());
        }
        bar.pack_end(&undo_btn);
        apply_interactive_cursors(&bar);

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
            lang_toggle_btn,
            lang_list_revealer,
            lang_buttons,
            title_label,
            dirty_badge,
            export_btn,
            prefs_btn,
            preset_store,
            presets_list,
            prepared_update: prepared_update_slot,
            locale_reg,
            theme_state,
            theme_label,
            theme_icon_box,
            lang_current_label,
            presets_btn_label: pres_btn_lbl,
            current_catalog,
        }
    }

    pub fn set_compact(&self, compact: bool) {
        if compact {
            self.bar.add_css_class("openscreen-header-compact");
        } else {
            self.bar.remove_css_class("openscreen-header-compact");
        }
        self.title_label.set_max_width_chars(if compact { 12 } else { 20 });
        self.export_btn.set_margin_end(if compact { 4 } else { 8 });
        self.presets_btn_label.set_visible(!compact);
    }

    pub fn set_undo_redo_state(&self, can_undo: bool, can_redo: bool) {
        self.undo_btn.set_sensitive(can_undo);
        self.redo_btn.set_sensitive(can_redo);
    }

    pub fn apply_locale(&self, catalog: &LocaleCatalog, dirty: bool) {
        *self.current_catalog.borrow_mut() = catalog.clone();
        self.locale_reg.apply(catalog);
        let cur_theme = *self.theme_state.borrow();
        self.theme_label.set_text(&match cur_theme {
            ThemeMode::Dark => {
                catalog.t_or("editor.topbar.switchToLightTheme", "Switch to Light Theme")
            }
            ThemeMode::Light => {
                catalog.t_or("editor.topbar.switchToDarkTheme", "Switch to Dark Theme")
            }
        });
        while let Some(ch) = self.theme_icon_box.first_child() {
            self.theme_icon_box.remove(&ch);
        }
        self.theme_icon_box.append(&lucide_image(
            match cur_theme {
                ThemeMode::Dark => VectorIcon::Sun,
                ThemeMode::Light => VectorIcon::Moon,
            },
            15,
            "#8b95a3",
            "weather-clear-symbolic",
        ));

        self.lang_current_label
            .set_text(locale_display_name(&catalog.locale));
        for &(c, ref chk, ref btn) in self.lang_buttons.iter() {
            if c == catalog.locale {
                chk.set_text("✓");
                btn.add_css_class("openscreen-hud-btn-active");
            } else {
                chk.set_text("");
                btn.remove_css_class("openscreen-hud-btn-active");
            }
        }

        self.mode_media_btn
            .set_label(&catalog.t("editor.topbar.modes.media"));
        self.mode_edit_btn
            .set_label(&catalog.t("editor.topbar.modes.edit"));
        self.mode_rec_btn
            .set_label(&catalog.t("editor.topbar.modes.rec"));
        self.dirty_badge.remove_css_class("openscreen-saved-dot");
        self.dirty_badge
            .remove_css_class("openscreen-saved-dot-warn");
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

fn trigger_preset_rebuild(slot: &PresetRebuildSlot) {
    let cb = slot.borrow().clone();
    if let Some(f) = cb {
        f();
    }
}

pub const STANDALONE_ABOUT_WINDOW_NAME: &str = "openscreen-standalone-about";
pub const STANDALONE_UPDATE_CHECK_WINDOW_NAME: &str = "openscreen-standalone-update-check";
pub const STANDALONE_UPDATE_INSTALL_WINDOW_NAME: &str = "openscreen-standalone-update-install";
pub const STANDALONE_DIAGNOSTICS_WINDOW_NAME: &str = "openscreen-standalone-diagnostics";

/// Optional quit guard invoked before applying an update and quitting (e.g. to run the active
/// recording Save/Discard confirmation + sidecar finalization path before exiting).
pub type UpdateQuitGuard = Rc<dyn Fn(Rc<dyn Fn()>)>;

fn build_standalone_dialog_window(
    app: &adw::Application,
    title: &str,
    widget_name: &str,
) -> gtk4::Window {
    let window = gtk4::Window::builder()
        .application(app)
        .title(title)
        .default_width(400)
        .resizable(false)
        .build();
    window.set_widget_name(widget_name);
    window.add_css_class("openscreen-root");

    let key_c = gtk4::EventControllerKey::new();
    key_c.set_propagation_phase(gtk4::PropagationPhase::Capture);
    {
        let win_weak = window.downgrade();
        key_c.connect_key_pressed(move |_, keyval, _, _| {
            if keyval == gdk::Key::Escape {
                if let Some(w) = win_weak.upgrade() {
                    w.close();
                }
                return gtk4::glib::Propagation::Stop;
            }
            gtk4::glib::Propagation::Proceed
        });
    }
    window.add_controller(key_c);
    window
}

fn find_visible_standalone_window(
    app: &adw::Application,
    widget_name: &str,
) -> Option<gtk4::Window> {
    app.windows()
        .into_iter()
        .find(|w| w.widget_name() == widget_name && w.is_visible())
}

fn build_about_card(
    catalog: &LocaleCatalog,
    on_save_diagnostics: Option<Rc<dyn Fn()>>,
    on_close: Rc<dyn Fn()>,
) -> gtk4::Box {
    let card = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
    card.set_margin_top(24);
    card.set_margin_bottom(22);
    card.set_margin_start(24);
    card.set_margin_end(24);
    card.set_halign(gtk4::Align::Fill);

    let logo = brand_logo_image(56);
    logo.set_halign(gtk4::Align::Center);
    card.append(&logo);

    let name = gtk4::Label::new(Some("OpenScreen"));
    name.add_css_class("title-2");
    name.set_halign(gtk4::Align::Center);
    card.append(&name);

    let ver = gtk4::Label::new(Some(&format!("v{}", env!("CARGO_PKG_VERSION"))));
    ver.add_css_class("openscreen-badge-accent");
    ver.set_halign(gtk4::Align::Center);
    card.append(&ver);

    let desc = gtk4::Label::new(Some("Free, open-source screen recorder and video editor."));
    desc.add_css_class("caption");
    desc.add_css_class("openscreen-muted");
    desc.set_justify(gtk4::Justification::Center);
    desc.set_wrap(true);
    card.append(&desc);

    let link = gtk4::LinkButton::with_label("https://getopenscreen.com/", "getopenscreen.com");
    link.set_halign(gtk4::Align::Center);
    card.append(&link);

    let lic = gtk4::Label::new(Some("MIT License"));
    lic.add_css_class("caption");
    lic.add_css_class("openscreen-muted");
    lic.set_halign(gtk4::Align::Center);
    card.append(&lic);

    let actions_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    actions_row.set_halign(gtk4::Align::Center);
    actions_row.set_margin_top(4);

    if let Some(diag_cb) = on_save_diagnostics {
        let diag_btn = gtk4::Button::with_label(
            &catalog.t_or("common.actions.saveDiagnostics", "Save Diagnostics"),
        );
        diag_btn.add_css_class("openscreen-seg-btn");
        diag_btn.set_tooltip_text(Some(
            &catalog.t_or("common.actions.saveDiagnostics", "Save Diagnostics"),
        ));
        {
            let close_cb = Rc::clone(&on_close);
            diag_btn.connect_clicked(move |_| {
                diag_cb();
                close_cb();
            });
        }
        actions_row.append(&diag_btn);
    }

    let close_btn = gtk4::Button::with_label(&catalog.t_or("common.actions.close", "Close"));
    close_btn.add_css_class("openscreen-seg-btn");
    {
        let close_cb = Rc::clone(&on_close);
        close_btn.connect_clicked(move |_| {
            close_cb();
        });
    }
    actions_row.append(&close_btn);
    card.append(&actions_row);

    let key_c = gtk4::EventControllerKey::new();
    {
        let close_cb = Rc::clone(&on_close);
        key_c.connect_key_pressed(move |_, keyval, _, _| {
            if keyval == gdk::Key::Escape {
                close_cb();
                return gtk4::glib::Propagation::Stop;
            }
            gtk4::glib::Propagation::Proceed
        });
    }
    card.add_controller(key_c);

    apply_interactive_cursors(&card);
    card
}

pub fn present_about_dialog(
    anchor: &impl IsA<gtk4::Widget>,
    catalog: &LocaleCatalog,
    on_save_diagnostics: Option<Rc<dyn Fn()>>,
) {
    let dialog = adw::Dialog::new();
    dialog.set_title(&catalog.t_or("common.actions.about", "About OpenScreen"));
    dialog.set_content_width(380);

    let d_weak = dialog.downgrade();
    let on_close: Rc<dyn Fn()> = Rc::new(move || {
        if let Some(d) = d_weak.upgrade() {
            d.close();
        }
    });
    let card = build_about_card(catalog, on_save_diagnostics, on_close);
    dialog.set_child(Some(&card));
    dialog.present(Some(anchor));
}

pub fn build_standalone_about_window(
    app: &adw::Application,
    catalog: &LocaleCatalog,
    on_save_diagnostics: Option<Rc<dyn Fn()>>,
) -> gtk4::Window {
    let title = catalog.t_or("common.actions.about", "About OpenScreen");
    let window = build_standalone_dialog_window(app, &title, STANDALONE_ABOUT_WINDOW_NAME);
    let win_weak = window.downgrade();
    let on_close: Rc<dyn Fn()> = Rc::new(move || {
        if let Some(w) = win_weak.upgrade() {
            w.close();
        }
    });
    let card = build_about_card(catalog, on_save_diagnostics, on_close);
    window.set_child(Some(&card));
    window
}

pub fn present_standalone_about_window(
    app: &adw::Application,
    catalog: &LocaleCatalog,
    on_save_diagnostics: Option<Rc<dyn Fn()>>,
) -> gtk4::Window {
    if let Some(existing) = find_visible_standalone_window(app, STANDALONE_ABOUT_WINDOW_NAME) {
        existing.present();
        return existing;
    }
    let window = build_standalone_about_window(app, catalog, on_save_diagnostics);
    window.present();
    window
}

/// Show a standalone confirmation window after saving diagnostics while the HUD is hidden so
/// the user sees the saved archive path and can reveal it in their file manager without
/// forcibly unhiding the HUD.
pub fn present_standalone_diagnostics_saved_window(
    app: &adw::Application,
    catalog: &LocaleCatalog,
    zip_path: &std::path::Path,
) -> gtk4::Window {
    if let Some(existing) =
        find_visible_standalone_window(app, STANDALONE_DIAGNOSTICS_WINDOW_NAME)
    {
        existing.close();
    }
    let is_fr = catalog.locale.starts_with("fr");
    let title = catalog.t_or("common.actions.saveDiagnostics", "Save Diagnostics");
    let window = build_standalone_dialog_window(app, &title, STANDALONE_DIAGNOSTICS_WINDOW_NAME);

    let card = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
    card.set_margin_top(22);
    card.set_margin_bottom(20);
    card.set_margin_start(22);
    card.set_margin_end(22);

    let heading = gtk4::Label::new(Some(if is_fr {
        "Diagnostics enregistrés"
    } else {
        "Diagnostics Saved"
    }));
    heading.add_css_class("title-3");
    heading.set_halign(gtk4::Align::Start);
    card.append(&heading);

    let path_lbl = gtk4::Label::new(Some(&zip_path.display().to_string()));
    path_lbl.add_css_class("openscreen-muted");
    path_lbl.set_xalign(0.0);
    path_lbl.set_wrap(true);
    path_lbl.set_selectable(true);
    card.append(&path_lbl);

    let actions = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    actions.set_halign(gtk4::Align::End);

    let reveal_btn = gtk4::Button::with_label(&catalog.t_or(
        "common.actions.showInFolder",
        if is_fr {
            "Afficher dans le dossier"
        } else {
            "Show in Folder"
        },
    ));
    reveal_btn.add_css_class("openscreen-seg-btn");
    {
        let target = zip_path.to_path_buf();
        reveal_btn.connect_clicked(move |_| {
            let p = target.clone();
            std::thread::spawn(move || {
                let _ = openscreen_app::file_actions::reveal_in_folder(&p);
            });
        });
    }
    actions.append(&reveal_btn);

    let close_btn = gtk4::Button::with_label(&catalog.t_or("common.actions.close", "Close"));
    close_btn.add_css_class("openscreen-seg-btn");
    {
        let win_weak = window.downgrade();
        close_btn.connect_clicked(move |_| {
            if let Some(w) = win_weak.upgrade() {
                w.close();
            }
        });
    }
    actions.append(&close_btn);
    card.append(&actions);

    apply_interactive_cursors(&card);
    window.set_child(Some(&card));
    window.present();
    window
}

fn open_external_url(url: &str) {
    let _ = std::process::Command::new("xdg-open")
        .arg(url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

/// Set once an update is in place: `main` starts it after this app has quit, because a copy
/// started earlier would only wake the running one and exit.
static UPDATED_APP: std::sync::Mutex<Option<std::path::PathBuf>> = std::sync::Mutex::new(None);

pub fn take_updated_app() -> Option<std::path::PathBuf> {
    UPDATED_APP.lock().expect("updated app").take()
}

fn build_update_install_card(
    catalog: &LocaleCatalog,
    version: &str,
    on_close: Rc<dyn Fn()>,
    on_confirm: Rc<dyn Fn()>,
) -> gtk4::Box {
    let is_fr = catalog.locale.starts_with("fr");
    let card = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
    card.set_margin_top(22);
    card.set_margin_bottom(20);
    card.set_margin_start(22);
    card.set_margin_end(22);

    let title = gtk4::Label::new(Some(&if is_fr {
        format!("Installer OpenScreen v{version} ?")
    } else {
        format!("Install OpenScreen v{version}?")
    }));
    title.add_css_class("title-3");
    title.set_halign(gtk4::Align::Start);
    card.append(&title);

    let body = gtk4::Label::new(Some(if is_fr {
        "La mise à jour est téléchargée et vérifiée (SHA-256). OpenScreen va redémarrer ; vos projets et enregistrements sont conservés."
    } else {
        "The update is downloaded and SHA-256 verified. OpenScreen will restart; your projects and recordings are preserved."
    }));
    body.add_css_class("openscreen-muted");
    body.set_xalign(0.0);
    body.set_wrap(true);
    card.append(&body);

    let actions = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    actions.set_halign(gtk4::Align::End);
    let later_btn = gtk4::Button::with_label(if is_fr { "Plus tard" } else { "Later" });
    later_btn.add_css_class("openscreen-seg-btn");
    {
        let close_cb = Rc::clone(&on_close);
        later_btn.connect_clicked(move |_| {
            close_cb();
        });
    }
    let install_btn = gtk4::Button::with_label(if is_fr {
        "Redémarrer et installer"
    } else {
        "Restart & Install"
    });
    install_btn.add_css_class("openscreen-update-btn");
    {
        let close_cb = Rc::clone(&on_close);
        install_btn.connect_clicked(move |_| {
            close_cb();
            on_confirm();
        });
    }
    actions.append(&later_btn);
    actions.append(&install_btn);
    card.append(&actions);

    let key_c = gtk4::EventControllerKey::new();
    {
        let close_cb = Rc::clone(&on_close);
        key_c.connect_key_pressed(move |_, keyval, _, _| {
            if keyval == gdk::Key::Escape {
                close_cb();
                return gtk4::glib::Propagation::Stop;
            }
            gtk4::glib::Propagation::Proceed
        });
    }
    card.add_controller(key_c);

    apply_interactive_cursors(&card);
    card
}

pub fn trigger_linux_update_install(
    anchor: &impl IsA<gtk4::Widget>,
    catalog: &LocaleCatalog,
    channel: InstallChannel,
    prepared: &openscreen_app::updater::PreparedUpdate,
) {
    let is_fr = catalog.locale.starts_with("fr");
    let (Some(staged), Some(sha256)) = (
        prepared.staged_path.clone(),
        prepared.expected_sha256.clone(),
    ) else {
        open_external_url(&prepared.release_url);
        return;
    };
    if channel != InstallChannel::AppImage
        || prepared.state != openscreen_app::updater::UpdateBadgeState::Ready
    {
        open_external_url(&prepared.release_url);
        return;
    }

    let release_url = prepared.release_url.clone();
    let version = prepared.version.clone();

    let apply_now = move |widget: &gtk4::Widget| {
        match openscreen_app::updater::apply_linux_appimage_update(&staged, &sha256, None, false) {
            Ok(target) => {
                *UPDATED_APP.lock().expect("updated app") = Some(target);
                if let Some(win) = widget
                    .root()
                    .and_then(|r| r.downcast::<gtk4::Window>().ok())
                {
                    if let Some(app) = win.application() {
                        app.quit();
                        return;
                    }
                    win.close();
                }
            }
            Err(err) => {
                eprintln!("[updates] Linux AppImage self-update failed: {err:#}");
                open_external_url(&release_url);
            }
        }
    };

    if std::env::var("OPENSCREEN_UPDATE_SKIP_CONFIRM").as_deref() == Ok("1") {
        apply_now(anchor.upcast_ref());
        return;
    }

    let dialog = adw::Dialog::new();
    dialog.set_title(if is_fr {
        "Mettre à jour OpenScreen"
    } else {
        "Update OpenScreen"
    });
    dialog.set_content_width(380);

    let d_weak = dialog.downgrade();
    let on_close: Rc<dyn Fn()> = Rc::new(move || {
        if let Some(d) = d_weak.upgrade() {
            d.close();
        }
    });
    let anchor_widget: &gtk4::Widget = anchor.upcast_ref();
    let anchor_w = anchor_widget.downgrade();
    let on_confirm: Rc<dyn Fn()> = Rc::new(move || {
        if let Some(w) = anchor_w.upgrade() {
            apply_now(&w);
        }
    });
    let card = build_update_install_card(catalog, &version, on_close, on_confirm);
    dialog.set_child(Some(&card));
    dialog.present(Some(anchor));
}

pub fn trigger_standalone_linux_update_install(
    app: &adw::Application,
    catalog: &LocaleCatalog,
    channel: InstallChannel,
    prepared: &openscreen_app::updater::PreparedUpdate,
    quit_guard: Option<UpdateQuitGuard>,
) {
    let is_fr = catalog.locale.starts_with("fr");
    let (Some(staged), Some(sha256)) = (
        prepared.staged_path.clone(),
        prepared.expected_sha256.clone(),
    ) else {
        open_external_url(&prepared.release_url);
        return;
    };
    if channel != InstallChannel::AppImage
        || prepared.state != openscreen_app::updater::UpdateBadgeState::Ready
    {
        open_external_url(&prepared.release_url);
        return;
    }

    let release_url = prepared.release_url.clone();
    let version = prepared.version.clone();
    let app_for_apply = app.clone();
    let apply_now: Rc<dyn Fn()> = Rc::new(move || {
        match openscreen_app::updater::apply_linux_appimage_update(&staged, &sha256, None, false) {
            Ok(target) => {
                *UPDATED_APP.lock().expect("updated app") = Some(target);
                app_for_apply.quit();
            }
            Err(err) => {
                eprintln!("[updates] Linux AppImage self-update failed: {err:#}");
                open_external_url(&release_url);
            }
        }
    });
    // Recheck active recording state when installation is confirmed so recordings started
    // after the non-modal confirmation opened route through the normal Save/Discard guard
    // and sidecar finalization before replacing the AppImage or quitting.
    let guarded_apply: Rc<dyn Fn()> = if let Some(guard) = quit_guard {
        Rc::new(move || {
            guard(Rc::clone(&apply_now));
        })
    } else {
        apply_now
    };

    if std::env::var("OPENSCREEN_UPDATE_SKIP_CONFIRM").as_deref() == Ok("1") {
        guarded_apply();
        return;
    }

    if let Some(existing) =
        find_visible_standalone_window(app, STANDALONE_UPDATE_INSTALL_WINDOW_NAME)
    {
        existing.present();
        return;
    }

    let title = if is_fr {
        "Mettre à jour OpenScreen"
    } else {
        "Update OpenScreen"
    };
    let window = build_standalone_dialog_window(app, title, STANDALONE_UPDATE_INSTALL_WINDOW_NAME);
    let win_weak = window.downgrade();
    let on_close: Rc<dyn Fn()> = Rc::new(move || {
        if let Some(w) = win_weak.upgrade() {
            w.close();
        }
    });
    let card = build_update_install_card(catalog, &version, on_close, guarded_apply);
    window.set_child(Some(&card));
    window.present();
}

#[derive(Clone)]
struct UpdateCheckCardParts {
    card: gtk4::Box,
    status_lbl: gtk4::Label,
    link_box: gtk4::Box,
}

struct UpdateCheckPollTracking {
    in_flight: Rc<Cell<bool>>,
    generation: Rc<Cell<u64>>,
    expected_gen: u64,
}

struct StandaloneUpdateCheckSlot {
    window: gtk4::glib::WeakRef<gtk4::Window>,
    parts: UpdateCheckCardParts,
    on_close: Rc<dyn Fn()>,
    in_flight: Rc<Cell<bool>>,
    generation: Rc<Cell<u64>>,
}

thread_local! {
    static STANDALONE_UPDATE_CHECK_SLOT: RefCell<Option<StandaloneUpdateCheckSlot>> =
        const { RefCell::new(None) };
}

fn checking_updates_label(is_fr: bool) -> &'static str {
    if is_fr {
        "Recherche de mises à jour…"
    } else {
        "Checking for updates…"
    }
}

fn clear_widget_children(container: &gtk4::Box) {
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }
}

fn build_update_check_card(
    catalog: &LocaleCatalog,
    on_close: Rc<dyn Fn()>,
) -> UpdateCheckCardParts {
    let is_fr = catalog.locale.starts_with("fr");
    let card = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
    card.set_margin_top(22);
    card.set_margin_bottom(20);
    card.set_margin_start(22);
    card.set_margin_end(22);

    let title = gtk4::Label::new(Some(
        &catalog.t_or("common.actions.checkForUpdates", "Check for Updates"),
    ));
    title.add_css_class("title-3");
    title.set_halign(gtk4::Align::Start);
    card.append(&title);

    let status_lbl = gtk4::Label::new(Some(checking_updates_label(is_fr)));
    status_lbl.add_css_class("openscreen-muted");
    status_lbl.set_xalign(0.0);
    status_lbl.set_wrap(true);
    card.append(&status_lbl);

    let link_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    link_box.set_visible(false);
    card.append(&link_box);

    let close_btn = gtk4::Button::with_label(&catalog.t_or("common.actions.close", "Close"));
    close_btn.add_css_class("openscreen-seg-btn");
    close_btn.set_halign(gtk4::Align::End);
    {
        let close_cb = Rc::clone(&on_close);
        close_btn.connect_clicked(move |_| {
            close_cb();
        });
    }
    card.append(&close_btn);

    let key_c = gtk4::EventControllerKey::new();
    {
        let close_cb = Rc::clone(&on_close);
        key_c.connect_key_pressed(move |_, keyval, _, _| {
            if keyval == gdk::Key::Escape {
                close_cb();
                return gtk4::glib::Propagation::Stop;
            }
            gtk4::glib::Propagation::Proceed
        });
    }
    card.add_controller(key_c);

    apply_interactive_cursors(&card);
    UpdateCheckCardParts {
        card,
        status_lbl,
        link_box,
    }
}

fn start_update_check_poll(
    parts: &UpdateCheckCardParts,
    catalog: &LocaleCatalog,
    install_channel: InstallChannel,
    on_close: Rc<dyn Fn()>,
    on_install: Rc<dyn Fn(openscreen_app::updater::PreparedUpdate)>,
    tracking: Option<UpdateCheckPollTracking>,
) {
    let is_fr = catalog.locale.starts_with("fr");
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let cache = openscreen_app::updater::default_updater_cache_dir();
        let res = openscreen_app::updater::check_and_prepare_update(
            env!("CARGO_PKG_VERSION"),
            install_channel,
            &cache,
            None,
        );
        let _ = tx.send(res);
    });

    let status_weak = parts.status_lbl.downgrade();
    let link_box_weak = parts.link_box.downgrade();
    gtk4::glib::timeout_add_local(std::time::Duration::from_millis(50), move || {
        if tracking
            .as_ref()
            .is_some_and(|tr| tr.generation.get() != tr.expected_gen)
        {
            return gtk4::glib::ControlFlow::Break;
        }
        if status_weak.upgrade().is_none() {
            if let Some(ref tr) = tracking {
                tr.in_flight.set(false);
            }
            return gtk4::glib::ControlFlow::Break;
        }
        match rx.try_recv() {
            Ok(res) => {
                if let Some(ref tr) = tracking {
                    tr.in_flight.set(false);
                }
                if let (Some(lbl), Some(lbox)) = (status_weak.upgrade(), link_box_weak.upgrade()) {
                    clear_widget_children(&lbox);
                    lbox.set_visible(false);
                    match res {
                        Ok(Some(prepared)) => {
                            let is_ready = install_channel == InstallChannel::AppImage
                                && prepared.state
                                    == openscreen_app::updater::UpdateBadgeState::Ready
                                && prepared.staged_path.is_some();
                            let (new, current) = (&prepared.version, &prepared.current_version);
                            lbl.set_text(&if is_fr {
                                format!(
                                    "Mise à jour disponible : v{new} (version actuelle v{current})"
                                )
                            } else {
                                format!("Update available: v{new} (current v{current})")
                            });
                            let btn_label = match (is_ready, is_fr) {
                                (true, true) => "Installer et redémarrer",
                                (true, false) => "Install & Restart",
                                (false, true) => "Ouvrir la page de la version",
                                (false, false) => "Open Release Page",
                            };
                            let action_btn = gtk4::Button::with_label(btn_label);
                            action_btn.add_css_class(if is_ready {
                                "openscreen-update-btn"
                            } else {
                                "openscreen-cta-btn"
                            });
                            let close_cb = Rc::clone(&on_close);
                            let install_cb = Rc::clone(&on_install);
                            action_btn.connect_clicked(move |_| {
                                close_cb();
                                install_cb(prepared.clone());
                            });
                            lbox.append(&action_btn);
                            apply_interactive_cursors(&lbox);
                            lbox.set_visible(true);
                        }
                        Ok(None) => {
                            let current = env!("CARGO_PKG_VERSION");
                            lbl.set_text(&if is_fr {
                                format!("OpenScreen est à jour (v{current}).")
                            } else {
                                format!("You are up to date (v{current}).")
                            });
                        }
                        Err(e) => {
                            lbl.set_text(&if is_fr {
                                format!("Recherche de mises à jour impossible : {e}")
                            } else {
                                format!("Could not check for updates: {e}")
                            });
                        }
                    }
                }
                gtk4::glib::ControlFlow::Break
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => gtk4::glib::ControlFlow::Continue,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                if let Some(ref tr) = tracking {
                    tr.in_flight.set(false);
                }
                gtk4::glib::ControlFlow::Break
            }
        }
    });
}

pub fn present_update_check_dialog(
    anchor: &impl IsA<gtk4::Widget>,
    catalog: &LocaleCatalog,
    install_channel: InstallChannel,
) {
    let dialog = adw::Dialog::new();
    dialog.set_title(&catalog.t_or("common.actions.checkForUpdates", "Check for Updates"));
    dialog.set_content_width(380);

    let d_weak = dialog.downgrade();
    let on_close: Rc<dyn Fn()> = Rc::new(move || {
        if let Some(d) = d_weak.upgrade() {
            d.close();
        }
    });
    let parts = build_update_check_card(catalog, Rc::clone(&on_close));

    let anchor_widget: &gtk4::Widget = anchor.upcast_ref();
    let anchor_weak = anchor_widget.downgrade();
    let cat_clone = catalog.clone();
    let on_install: Rc<dyn Fn(openscreen_app::updater::PreparedUpdate)> =
        Rc::new(move |prepared| {
            if let Some(w) = anchor_weak.upgrade() {
                trigger_linux_update_install(&w, &cat_clone, install_channel, &prepared);
            } else {
                open_external_url(&prepared.release_url);
            }
        });
    start_update_check_poll(
        &parts,
        catalog,
        install_channel,
        on_close,
        on_install,
        None,
    );

    dialog.set_child(Some(&parts.card));
    dialog.present(Some(anchor));
}

fn build_standalone_update_check_window_parts(
    app: &adw::Application,
    catalog: &LocaleCatalog,
) -> (gtk4::Window, UpdateCheckCardParts, Rc<dyn Fn()>) {
    let title = catalog.t_or("common.actions.checkForUpdates", "Check for Updates");
    let window = build_standalone_dialog_window(app, &title, STANDALONE_UPDATE_CHECK_WINDOW_NAME);
    let win_weak = window.downgrade();
    let on_close: Rc<dyn Fn()> = Rc::new(move || {
        if let Some(w) = win_weak.upgrade() {
            w.close();
        }
    });
    let parts = build_update_check_card(catalog, Rc::clone(&on_close));
    window.set_child(Some(&parts.card));
    (window, parts, on_close)
}

pub fn build_standalone_update_check_window(
    app: &adw::Application,
    catalog: &LocaleCatalog,
    _install_channel: InstallChannel,
) -> gtk4::Window {
    let (window, _, _) = build_standalone_update_check_window_parts(app, catalog);
    window
}

pub fn present_standalone_update_check_window(
    app: &adw::Application,
    catalog: &LocaleCatalog,
    install_channel: InstallChannel,
    quit_guard: Option<UpdateQuitGuard>,
) -> gtk4::Window {
    let is_fr = catalog.locale.starts_with("fr");
    if let Some(existing) =
        find_visible_standalone_window(app, STANDALONE_UPDATE_CHECK_WINDOW_NAME)
    {
        let existing_slot = STANDALONE_UPDATE_CHECK_SLOT.with(|cell| {
            let borrow = cell.borrow();
            let slot = borrow.as_ref()?;
            let tracked_win = slot.window.upgrade()?;
            if tracked_win != existing {
                return None;
            }
            Some((
                slot.parts.clone(),
                Rc::clone(&slot.on_close),
                Rc::clone(&slot.in_flight),
                Rc::clone(&slot.generation),
            ))
        });

        if let Some((parts, on_close, in_flight, generation)) = existing_slot {
            if in_flight.get() {
                existing.present();
                return existing;
            }
            // Previous check reached a terminal result (up-to-date, error, or available):
            // reset the card and start a fresh check instead of leaving stale feedback on screen.
            let next_gen = generation.get().wrapping_add(1);
            generation.set(next_gen);
            in_flight.set(true);
            parts.status_lbl.set_text(checking_updates_label(is_fr));
            clear_widget_children(&parts.link_box);
            parts.link_box.set_visible(false);
            let app_clone = app.clone();
            let cat_clone = catalog.clone();
            let on_install: Rc<dyn Fn(openscreen_app::updater::PreparedUpdate)> =
                Rc::new(move |prepared| {
                    trigger_standalone_linux_update_install(
                        &app_clone,
                        &cat_clone,
                        install_channel,
                        &prepared,
                        quit_guard.clone(),
                    );
                });
            start_update_check_poll(
                &parts,
                catalog,
                install_channel,
                on_close,
                on_install,
                Some(UpdateCheckPollTracking {
                    in_flight,
                    generation,
                    expected_gen: next_gen,
                }),
            );
            existing.present();
            return existing;
        }
        // Fallback if an untracked standalone check window was open: close it and create a fresh one.
        existing.close();
    }
    let (window, parts, on_close) = build_standalone_update_check_window_parts(app, catalog);
    let in_flight = Rc::new(Cell::new(true));
    let generation = Rc::new(Cell::new(1u64));
    STANDALONE_UPDATE_CHECK_SLOT.with(|cell| {
        *cell.borrow_mut() = Some(StandaloneUpdateCheckSlot {
            window: window.downgrade(),
            parts: parts.clone(),
            on_close: Rc::clone(&on_close),
            in_flight: Rc::clone(&in_flight),
            generation: Rc::clone(&generation),
        });
    });
    let app_clone = app.clone();
    let cat_clone = catalog.clone();
    let on_install: Rc<dyn Fn(openscreen_app::updater::PreparedUpdate)> =
        Rc::new(move |prepared| {
            trigger_standalone_linux_update_install(
                &app_clone,
                &cat_clone,
                install_channel,
                &prepared,
                quit_guard.clone(),
            );
        });
    start_update_check_poll(
        &parts,
        catalog,
        install_channel,
        on_close,
        on_install,
        Some(UpdateCheckPollTracking {
            in_flight,
            generation,
            expected_gen: 1,
        }),
    );
    window.present();
    window
}
