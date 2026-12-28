//! Commands: the whole vocabulary the host may use to change a document.
//!
//! A host never mutates the document; it sends one of these. That keeps
//! the set of ways a document can change small enough to test, and means a
//! second consumer of this engine gets the same editing behaviour for free.

use crate::ids::BlockId;
use crate::inline::{ImageNode, MarkSet};
use crate::node::ScriptElement;

use crate::selection::SelectionRange;
use serde::{Deserialize, Serialize};

pub(crate) const PASTE: &str = "Paste";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Direction {
    Backward,
    Forward,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "camelCase")]
pub enum EditorCommand {
    SetSelection(SelectionRange),

    InsertText(String),
    Delete(Direction),

    SplitBlock,
    MergeBlocks,

    SetBlockText(String),

    InsertMarkdown(String),

    ToggleMark(MarkSet),

    SetHeadingLevel(u8),
    SetCodeBlock {
        #[serde(default)]
        language: Option<String>,
    },
    SetParagraph,
    SetScriptElement(ScriptElement),
    WrapInQuote,

    ToggleList {
        #[serde(default)]
        ordered: bool,
    },
    ToggleTask,
    ToggleTaskAt {
        list: BlockId,
        item: usize,
    },

    IndentListItem,
    OutdentListItem,

    InsertTable {
        rows: usize,
        columns: usize,
    },
    InsertTableRow {
        #[serde(default)]
        before: bool,
    },
    InsertTableColumn {
        #[serde(default)]
        before: bool,
    },

    SetLink {
        #[serde(default)]
        url: Option<String>,
    },
    InsertImage(ImageNode),
    InsertFigure(ImageNode),
    SetImage {
        block: BlockId,
        offset: usize,
        image: ImageNode,
    },
    InsertParagraph,
    InsertThematicBreak,

    Undo,
    Redo,
}

impl EditorCommand {
    pub fn insert_text(text: impl Into<String>) -> Self {
        EditorCommand::InsertText(text.into())
    }

    pub fn toggle_bold() -> Self {
        EditorCommand::ToggleMark(MarkSet::BOLD)
    }

    pub fn toggle_italic() -> Self {
        EditorCommand::ToggleMark(MarkSet::ITALIC)
    }

    pub fn toggle_code() -> Self {
        EditorCommand::ToggleMark(MarkSet::CODE)
    }

    pub fn label(&self) -> &'static str {
        match self {
            EditorCommand::SetSelection(_) => "Select",
            EditorCommand::InsertText(_) => "Typing",
            EditorCommand::Delete(_) => "Delete",
            EditorCommand::SplitBlock => "Split block",
            EditorCommand::MergeBlocks => "Merge blocks",
            EditorCommand::SetBlockText(_) => "Typing",
            EditorCommand::InsertMarkdown(_) => PASTE,
            EditorCommand::ToggleMark(_) => "Formatting",
            EditorCommand::SetHeadingLevel(_) => "Heading",
            EditorCommand::SetCodeBlock { .. } => "Code block",
            EditorCommand::SetParagraph => "Paragraph",
            EditorCommand::SetScriptElement(_) => "Element",
            EditorCommand::WrapInQuote => "Quote",
            EditorCommand::ToggleList { .. } => "List",
            EditorCommand::ToggleTask | EditorCommand::ToggleTaskAt { .. } => "Task",
            EditorCommand::IndentListItem => "Indent",
            EditorCommand::OutdentListItem => "Outdent",
            EditorCommand::InsertTable { .. } => "Table",
            EditorCommand::InsertTableRow { .. } => "Table row",
            EditorCommand::InsertTableColumn { .. } => "Table column",
            EditorCommand::SetLink { .. } => "Link",
            EditorCommand::InsertImage(_) | EditorCommand::InsertFigure(_) => "Image",
            EditorCommand::SetImage { .. } => "Image",
            EditorCommand::InsertParagraph => "Paragraph",
            EditorCommand::InsertThematicBreak => "Divider",
            EditorCommand::Undo => "Undo",
            EditorCommand::Redo => "Redo",
        }
    }
}
