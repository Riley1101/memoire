//! Blocks: the document's structure.
//!
//! Every block carries a [`BlockId`], including blocks nested inside a quote
//! or a list item, so a selection or an annotation can name any block in the
//! document without a path.

use crate::ids::BlockId;
use crate::inline::{ImageNode, InlineContent};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Block {
    pub id: BlockId,
    #[serde(flatten)]
    pub kind: BlockKind,
}

impl Block {
    pub fn new(id: BlockId, kind: BlockKind) -> Self {
        Self { id, kind }
    }

    pub fn content(&self) -> Option<&InlineContent> {
        match &self.kind {
            BlockKind::Paragraph { content }
            | BlockKind::Heading { content, .. }
            | BlockKind::Script { content, .. } => Some(content),
            _ => None,
        }
    }

    pub fn figure(&self) -> Option<&ImageNode> {
        match &self.kind {
            BlockKind::Paragraph { content } => match content.pieces() {
                [crate::inline::Inline::Image(image)] => Some(image),
                _ => None,
            },
            _ => None,
        }
    }

    pub fn content_mut(&mut self) -> Option<&mut InlineContent> {
        match &mut self.kind {
            BlockKind::Paragraph { content }
            | BlockKind::Heading { content, .. }
            | BlockKind::Script { content, .. } => Some(content),
            _ => None,
        }
    }

    pub fn children(&self) -> impl Iterator<Item = &Block> {
        let (quoted, items, rows): (&[Block], &[ListItem], &[TableRow]) = match &self.kind {
            BlockKind::Quote { blocks } => (blocks, &[], &[]),
            BlockKind::List { items, .. } => (&[], items, &[]),
            BlockKind::Table { table } => (&[], &[], &table.rows),
            _ => (&[], &[], &[]),
        };
        let listed = items.iter().flat_map(|item| &item.blocks);
        let tabled = rows
            .iter()
            .flat_map(|row| &row.cells)
            .flat_map(|cell| &cell.blocks);
        quoted.iter().chain(listed).chain(tabled)
    }

    pub fn child_lists(&self) -> Vec<&Vec<Block>> {
        match &self.kind {
            BlockKind::Quote { blocks } => vec![blocks],
            BlockKind::List { items, .. } => items.iter().map(|item| &item.blocks).collect(),
            BlockKind::Table { table } => table
                .rows
                .iter()
                .flat_map(|row| row.cells.iter())
                .map(|cell| &cell.blocks)
                .collect(),
            _ => Vec::new(),
        }
    }

    pub(crate) fn child_lists_mut(&mut self) -> Vec<&mut Vec<Block>> {
        match &mut self.kind {
            BlockKind::Quote { blocks } => vec![blocks],
            BlockKind::List { items, .. } => {
                items.iter_mut().map(|item| &mut item.blocks).collect()
            }
            BlockKind::Table { table } => table
                .rows
                .iter_mut()
                .flat_map(|row| row.cells.iter_mut())
                .map(|cell| &mut cell.blocks)
                .collect(),
            _ => Vec::new(),
        }
    }

    pub fn child_list(&self, child: BlockId) -> Option<&Vec<Block>> {
        self.child_lists()
            .into_iter()
            .find(|list| list.iter().any(|block| block.id == child))
    }

    pub(crate) fn child_list_mut(&mut self, child: BlockId) -> Option<&mut Vec<Block>> {
        self.child_lists_mut()
            .into_iter()
            .find(|list| list.iter().any(|block| block.id == child))
    }

    fn children_mut(&mut self) -> Vec<&mut Block> {
        match &mut self.kind {
            BlockKind::Quote { blocks } => blocks.iter_mut().collect(),
            BlockKind::List { items, .. } => {
                items.iter_mut().flat_map(|i| i.blocks.iter_mut()).collect()
            }
            BlockKind::Table { table } => table
                .rows
                .iter_mut()
                .flat_map(|row| row.cells.iter_mut())
                .flat_map(|cell| cell.blocks.iter_mut())
                .collect(),
            _ => Vec::new(),
        }
    }

    pub(crate) fn relink(&mut self, follow: &dyn Fn(&str) -> Option<String>) -> bool {
        let mut changed = self
            .content_mut()
            .is_some_and(|content| content.relink(follow));
        for child in self.children_mut() {
            changed |= child.relink(follow);
        }
        changed
    }

    pub fn descendants(&self) -> Vec<&Block> {
        let mut out = vec![self];
        for child in self.children() {
            out.extend(child.descendants());
        }
        out
    }

    pub fn find(&self, id: BlockId) -> Option<&Block> {
        if self.id == id {
            return Some(self);
        }
        self.children().find_map(|child| child.find(id))
    }

    pub fn find_mut(&mut self, id: BlockId) -> Option<&mut Block> {
        if self.id == id {
            return Some(self);
        }
        for child in self.children_mut() {
            if let Some(found) = child.find_mut(id) {
                return Some(found);
            }
        }
        None
    }

    pub fn own_text(&self) -> String {
        match &self.kind {
            BlockKind::Paragraph { content }
            | BlockKind::Heading { content, .. }
            | BlockKind::Script { content, .. } => content.plain_text(),
            BlockKind::CodeBlock { code, .. } => code.clone(),
            BlockKind::Image { image } => image.alt.clone(),
            BlockKind::Html { html } => html.clone(),
            BlockKind::Quote { .. } | BlockKind::List { .. } | BlockKind::Table { .. } => {
                String::new()
            }
            BlockKind::ThematicBreak => String::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum BlockKind {
    Paragraph {
        content: InlineContent,
    },
    Heading {
        level: u8,
        content: InlineContent,
    },
    CodeBlock {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        language: Option<String>,
        code: String,
    },
    Quote {
        blocks: Vec<Block>,
    },
    List {
        ordered: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        start: Option<u64>,
        #[serde(default = "default_true")]
        tight: bool,
        items: Vec<ListItem>,
    },
    Image {
        image: ImageNode,
    },
    Table {
        table: TableNode,
    },
    ThematicBreak,
    Html {
        html: String,
    },
    Script {
        element: ScriptElement,
        content: InlineContent,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ScriptElement {
    SceneHeading,
    Action,
    Character,
    Parenthetical,
    Dialogue,
    Transition,
    Centered,
}

impl ScriptElement {
    pub const ALL: [ScriptElement; 7] = [
        ScriptElement::SceneHeading,
        ScriptElement::Action,
        ScriptElement::Character,
        ScriptElement::Parenthetical,
        ScriptElement::Dialogue,
        ScriptElement::Transition,
        ScriptElement::Centered,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ScriptElement::SceneHeading => "Scene Heading",
            ScriptElement::Action => "Action",
            ScriptElement::Character => "Character",
            ScriptElement::Parenthetical => "Parenthetical",
            ScriptElement::Dialogue => "Dialogue",
            ScriptElement::Transition => "Transition",
            ScriptElement::Centered => "Centered",
        }
    }

    pub fn is_upper(self) -> bool {
        matches!(
            self,
            ScriptElement::SceneHeading | ScriptElement::Character | ScriptElement::Transition
        )
    }

    pub fn next(self) -> ScriptElement {
        match self {
            ScriptElement::SceneHeading => ScriptElement::Action,
            ScriptElement::Action => ScriptElement::Action,
            ScriptElement::Character => ScriptElement::Dialogue,
            ScriptElement::Parenthetical => ScriptElement::Dialogue,
            ScriptElement::Dialogue => ScriptElement::Action,
            ScriptElement::Transition => ScriptElement::SceneHeading,
            ScriptElement::Centered => ScriptElement::Action,
        }
    }

    pub fn tab(self) -> ScriptElement {
        match self {
            ScriptElement::Action => ScriptElement::Character,
            ScriptElement::Character => ScriptElement::Transition,
            ScriptElement::Transition => ScriptElement::SceneHeading,
            ScriptElement::SceneHeading => ScriptElement::Action,
            ScriptElement::Dialogue => ScriptElement::Parenthetical,
            ScriptElement::Parenthetical => ScriptElement::Dialogue,
            ScriptElement::Centered => ScriptElement::Action,
        }
    }

    pub fn back_tab(self) -> ScriptElement {
        match self {
            ScriptElement::Character => ScriptElement::Action,
            ScriptElement::Transition => ScriptElement::Character,
            ScriptElement::SceneHeading => ScriptElement::Transition,
            ScriptElement::Action => ScriptElement::SceneHeading,
            ScriptElement::Dialogue => ScriptElement::Parenthetical,
            ScriptElement::Parenthetical => ScriptElement::Dialogue,
            ScriptElement::Centered => ScriptElement::Action,
        }
    }
}

fn default_true() -> bool {
    true
}

impl BlockKind {
    pub fn paragraph(content: impl Into<InlineContent>) -> Self {
        BlockKind::Paragraph {
            content: content.into(),
        }
    }

    pub fn heading(level: u8, content: impl Into<InlineContent>) -> Self {
        BlockKind::Heading {
            level: level.clamp(1, 6),
            content: content.into(),
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            BlockKind::Paragraph { .. } => "paragraph",
            BlockKind::Heading { .. } => "heading",
            BlockKind::CodeBlock { .. } => "codeBlock",
            BlockKind::Quote { .. } => "quote",
            BlockKind::List { .. } => "list",
            BlockKind::Image { .. } => "image",
            BlockKind::Table { .. } => "table",
            BlockKind::ThematicBreak => "thematicBreak",
            BlockKind::Html { .. } => "html",
            BlockKind::Script { .. } => "script",
        }
    }

    pub fn is_textual(&self) -> bool {
        matches!(
            self,
            BlockKind::Paragraph { .. } | BlockKind::Heading { .. } | BlockKind::Script { .. }
        )
    }

    pub fn with_content(&self, content: InlineContent) -> BlockKind {
        match self {
            BlockKind::Heading { level, .. } => BlockKind::Heading {
                level: *level,
                content,
            },
            BlockKind::Script { element, .. } => BlockKind::Script {
                element: *element,
                content,
            },
            _ => BlockKind::Paragraph { content },
        }
    }

    pub fn script_element(&self) -> Option<ScriptElement> {
        match self {
            BlockKind::Script { element, .. } => Some(*element),
            _ => None,
        }
    }

    pub fn holds_text(&self) -> bool {
        self.is_textual() || matches!(self, BlockKind::CodeBlock { .. })
    }

    pub fn code(&self) -> Option<&str> {
        match self {
            BlockKind::CodeBlock { code, .. } => Some(code),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListItem {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked: Option<bool>,
    pub blocks: Vec<Block>,
}

impl ListItem {
    pub fn new(blocks: Vec<Block>) -> Self {
        Self {
            checked: None,
            blocks,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ColumnAlignment {
    #[default]
    None,
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableNode {
    #[serde(default)]
    pub alignments: Vec<ColumnAlignment>,
    pub rows: Vec<TableRow>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableRow {
    pub cells: Vec<TableCell>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableCell {
    pub blocks: Vec<Block>,
}
