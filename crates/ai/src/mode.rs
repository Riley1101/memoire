//! What the writer asked the companion to do. The UI picks a mode (a palette
//! command, a button on the panel), so the right reader runs with no routing
//! call in between; free chat is `Chat`.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    Proofread,
    Clarity,
    Story,
    Poem,
    Essay,
    Notes,
    Chat,
}

impl Mode {
    pub const ALL: [Mode; 7] = [
        Mode::Proofread,
        Mode::Clarity,
        Mode::Story,
        Mode::Poem,
        Mode::Essay,
        Mode::Notes,
        Mode::Chat,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Mode::Proofread => "proofread",
            Mode::Clarity => "clarity",
            Mode::Story => "story",
            Mode::Poem => "poem",
            Mode::Essay => "essay",
            Mode::Notes => "notes",
            Mode::Chat => "chat",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Mode::Proofread => "Proofread",
            Mode::Clarity => "Clarity",
            Mode::Story => "Story",
            Mode::Poem => "Poem",
            Mode::Essay => "Essay",
            Mode::Notes => "Notes",
            Mode::Chat => "Chat",
        }
    }
}
