//! The menus of the codex: choosing a binder, adding an entry, and changing an
//! entry's kind, where it belongs and the rest.

use super::*;

impl CodexScreen {
    pub(super) fn render_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (menu, at) = self.menu?;
        let theme = theme::theme(cx);
        let mut list = crate::ui::menu(&theme)
            .id("codex-menu")
            .occlude()
            .on_mouse_down_out(cx.listener(|screen, event: &MouseDownEvent, _, cx| {
                screen.menu = None;
                screen.menu_closed_at = Some(event.position);
                cx.notify();
            }));
        let binders: Vec<String> = self
            .library
            .binders
            .iter()
            .map(|(b, _)| b.clone())
            .collect();
        match menu {
            Menu::Binder | Menu::Scope => {
                let current = match menu {
                    Menu::Binder => self.binder.clone(),
                    _ => self.sheet.as_ref().and_then(|s| s.scope.clone()),
                };
                let choices = std::iter::once(None).chain(binders.into_iter().map(Some));
                for (i, choice) in choices.enumerate() {
                    let label = match (&choice, menu) {
                        (None, Menu::Binder) => "Shared only".to_string(),
                        (None, _) => "Shared by every binder".to_string(),
                        (Some(b), Menu::Binder) => b.clone(),
                        (Some(b), _) => format!("{b} only"),
                    };
                    let mark = if choice == current { "✓" } else { "" };
                    list = list.child(
                        crate::ui::menu_item(i, label, mark, false, &theme).on_click(cx.listener(
                            move |screen, _, _, cx| {
                                if menu == Menu::Binder {
                                    screen.switch_binder(choice.clone(), cx);
                                } else {
                                    screen.menu = None;
                                    if let Some(sheet) = &mut screen.sheet {
                                        sheet.scope = choice.clone();
                                    }
                                    cx.notify();
                                }
                            },
                        )),
                    );
                }
            }
            Menu::New | Menu::Kind => {
                let current = self.sheet.as_ref().map(|s| s.kind);
                for (i, (kind, label, ..)) in KINDS.iter().enumerate() {
                    let kind = *kind;
                    let (text, mark) = if menu == Menu::New {
                        (format!("New {}", label.to_lowercase()), "")
                    } else {
                        (
                            label.to_string(),
                            if current == Some(kind) { "✓" } else { "" },
                        )
                    };
                    list = list.child(crate::ui::menu_item(i, text, mark, false, &theme).on_click(
                        cx.listener(move |screen, _, window, cx| {
                            if menu == Menu::New {
                                screen.start_new(kind, window, cx);
                            } else {
                                screen.set_kind(kind, window, cx);
                            }
                        }),
                    ));
                }
            }
            Menu::More => {
                let Some(sheet) = &self.sheet else {
                    return None;
                };
                let tick = |on: bool| if on { "✓" } else { "" };
                let found = sheet.match_mode != MatchMode::Off;
                let then = |next: Menu| {
                    cx.listener(
                        move |screen: &mut Self,
                              _: &gpui::ClickEvent,
                              _: &mut Window,
                              cx: &mut Context<Self>| {
                            screen.menu = Some((next, at));
                            cx.notify();
                        },
                    )
                };
                list = list
                    .w(px(240.))
                    .child(
                        crate::ui::menu_item(
                            "more-kind",
                            "Kind",
                            kind_info(sheet.kind).0,
                            false,
                            &theme,
                        )
                        .on_click(then(Menu::Kind)),
                    )
                    .child(
                        crate::ui::menu_item(
                            "more-scope",
                            "Shared with",
                            if sheet.scope.is_some() {
                                "This binder"
                            } else {
                                "Every binder"
                            },
                            false,
                            &theme,
                        )
                        .on_click(then(Menu::Scope)),
                    )
                    .child(crate::ui::menu_rule(&theme))
                    .child(
                        crate::ui::menu_item(
                            "more-recognise",
                            "Find in the writing",
                            tick(found),
                            false,
                            &theme,
                        )
                        .on_click(cx.listener(|screen, _, _, cx| {
                            if let Some(sheet) = &mut screen.sheet {
                                sheet.match_mode = if sheet.match_mode == MatchMode::Off {
                                    MatchMode::CaseSensitive
                                } else {
                                    MatchMode::Off
                                };
                            }
                            cx.notify();
                        })),
                    )
                    .when(found, |list| {
                        list.child(
                            crate::ui::menu_item(
                                "more-capitals",
                                "Match capitals exactly",
                                tick(sheet.match_mode == MatchMode::CaseSensitive),
                                false,
                                &theme,
                            )
                            .on_click(cx.listener(
                                |screen, _, _, cx| {
                                    if let Some(sheet) = &mut screen.sheet {
                                        sheet.match_mode = match sheet.match_mode {
                                            MatchMode::CaseSensitive => MatchMode::Insensitive,
                                            _ => MatchMode::CaseSensitive,
                                        };
                                    }
                                    cx.notify();
                                },
                            )),
                        )
                    })
                    .child(
                        crate::ui::menu_item(
                            "more-pinned",
                            "Always tell the companion",
                            tick(sheet.pinned),
                            false,
                            &theme,
                        )
                        .on_click(cx.listener(|screen, _, _, cx| {
                            if let Some(sheet) = &mut screen.sheet {
                                sheet.pinned = !sheet.pinned;
                            }
                            cx.notify();
                        })),
                    );
                if sheet.path.is_some() {
                    list = list.child(crate::ui::menu_rule(&theme)).child(
                        crate::ui::menu_item("delete-entry", "Delete entry…", "", true, &theme)
                            .on_click(cx.listener(|screen, _, _, cx| {
                                screen.menu = None;
                                if let Some(sheet) = &mut screen.sheet {
                                    sheet.confirming = true;
                                }
                                cx.notify();
                            })),
                    );
                }
            }
        }
        let anchor = match menu {
            Menu::New | Menu::More | Menu::Kind | Menu::Scope => gpui::Anchor::TopRight,
            _ => gpui::Anchor::TopLeft,
        };
        Some(
            deferred(
                anchored()
                    .anchor(anchor)
                    .position(at + point(px(0.), px(14.)))
                    .snap_to_window_with_margin(px(8.))
                    .child(list),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    pub(super) fn opens(
        element: gpui::Stateful<gpui::Div>,
        menu: Menu,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        element.cursor_pointer().on_mouse_down(
            MouseButton::Left,
            cx.listener(move |screen, event: &MouseDownEvent, _, cx| {
                screen.toggle_menu(menu, event.position, cx);
            }),
        )
    }
}
