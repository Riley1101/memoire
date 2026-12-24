//! The menu bar. macOS shows it (and without it there's no ⌘Q, no Edit
//! menu for dictation and services, no Hide); elsewhere the window's own
//! bars carry everything, so it's set but not drawn.

use gpui::{App, Menu, MenuItem, OsAction, actions};

use crate::editor;
use crate::shell;

actions!(
    app,
    [
        /// Saves the open writing and quits, publishing first if sync asks.
        Quit,
        Hide,
        HideOthers,
        ShowAll,
    ]
);

pub fn init(cx: &mut App) {
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    set(cx);
}

/// Sets the menu bar, again whenever a setting changes what it lists.
pub fn set(cx: &mut App) {
    let screenplays = cx
        .try_global::<crate::store::Store>()
        .is_some_and(|store| store.screenplays());
    let file = [
        Some(MenuItem::action("New Writing", shell::NewWriting)),
        screenplays.then(|| MenuItem::action("New Screenplay", shell::NewScreenplay)),
        Some(MenuItem::separator()),
        Some(MenuItem::action("Import…", shell::Import)),
        Some(MenuItem::action("Export…", shell::Export)),
        Some(MenuItem::separator()),
        Some(MenuItem::action("Save", editor::Save)),
        Some(MenuItem::action("Close Writing", shell::CloseWriting)),
    ];
    cx.set_menus([
        Menu::new("Memoire").items([
            MenuItem::action("Settings…", shell::OpenSettings),
            MenuItem::separator(),
            MenuItem::action("Hide Memoire", Hide),
            MenuItem::action("Hide Others", HideOthers),
            MenuItem::action("Show All", ShowAll),
            MenuItem::separator(),
            MenuItem::action("Quit Memoire", Quit),
        ]),
        Menu::new("File").items(file.into_iter().flatten()),
        Menu::new("Edit").items([
            MenuItem::os_action("Undo", editor::Undo, OsAction::Undo),
            MenuItem::os_action("Redo", editor::Redo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::os_action("Cut", editor::Cut, OsAction::Cut),
            MenuItem::os_action("Copy", editor::Copy, OsAction::Copy),
            MenuItem::os_action("Paste", editor::Paste, OsAction::Paste),
            MenuItem::action("Paste as Plain Text", editor::PastePlain),
            MenuItem::os_action("Select All", editor::SelectAll, OsAction::SelectAll),
            MenuItem::separator(),
            MenuItem::action("Find…", crate::find_bar::OpenFind),
            MenuItem::action("Find and Replace…", crate::find_bar::OpenReplace),
        ]),
        Menu::new("View").items([
            MenuItem::action("Library", shell::ToggleLibrary),
            MenuItem::action("Scene Panel", shell::ToggleScene),
            MenuItem::action("Focus Mode", shell::ToggleFocusMode),
            MenuItem::separator(),
            MenuItem::action("Larger Text", shell::LargerText),
            MenuItem::action("Smaller Text", shell::SmallerText),
            MenuItem::action("Actual Size", shell::ResetText),
            MenuItem::separator(),
            MenuItem::action("Command Menu", shell::OpenPalette),
        ]),
        Menu::new("Help").items([MenuItem::action("Keyboard Shortcuts", shell::ShowShortcuts)]),
    ]);
}
