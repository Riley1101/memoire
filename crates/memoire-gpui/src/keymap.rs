//! Every key the app answers to, in one place, and how a key is written for
//! the writer: in tooltips, the command menu and the shortcuts screen. The
//! labels are read back from these bindings, so a hint can't drift from the
//! key that does the thing.
//!
//! The keys follow each platform's own conventions: the macOS Human
//! Interface Guidelines on a Mac, the GNOME HIG and Windows' on the others
//! (Ctrl+Home for the start of the document, Ctrl+, for settings, F3 for the
//! next match on Windows, Ctrl+? for the shortcuts).

use gpui::{Action, App, KeyBinding, Modifiers};

use crate::editor;
use crate::find_bar;
use crate::ui::field;
#[cfg(feature = "desktop")]
use crate::{home, shell, trash};

const MAC: bool = cfg!(target_os = "macos");
const WINDOWS: bool = cfg!(target_os = "windows");

/// Binds every key. Within a context the first binding of an action is the
/// one its hint shows; later ones are alternatives.
pub fn bind(cx: &mut App) {
    let mut keys = Vec::new();
    macro_rules! keys {
        ($context:expr; $(($mac:expr, $other:expr, $action:expr)),* $(,)?) => {
            $(key(&mut keys, $mac, $other, $action, $context);)*
        };
    }

    #[cfg(feature = "desktop")]
    {
        // Anywhere in the window.
        keys!("Shell";
            ("cmd-k", "ctrl-k", shell::OpenPalette),
            ("cmd-shift-p", "ctrl-shift-p", shell::OpenPalette),
            // Ctrl+? is Ctrl+Shift+/; Linux reports it as `?`.
            ("cmd-?", "ctrl-?", shell::ShowShortcuts),
            ("cmd-shift-/", "ctrl-shift-/", shell::ShowShortcuts),
            ("cmd-/", "ctrl-/", shell::ShowShortcuts),
            ("cmd-,", "ctrl-,", shell::OpenSettings),
            ("cmd-n", "ctrl-n", shell::NewWriting),
            ("cmd-shift-h", "ctrl-shift-h", shell::GoHome),
            ("", "alt-home", shell::GoHome),
            ("cmd-[", "alt-left", shell::GoBack),
            ("", "alt-up", shell::GoBack),
            ("cmd-w", "ctrl-w", shell::CloseWriting),
            ("cmd-\\", "ctrl-\\", shell::ToggleLibrary),
            ("ctrl-cmd-s", "f9", shell::ToggleLibrary),
            ("cmd-alt-shift-h", "ctrl-alt-shift-h", shell::ToggleHistory),
            ("cmd-alt-z", "ctrl-alt-z", shell::PreviousVersion),
            ("cmd-alt-shift-z", "ctrl-alt-shift-z", shell::NextVersion),
            ("cmd-shift-o", "ctrl-shift-o", shell::ToggleScene),
            ("cmd-.", "ctrl-.", shell::ToggleFocusMode),
            ("cmd-shift-e", "ctrl-shift-e", shell::Export),
            ("cmd-shift-i", "ctrl-shift-i", shell::Import),
            // ⌘= is ⌘+ without Shift, as browsers take it.
            ("cmd-+", "ctrl-+", shell::LargerText),
            ("cmd-=", "ctrl-=", shell::LargerText),
            ("cmd--", "ctrl--", shell::SmallerText),
            ("cmd-0", "ctrl-0", shell::ResetText),
            ("escape", "escape", shell::Escape),
        );

        // Home and the binders' folders and pages.
        keys!("Home";
            ("left", "left", home::SelectLeft),
            ("right", "right", home::SelectRight),
            ("up", "up", home::SelectUp),
            ("down", "down", home::SelectDown),
            ("enter", "enter", home::OpenSelected),
            ("cmd-shift-n", "ctrl-shift-n", home::NewFolder),
            ("cmd-up", "alt-up", home::ParentFolder),
            ("backspace", "backspace", home::ParentFolder),
            ("f2", "f2", home::RenameSelected),
            ("cmd-backspace", "delete", home::MoveToTrash),
            ("delete", "", home::MoveToTrash),
        );
    }

    // The open writing, wherever the focus is in it.
    keys!("Writing";
        ("cmd-f", "ctrl-f", find_bar::OpenFind),
        ("cmd-alt-f", "ctrl-h", find_bar::OpenReplace),
        ("cmd-g", "ctrl-g", find_bar::FindNext),
        ("", if WINDOWS { "f3" } else { "" }, find_bar::FindNext),
        ("cmd-shift-g", "ctrl-shift-g", find_bar::FindPrevious),
        ("", if WINDOWS { "shift-f3" } else { "" }, find_bar::FindPrevious),
    );
    keys!("FindBar";
        ("shift-enter", "shift-enter", find_bar::FindPrevious),
        ("cmd-enter", "ctrl-enter", find_bar::ReplaceAll),
        ("alt-c", "alt-c", find_bar::ToggleCase),
        ("alt-w", "alt-w", find_bar::ToggleWholeWord),
        ("alt-r", "alt-r", find_bar::ToggleRegex),
        // The fields keep no history of their own: ⌘Z undoes in the writing,
        // so a Replace all can be taken back without leaving the bar.
        ("cmd-z", "ctrl-z", editor::Undo),
        ("cmd-shift-z", "ctrl-shift-z", editor::Redo),
        ("", "ctrl-y", editor::Redo),
    );

    keys!("Editor";
        ("backspace", "backspace", editor::Backspace),
        ("shift-backspace", "shift-backspace", editor::Backspace),
        ("delete", "delete", editor::DeleteForward),
        ("alt-backspace", "ctrl-backspace", editor::DeleteWordBackward),
        ("enter", "enter", editor::Enter),
        ("tab", "tab", editor::Indent),
        ("shift-tab", "shift-tab", editor::Outdent),
        ("escape", "escape", editor::Dismiss),
        // Moving.
        ("left", "left", editor::Left),
        ("right", "right", editor::Right),
        ("up", "up", editor::Up),
        ("down", "down", editor::Down),
        ("alt-left", "ctrl-left", editor::WordLeft),
        ("alt-right", "ctrl-right", editor::WordRight),
        ("home", "home", editor::LineStart),
        ("end", "end", editor::LineEnd),
        ("alt-up", "ctrl-up", editor::ParagraphUp),
        ("alt-down", "ctrl-down", editor::ParagraphDown),
        ("cmd-up", "ctrl-home", editor::DocumentStart),
        ("cmd-down", "ctrl-end", editor::DocumentEnd),
        // Selecting.
        ("shift-left", "shift-left", editor::SelectLeft),
        ("shift-right", "shift-right", editor::SelectRight),
        ("shift-up", "shift-up", editor::SelectUp),
        ("shift-down", "shift-down", editor::SelectDown),
        ("alt-shift-left", "ctrl-shift-left", editor::SelectWordLeft),
        ("alt-shift-right", "ctrl-shift-right", editor::SelectWordRight),
        ("shift-home", "shift-home", editor::SelectLineStart),
        ("shift-end", "shift-end", editor::SelectLineEnd),
        ("alt-shift-up", "ctrl-shift-up", editor::SelectParagraphUp),
        ("alt-shift-down", "ctrl-shift-down", editor::SelectParagraphDown),
        ("cmd-shift-up", "ctrl-shift-home", editor::SelectDocumentStart),
        ("cmd-shift-down", "ctrl-shift-end", editor::SelectDocumentEnd),
        ("cmd-a", "ctrl-a", editor::SelectAll),
        // Editing.
        ("cmd-z", "ctrl-z", editor::Undo),
        ("cmd-shift-z", "ctrl-shift-z", editor::Redo),
        ("", "ctrl-y", editor::Redo),
        ("cmd-c", "ctrl-c", editor::Copy),
        ("cmd-x", "ctrl-x", editor::Cut),
        ("cmd-v", "ctrl-v", editor::Paste),
        ("cmd-alt-shift-v", "ctrl-shift-v", editor::PastePlain),
        ("cmd-s", "ctrl-s", editor::Save),
        // Formatting.
        ("cmd-b", "ctrl-b", editor::Bold),
        ("cmd-i", "ctrl-i", editor::Italic),
        ("cmd-e", "ctrl-e", editor::InlineCode),
        ("cmd-k", "ctrl-k", editor::EditLink),
        ("cmd-alt-1", "ctrl-alt-1", editor::Heading1),
        ("cmd-alt-2", "ctrl-alt-2", editor::Heading2),
        ("cmd-alt-3", "ctrl-alt-3", editor::Heading3),
        ("cmd-alt-0", "ctrl-alt-0", editor::BodyText),
        // Ctrl+Shift+8 and 7, which Linux reports as `*` and `&`.
        ("cmd-shift-8", "ctrl-shift-8", editor::BulletedList),
        ("cmd-*", "ctrl-*", editor::BulletedList),
        ("cmd-shift-7", "ctrl-shift-7", editor::NumberedList),
        ("cmd-&", "ctrl-&", editor::NumberedList),
    );

    // The codex saves its open entry as a writing saves.
    keys!("Codex";
        ("cmd-s", "ctrl-s", editor::Save),
    );

    #[cfg(feature = "desktop")]
    {
        // Recently deleted.
        keys!("Trash";
            ("up", "up", trash::Up),
            ("down", "down", trash::Down),
            ("enter", "enter", trash::PutBack),
            ("backspace", "backspace", trash::DeleteForever),
            ("delete", "delete", trash::DeleteForever),
            ("tab", "tab", trash::Toggle),
            ("shift-tab", "shift-tab", trash::Toggle),
            ("left", "left", trash::Toggle),
            ("right", "right", trash::Toggle),
            ("escape", "escape", trash::Cancel),
        );
    }

    // Text fields, one line and several, share their editing keys.
    for context in ["TextField", "TextArea"] {
        keys!(context;
            ("backspace", "backspace", field::Backspace),
            ("delete", "delete", field::Delete),
            ("alt-backspace", "ctrl-backspace", field::DeleteWordBackward),
            ("left", "left", field::Left),
            ("right", "right", field::Right),
            ("alt-left", "ctrl-left", field::WordLeft),
            ("alt-right", "ctrl-right", field::WordRight),
            ("shift-left", "shift-left", field::SelectLeft),
            ("shift-right", "shift-right", field::SelectRight),
            ("cmd-a", "ctrl-a", field::SelectAll),
            ("home", "home", field::Home),
            ("end", "end", field::End),
            ("cmd-v", "ctrl-v", field::Paste),
            ("cmd-x", "ctrl-x", field::Cut),
            ("cmd-c", "ctrl-c", field::Copy),
            ("escape", "escape", field::Cancel),
            ("tab", "tab", field::Next),
        );
    }
    keys!("TextField";
        ("enter", "enter", field::Submit),
        ("up", "up", field::Up),
        ("down", "down", field::Down),
    );
    // Several lines: Enter breaks the line and the arrows move between rows;
    // ⌘/Ctrl+Enter submits, as a form's text area does.
    keys!("TextArea";
        ("enter", "enter", field::Newline),
        ("shift-enter", "shift-enter", field::Newline),
        ("cmd-enter", "ctrl-enter", field::Submit),
        ("up", "up", field::LineUp),
        ("down", "down", field::LineDown),
    );

    #[cfg(feature = "desktop")]
    {
        // Wherever the focus is, or with none.
        if MAC {
            keys.push(KeyBinding::new("cmd-q", crate::menu::Quit, None));
            keys.push(KeyBinding::new("cmd-h", crate::menu::Hide, None));
            keys.push(KeyBinding::new("cmd-alt-h", crate::menu::HideOthers, None));
        } else {
            keys.push(KeyBinding::new("ctrl-q", crate::menu::Quit, None));
        }
    }

    cx.bind_keys(keys);
}

/// `mac` on macOS, `other` elsewhere; an empty one isn't bound there.
fn key<A: Action>(
    keys: &mut Vec<KeyBinding>,
    mac: &'static str,
    other: &'static str,
    action: A,
    context: &str,
) {
    let keystrokes = if MAC { mac } else { other };
    if !keystrokes.is_empty() {
        keys.push(KeyBinding::new(keystrokes, action, Some(context)));
    }
}

/// The key for `action` as the writer reads it ("Ctrl+Shift+H", "⌘⇧H"):
/// its first binding, if it has one.
pub fn hint(action: &dyn Action, cx: &App) -> Option<String> {
    let keymap = cx.key_bindings();
    let keymap = keymap.borrow();
    let binding = keymap.bindings_for_action(action).next()?;
    let keys: Vec<String> = binding
        .keystrokes()
        .iter()
        .map(|k| label(k.modifiers(), k.key()))
        .collect();
    Some(keys.join(" "))
}

/// `hint` for a tooltip: "Find (Ctrl+F)", or just the name without a key.
pub fn with_hint(name: &str, action: &dyn Action, cx: &App) -> String {
    match hint(action, cx) {
        Some(keys) => format!("{name} ({keys})"),
        None => name.to_string(),
    }
}

/// One keystroke in the platform's own spelling: ⌃⌥⇧⌘ before the key on a
/// Mac, "Ctrl+Alt+Shift+" elsewhere.
fn label(modifiers: &Modifiers, key: &str) -> String {
    let mut out = String::new();
    let named = |mac: &'static str, other: &'static str| if MAC { mac } else { other };
    if modifiers.control {
        out.push_str(named("⌃", "Ctrl+"));
    }
    if modifiers.alt {
        out.push_str(named("⌥", "Alt+"));
    }
    if modifiers.shift {
        out.push_str(named("⇧", "Shift+"));
    }
    if modifiers.platform {
        out.push_str(named("⌘", "Super+"));
    }
    let key = match key {
        "up" => "↑".to_string(),
        "down" => "↓".to_string(),
        "left" => "←".to_string(),
        "right" => "→".to_string(),
        "enter" => named("↩", "Enter").to_string(),
        "backspace" => named("⌫", "Backspace").to_string(),
        "delete" => named("⌦", "Delete").to_string(),
        "escape" => "Esc".to_string(),
        "tab" => named("⇥", "Tab").to_string(),
        "space" => "Space".to_string(),
        "home" => "Home".to_string(),
        "end" => "End".to_string(),
        "pageup" => "Page Up".to_string(),
        "pagedown" => "Page Down".to_string(),
        key if key.starts_with('f') && key.len() > 1 && key[1..].parse::<u8>().is_ok() => {
            key.to_uppercase()
        }
        key => key.to_uppercase(),
    };
    out.push_str(&key);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keystrokes_read_as_the_platform_writes_them() {
        let ctrl_shift = Modifiers {
            control: !MAC,
            platform: MAC,
            shift: true,
            ..Default::default()
        };
        let expected = if MAC { "⇧⌘H" } else { "Ctrl+Shift+H" };
        assert_eq!(label(&ctrl_shift, "h"), expected);
        let alt = Modifiers {
            alt: true,
            ..Default::default()
        };
        assert_eq!(label(&alt, "left"), if MAC { "⌥←" } else { "Alt+←" });
        assert_eq!(label(&Modifiers::default(), "f2"), "F2");
    }
}
