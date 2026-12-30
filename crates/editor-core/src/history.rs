//! Branching edit history.
//!
//! The shape is deliberately the same as Memoire's `undotree`: an arena of
//! nodes, each with a parent and children, a `current` pointer, and a
//! session-only redo stack; undoing and then editing again branches instead of
//! throwing the old line of work away, and redo follows the newest branch.
//!
//! What differs is what a node stores. `undotree` stores document *text* (a
//! delta against its parent, with periodic full copies), because at file level
//! that is all it has. Here a node stores the two transactions that move
//! between the states, so undo and redo are operations on the document model,
//! carry the selection with them, and cost nothing to build on a save.
//!
//! The two are complementary rather than duplicates, and Phase 6 decides how
//! they meet: the natural split is this history inside a session (keystroke
//! granularity, selection aware) and `undotree` across sessions (saved
//! versions, on disk, branch-preserving). Nothing here writes to disk, so that
//! decision stays open.

use crate::transaction::Transaction;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct NodeIndex(pub usize);

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry {
    pub undo: Transaction,
    pub redo: Transaction,
    pub parent: Option<NodeIndex>,
    pub children: Vec<NodeIndex>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct History {
    nodes: Vec<Entry>,
    current: Option<NodeIndex>,
    #[serde(skip, default)]
    redo_stack: Vec<NodeIndex>,
}

impl History {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn nodes(&self) -> &[Entry] {
        &self.nodes
    }

    pub fn current(&self) -> Option<NodeIndex> {
        self.current
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    pub fn record(
        &mut self,
        undo: Transaction,
        redo: Transaction,
        label: Option<String>,
        created_at: Option<i64>,
    ) -> NodeIndex {
        let parent = self.current;
        let index = NodeIndex(self.nodes.len());
        self.nodes.push(Entry {
            undo,
            redo,
            parent,
            children: Vec::new(),
            created_at,
            label,
        });
        if let Some(parent) = parent {
            self.nodes[parent.0].children.push(index);
        }
        self.current = Some(index);
        self.redo_stack.clear();
        index
    }

    pub fn coalesce(
        &mut self,
        undo: Transaction,
        redo: Transaction,
        label: Option<&str>,
        created_at: Option<i64>,
        window_ms: i64,
    ) -> bool {
        let Some(current) = self.current else {
            return false;
        };
        let entry = &self.nodes[current.0];
        let (Some(then), Some(now)) = (entry.created_at, created_at) else {
            return false;
        };
        let belongs = entry.label.as_deref() == label
            && entry.children.is_empty()
            && self.redo_stack.is_empty()
            && now >= then
            && now - then <= window_ms
            && entry.redo.selection_after == redo.selection_before;
        if !belongs {
            return false;
        }
        self.fold(undo, redo);
        self.nodes[current.0].created_at = Some(now);
        true
    }

    pub fn fold(&mut self, undo: Transaction, redo: Transaction) -> bool {
        let Some(current) = self.current else {
            return false;
        };
        let entry = &mut self.nodes[current.0];
        entry.redo.operations.extend(redo.operations);
        entry.redo.selection_after = redo.selection_after;
        let mut inverse = undo.operations;
        inverse.append(&mut entry.undo.operations);
        entry.undo.operations = inverse;
        entry.undo.selection_before = undo.selection_before;
        true
    }

    pub(crate) fn relink(&mut self, follow: &dyn Fn(&str) -> Option<String>) {
        for entry in &mut self.nodes {
            entry.undo.relink(follow);
            entry.redo.relink(follow);
        }
    }

    pub fn undo(&mut self) -> Option<Transaction> {
        let current = self.current?;
        let undo = self.nodes[current.0].undo.clone();
        self.redo_stack.push(current);
        self.current = self.nodes[current.0].parent;
        Some(undo)
    }

    pub fn redo(&mut self) -> Option<Transaction> {
        let target = match self.redo_stack.pop() {
            Some(index) => index,
            None => *self.children_newest_first(self.current).first()?,
        };
        let redo = self.nodes[target.0].redo.clone();
        self.current = Some(target);
        Some(redo)
    }

    pub fn children_newest_first(&self, node: Option<NodeIndex>) -> Vec<NodeIndex> {
        let mut children: Vec<NodeIndex> = match node {
            Some(node) => self
                .nodes
                .get(node.0)
                .map(|n| n.children.clone())
                .unwrap_or_default(),
            None => (0..self.nodes.len())
                .map(NodeIndex)
                .filter(|index| self.nodes[index.0].parent.is_none())
                .collect(),
        };
        children.sort_by(|a, b| b.cmp(a));
        children
    }
}
