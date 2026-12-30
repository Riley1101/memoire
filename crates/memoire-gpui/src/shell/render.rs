//! The window, drawn: the desk, the library panel and whichever screen and
//! overlays are showing.

use super::*;

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme::theme(cx);
        let c = theme.colors();
        let store = cx.global::<Store>();
        let binder = self.home.read(cx).dir().map(str::to_string);
        let (place, docked) = match &self.writing {
            Some(_) => (
                Place::Writing(self.open_name.as_deref().unwrap_or_default()),
                library::docked_beside_writing(store, window),
            ),
            None => (
                match self.page {
                    Some(Page::Trash { .. }) => Place::Trash,
                    Some(Page::Codex { .. }) => Place::Codex,
                    Some(Page::Settings(_)) | None => Place::Home(binder.as_deref()),
                },
                window.viewport_size().width >= px(library::DOCK_WIDTH),
            ),
        };
        if self.writing.is_none() {
            window.set_window_title("Memoire");
        }
        let history = self
            .history
            .as_ref()
            .filter(|_| !self.focus_mode)
            .map(|(panel, _)| panel.clone());
        let own_sidebar = self.writing.is_none()
            && matches!(self.page, Some(Page::Settings(_) | Page::Codex { .. }));
        let docked = docked && self.history.is_none() && !self.focus_mode && !own_sidebar;
        #[cfg(feature = "desktop")]
        let sync = crate::sync::sync(cx).map(|sync| sync.read(cx).target());
        #[cfg(not(feature = "desktop"))]
        let sync = None;
        let palette_key = crate::keymap::hint(&OpenPalette, cx).unwrap_or_default();
        let sidebar = docked.then(|| {
            library::sidebar(library::Sidebar {
                library: &self.library,
                theme: &theme,
                store,
                place,
                ui: &self.sidebar,
                sync: sync.clone(),
                shell: cx.weak_entity(),
                palette_key: &palette_key,
            })
        });
        let sheet = self.library_sheet_open(store, window).then(|| {
            div()
                .id("library-sheet")
                .absolute()
                .inset_0()
                .flex()
                .p(px(12.))
                .bg(crate::ui::mix(gpui::black(), 18.))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|shell, _, window, cx| shell.toggle_library(window, cx)),
                )
                .child(
                    library::sidebar(library::Sidebar {
                        library: &self.library,
                        theme: &theme,
                        store,
                        place,
                        ui: &self.sidebar,
                        sync,
                        shell: cx.weak_entity(),
                        palette_key: &palette_key,
                    })
                    .occlude(),
                )
        });
        let side = self.render_side(&theme, window, cx);
        let (side_sheet, side) = if self.side_floats(store, window) {
            (side.filter(|_| self.side_sheet_open(store, window)), None)
        } else {
            (None, side)
        };
        let side_sheet = side_sheet.map(|panel| {
            div()
                .id("side-sheet")
                .absolute()
                .inset_0()
                .flex()
                .justify_end()
                .p(px(12.))
                .bg(crate::ui::mix(gpui::black(), 18.))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|shell, _, window, cx| shell.close_side(window, cx)),
                )
                .child(div().h_full().occlude().child(panel))
        });
        let screen = match (&self.writing, &self.page) {
            (Some(screen), _) => screen.clone().into_any_element(),
            (None, Some(Page::Settings(settings))) => settings.clone().into_any_element(),
            (None, Some(Page::Trash { screen: trash, .. })) => trash.clone().into_any_element(),
            (None, Some(Page::Codex { screen: codex, .. })) => codex.clone().into_any_element(),
            (None, None) => self.home.clone().into_any_element(),
        };

        let palette = self.palette.as_ref().map(|(palette, _)| {
            div()
                .id("scrim")
                .absolute()
                .inset_0()
                .flex()
                .justify_center()
                .items_start()
                .pt(window.viewport_size().height * 0.14)
                .bg(crate::ui::mix(gpui::black(), 18.))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|shell, _, window, cx| shell.close_palette(window, cx)),
                )
                .child(palette.clone())
        });

        let export = self.export.as_ref().map(|(dialog, _)| {
            scrim("export-scrim")
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|shell, _, window, cx| {
                        let dialog = shell.export.as_ref().map(|(d, _)| d.clone());
                        if let Some(dialog) = dialog {
                            dialog.update(cx, crate::export_dialog::ExportDialog::dismiss);
                        } else {
                            shell.close_export(window, cx);
                        }
                    }),
                )
                .child(dialog.clone())
        });

        let shortcuts = self.shortcuts.as_ref().map(|(sheet, _)| {
            scrim("shortcuts-scrim")
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|shell, _, window, cx| shell.close_shortcuts(window, cx)),
                )
                .child(sheet.clone())
        });

        let import = self.import.as_ref().map(|(dialog, _)| {
            let dialog = dialog.clone();
            scrim("import-scrim")
                .on_mouse_down(MouseButton::Left, {
                    let dialog = dialog.clone();
                    move |_, _, cx| dialog.update(cx, crate::import_dialog::ImportDialog::dismiss)
                })
                .child(dialog)
        });

        let tidy = self.tidy.as_ref().map(|(dialog, _)| {
            scrim("tidy-scrim")
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|shell, _, window, cx| shell.close_tidy(window, cx)),
                )
                .child(dialog.clone())
        });

        let desk = div();
        #[cfg(feature = "desktop")]
        let desk = desk.on_action(cx.listener(|shell, _: &ToggleAssistant, window, cx| {
            shell.close_palette(window, cx);
            shell.toggle_assistant(window, cx);
        }));
        desk.key_context("Shell")
            .on_action(cx.listener(|shell, _: &OpenPalette, window, cx| {
                if shell.palette.is_some() {
                    shell.close_palette(window, cx);
                } else {
                    shell.open_palette(window, cx);
                }
            }))
            .on_action(cx.listener(|shell, _: &GoHome, window, cx| {
                shell.close_palette(window, cx);
                shell.go_home(None, window, cx);
            }))
            .on_action(cx.listener(|shell, _: &GoBack, window, cx| {
                shell.close_palette(window, cx);
                shell.go_back(window, cx);
            }))
            .on_action(cx.listener(|shell, _: &GoForward, window, cx| {
                shell.close_palette(window, cx);
                shell.go_forward(window, cx);
            }))
            .on_action(cx.listener(|shell, _: &ToggleHistory, window, cx| {
                shell.toggle_history(window, cx);
            }))
            .on_action(cx.listener(|shell, _: &ToggleLibrary, window, cx| {
                shell.toggle_library(window, cx);
            }))
            .capture_action(cx.listener(|shell, _: &Escape, window, cx| {
                if shell.writing.is_none() && shell.library_sheet_open(cx.global::<Store>(), window)
                {
                    shell.toggle_library(window, cx);
                    cx.stop_propagation();
                }
            }))
            .on_action(cx.listener(|shell, _: &Escape, window, cx| {
                if shell.focus_mode {
                    shell.set_focus_mode(false, window, cx);
                } else if shell.library_sheet_open(cx.global::<Store>(), window) {
                    shell.toggle_library(window, cx);
                } else if shell.side_sheet_open(cx.global::<Store>(), window) {
                    shell.close_side(window, cx);
                } else {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|shell, _: &Export, window, cx| {
                shell.close_palette(window, cx);
                shell.open_export(window, cx);
            }))
            .on_action(cx.listener(|shell, _: &Import, window, cx| {
                shell.open_import(Vec::new(), window, cx);
            }))
            .on_action(|_: &LargerText, _, cx| theme::step_font_size(2., cx))
            .on_action(|_: &SmallerText, _, cx| theme::step_font_size(-2., cx))
            .on_action(|_: &ResetText, _, cx| theme::reset_font_size(cx))
            .on_action(cx.listener(|shell, _: &CloseWriting, window, cx| {
                shell.close_palette(window, cx);
                shell.close_writing(window, cx);
            }))
            .on_action(cx.listener(|shell, _: &OpenSettings, window, cx| {
                shell.close_palette(window, cx);
                shell.open_settings(window, cx);
            }))
            .on_action(cx.listener(|shell, _: &OpenAiSettings, window, cx| {
                shell.close_palette(window, cx);
                shell.open_ai_settings(window, cx);
            }))
            .on_action(cx.listener(|shell, _: &ShowShortcuts, window, cx| {
                shell.open_shortcuts(window, cx);
            }))
            .on_action(cx.listener(|shell, _: &PreviousVersion, window, cx| {
                shell.step_version(false, window, cx);
            }))
            .on_action(cx.listener(|shell, _: &NextVersion, window, cx| {
                shell.step_version(true, window, cx);
            }))
            .on_action(cx.listener(|shell, _: &PreviousWriting, window, cx| {
                shell.close_palette(window, cx);
                shell.step_writing(false, window, cx);
            }))
            .on_action(cx.listener(|shell, _: &NextWriting, window, cx| {
                shell.close_palette(window, cx);
                shell.step_writing(true, window, cx);
            }))
            .on_action(cx.listener(|shell, _: &ToggleBook, window, cx| {
                shell.close_palette(window, cx);
                shell.toggle_book(window, cx);
            }))
            .on_action(cx.listener(|shell, _: &ToggleFocusMode, window, cx| {
                let on = !shell.focus_mode;
                shell.set_focus_mode(on, window, cx);
            }))
            .on_action(
                cx.listener(|shell, _: &ToggleScene, window, cx| shell.toggle_scene(window, cx)),
            )
            .on_action(cx.listener(|shell, _: &ToggleSidePanel, window, cx| {
                shell.toggle_side_panel(window, cx);
            }))
            .on_action(cx.listener(|shell, _: &NewWriting, window, cx| {
                shell.close_palette(window, cx);
                let target = match &shell.open_name {
                    Some(name) => memoire_core::name::dir(name).to_string(),
                    None => shell.home.read(cx).dir().unwrap_or_default().to_string(),
                };
                shell.create(&target, "Untitled", window, cx);
            }))
            .on_action(cx.listener(|shell, _: &NewScreenplay, window, cx| {
                shell.close_palette(window, cx);
                let target = match &shell.open_name {
                    Some(name) => memoire_core::name::dir(name).to_string(),
                    None => shell.home.read(cx).dir().unwrap_or_default().to_string(),
                };
                shell.create_screenplay(&target, window, cx);
            }))
            .relative()
            .size_full()
            .flex()
            .gap(px(12.))
            .p(px(12.))
            .bg(c.frame)
            .font_family(theme::system_ui())
            .text_size(px(13.))
            .text_color(c.foreground)
            .children(sidebar)
            .children(history)
            .child(screen)
            .children(side)
            .children(sheet)
            .children(side_sheet)
            .children(palette)
            .children(export)
            .children(import)
            .children(tidy)
            .children(shortcuts)
            .child(self.toasts.clone())
    }
}

pub(super) fn scrim(id: &'static str) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .absolute()
        .inset_0()
        .flex()
        .justify_center()
        .items_center()
        .p(px(24.))
        .bg(crate::ui::mix(gpui::black(), 18.))
}
