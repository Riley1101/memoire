//! The window's actions: what the toolbar, the keys and the command menu ask
//! the shell for. Shared with the web build, whose shell answers the ones it
//! has (`crates/web`); the desktop's is `shell.rs`.

use gpui::actions;

actions!(
    shell,
    [
        OpenPalette,
        GoHome,
        GoBack,
        NewWriting,
        /// A new writing set as a screenplay, written in Fountain.
        NewScreenplay,
        ToggleHistory,
        ToggleLibrary,
        ToggleScene,
        Escape,
        ToggleFocusMode,
        Export,
        /// Writing from elsewhere: Word, Scrivener, RTF, Markdown, text.
        Import,
        LargerText,
        SmallerText,
        /// The writing's text back to its usual size.
        ResetText,
        /// Closes the open writing, back to the folder it's in.
        CloseWriting,
        OpenSettings,
        /// The keyboard shortcuts, over whatever is showing.
        ShowShortcuts,
        /// The open writing's saved version before this one.
        PreviousVersion,
        /// The saved version after this one, on its newest branch.
        NextVersion,
    ]
);
