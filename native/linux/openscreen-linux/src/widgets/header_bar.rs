//! `AdwHeaderBar` with `Media` / `Edit` / `Rec` mode switcher, Dark/Light `AdwStyleManager`,
//! 18-locale dropdown, Undo/Redo, Save, Export, and Preferences triggers.

use std::cell::RefCell;
use std::rc::Rc;

use gtk4::prelude::*;
use libadwaita as adw;

use crate::i18n::{apply_gtk_locale_direction, locale_display_name, LocaleCatalog, SUPPORTED_LOCALES};
use crate::theme::{apply_adwaita_theme, ThemeMode};
use crate::ui_state::EditorMode;

pub struct HeaderBarCallbacks {
    pub on_mode_change: Rc<dyn Fn(EditorMode)>,
    pub on_theme_toggle: Rc<dyn Fn(ThemeMode)>,
    pub on_locale_change: Rc<dyn Fn(String)>,
    pub on_toggle_chat: Rc<dyn Fn(bool)>,
    pub on_save: Rc<dyn Fn()>,
    pub on_undo: Rc<dyn Fn()>,
    pub on_redo: Rc<dyn Fn()>,
    pub on_export: Rc<dyn Fn()>,
    pub on_open_preferences: Rc<dyn Fn()>,
}

pub struct HeaderBarWidget {
    pub bar: adw::HeaderBar,
    pub mode_media_btn: gtk4::ToggleButton,
    pub mode_edit_btn: gtk4::ToggleButton,
    pub mode_rec_btn: gtk4::ToggleButton,
    pub chat_toggle_btn: gtk4::ToggleButton,
    pub undo_btn: gtk4::Button,
    pub redo_btn: gtk4::Button,
    pub theme_btn: gtk4::Button,
    pub locale_dropdown: gtk4::DropDown,
    pub title_label: gtk4::Label,
    pub dirty_badge: gtk4::Label,
    pub export_btn: gtk4::Button,
    pub prefs_btn: gtk4::Button,
}

impl HeaderBarWidget {
    pub fn new(
        title: &str,
        initial_theme: ThemeMode,
        initial_locale: &LocaleCatalog,
        callbacks: HeaderBarCallbacks,
    ) -> Self {
        let bar = adw::HeaderBar::new();
        bar.add_css_class("openscreen-header");

        let chat_toggle_btn = gtk4::ToggleButton::new();
        chat_toggle_btn.set_icon_name("sidebar-show-symbolic");
        chat_toggle_btn.set_active(true);
        chat_toggle_btn.set_tooltip_text(Some(&initial_locale.t("editor.topbar.toggleChatPanel")));
        {
            let cb = Rc::clone(&callbacks.on_toggle_chat);
            chat_toggle_btn.connect_toggled(move |btn| cb(btn.is_active()));
        }
        bar.pack_start(&chat_toggle_btn);

        let save_btn = gtk4::Button::from_icon_name("document-save-symbolic");
        save_btn.set_tooltip_text(Some("Save"));
        {
            let cb = Rc::clone(&callbacks.on_save);
            save_btn.connect_clicked(move |_| cb());
        }
        bar.pack_start(&save_btn);

        let undo_btn = gtk4::Button::from_icon_name("edit-undo-symbolic");
        undo_btn.set_tooltip_text(Some("Undo (Ctrl+Z)"));
        undo_btn.set_sensitive(false);
        {
            let cb = Rc::clone(&callbacks.on_undo);
            undo_btn.connect_clicked(move |_| cb());
        }
        bar.pack_start(&undo_btn);

        let redo_btn = gtk4::Button::from_icon_name("edit-redo-symbolic");
        redo_btn.set_tooltip_text(Some("Redo (Ctrl+Shift+Z)"));
        redo_btn.set_sensitive(false);
        {
            let cb = Rc::clone(&callbacks.on_redo);
            redo_btn.connect_clicked(move |_| cb());
        }
        bar.pack_start(&redo_btn);

        let title_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let title_label = gtk4::Label::new(Some(title));
        title_label.add_css_class("heading");
        let dirty_badge = gtk4::Label::new(Some(&initial_locale.t("editor.topbar.saved")));
        dirty_badge.add_css_class("caption");
        dirty_badge.add_css_class("openscreen-muted");

        let mode_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        mode_box.add_css_class("linked");
        let mode_media_btn = gtk4::ToggleButton::with_label(&initial_locale.t("editor.topbar.modes.media"));
        let mode_edit_btn = gtk4::ToggleButton::with_label(&initial_locale.t("editor.topbar.modes.edit"));
        let mode_rec_btn = gtk4::ToggleButton::with_label(&initial_locale.t("editor.topbar.modes.rec"));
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

        title_box.append(&title_label);
        title_box.append(&dirty_badge);
        title_box.append(&mode_box);
        bar.set_title_widget(Some(&title_box));

        // Right side: Locale (18 locales), Theme toggle, Preferences, Export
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
        bar.pack_end(&locale_dropdown);

        let export_btn = gtk4::Button::with_label(&initial_locale.t("editor.topbar.export"));
        export_btn.add_css_class("suggested-action");
        {
            let cb = Rc::clone(&callbacks.on_export);
            export_btn.connect_clicked(move |_| cb());
        }
        bar.pack_end(&export_btn);

        let prefs_btn = gtk4::Button::from_icon_name("preferences-system-symbolic");
        prefs_btn.set_tooltip_text(Some(&initial_locale.t("editor.providerSettings.title")));
        {
            let cb = Rc::clone(&callbacks.on_open_preferences);
            prefs_btn.connect_clicked(move |_| cb());
        }
        bar.pack_end(&prefs_btn);

        let theme_state = Rc::new(RefCell::new(initial_theme));
        let theme_btn = gtk4::Button::from_icon_name(match initial_theme {
            ThemeMode::Dark => "weather-clear-night-symbolic",
            ThemeMode::Light => "weather-clear-symbolic",
        });
        {
            let st = Rc::clone(&theme_state);
            let cb = Rc::clone(&callbacks.on_theme_toggle);
            theme_btn.connect_clicked(move |btn| {
                let next = {
                    let mut cur = st.borrow_mut();
                    *cur = match *cur {
                        ThemeMode::Dark => ThemeMode::Light,
                        ThemeMode::Light => ThemeMode::Dark,
                    };
                    *cur
                };
                btn.set_icon_name(match next {
                    ThemeMode::Dark => "weather-clear-night-symbolic",
                    ThemeMode::Light => "weather-clear-symbolic",
                });
                let _ = apply_adwaita_theme(next);
                cb(next);
            });
        }
        bar.pack_end(&theme_btn);

        Self {
            bar,
            mode_media_btn,
            mode_edit_btn,
            mode_rec_btn,
            chat_toggle_btn,
            undo_btn,
            redo_btn,
            theme_btn,
            locale_dropdown,
            title_label,
            dirty_badge,
            export_btn,
            prefs_btn,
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
        self.export_btn
            .set_label(&catalog.t("editor.topbar.export"));
        self.dirty_badge.set_label(&catalog.t(if dirty {
            "editor.topbar.unsaved"
        } else {
            "editor.topbar.saved"
        }));
    }
}
