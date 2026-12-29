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
        GoForward,
        NewWriting,
        NewScreenplay,
        ToggleHistory,
        ToggleLibrary,
        ToggleScene,
        ToggleSidePanel,
        ToggleAssistant,
        Escape,
        ToggleFocusMode,
        Export,
        Import,
        LargerText,
        SmallerText,
        ResetText,
        CloseWriting,
        OpenSettings,
        OpenAiSettings,
        ShowShortcuts,
        PreviousVersion,
        NextVersion,
        PreviousWriting,
        NextWriting,
        ToggleBook,
    ]
);
