//! Branching version history for every writing.
//!
//! On disk, `undotree_dir` is a directory:
//!
//! ```text
//! history/
//!   index.json     { "<writing name>": "<history id>", ... }
//!   <id>.json      one History per writing
//! ```
//!
//! Each version stores only what changed against its parent (a kept prefix,
//! a kept suffix and the text between), with a full copy every
//! `KEYFRAME_INTERVAL` versions so rebuilding one never walks far. Histories
//! load on first use and a save rewrites only the ones that changed, so a
//! large writing no longer slows down saving every other one.
//!
//! An autosave isn't a version of its own: [`UndoTree::autosave`] carries on
//! with the version it started until the writer takes a break (`BREAK`), it has
//! gone on for long enough (`LONGEST`) or a passage is about to be lost
//! (`CUT`). Only a version started since the app opened is ever changed, and
//! only until it is sealed, gone back from or written over by someone else.
//! Versions from before that (`whole` is false) stay as they are, one for every
//! autosave, and a [`HistorySummary`] says which of them to fold away.
//!
//! The file on disk is the writing. When it holds something the history
//! doesn't know, as after a pull, [`UndoTree::catch_up`] adds it.
//!
//! Older versions of the app kept everything, with full copies, in a single
//! JSON file at `undotree_dir`. `UndoTree::load` migrates that file once and
//! keeps it as `<undotree_dir>.v1.json`.

use crate::disk as fs;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};

const KEYFRAME_INTERVAL: usize = 32;

const BREAK: i64 = 5 * 60 * 1000;
const LONGEST: i64 = 20 * 60 * 1000;
const CUT: usize = 200;

const INDEX_FILE: &str = "index.json";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum NodeData {
    Full(String),
    Delta {
        keep_start: usize,
        keep_end: usize,
        insert: String,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Node {
    pub data: NodeData,
    pub parent: Option<NodeIndex>,
    pub children: Vec<NodeIndex>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<i64>,

    #[serde(default)]
    pub preview: String,

    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub whole: bool,
}

#[derive(Clone, Copy, Debug)]
struct Open {
    node: NodeIndex,
    started: i64,
    touched: i64,
    longest: usize,
}

fn cuts(old: &str, new: &str, longest: usize) -> bool {
    let NodeData::Delta {
        keep_start,
        keep_end,
        ..
    } = delta(old, new)
    else {
        return false;
    };
    let lost = old[keep_start..old.len() - keep_end].chars().count();
    lost >= CUT || longest.saturating_sub(new.chars().count()) >= CUT
}

fn now_millis() -> Option<i64> {
    web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .ok()
        .map(|d| d.as_millis() as i64)
}

fn preview_of(content: &str) -> String {
    const MAX_CHARS: usize = 64;
    let line = editor_core::frontmatter::body(content)
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    if line.chars().count() <= MAX_CHARS {
        return line.to_string();
    }
    let mut out: String = line.chars().take(MAX_CHARS).collect();
    out.push('\u{2026}');
    out
}

fn delta(old: &str, new: &str) -> NodeData {
    let (a, b) = (old.as_bytes(), new.as_bytes());

    let mut start = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    while !(old.is_char_boundary(start) && new.is_char_boundary(start)) {
        start -= 1;
    }

    let max_end = a.len().min(b.len()) - start;
    let mut end = a
        .iter()
        .rev()
        .zip(b.iter().rev())
        .take(max_end)
        .take_while(|(x, y)| x == y)
        .count();
    while !(old.is_char_boundary(a.len() - end) && new.is_char_boundary(b.len() - end)) {
        end -= 1;
    }

    NodeData::Delta {
        keep_start: start,
        keep_end: end,
        insert: new[start..b.len() - end].to_string(),
    }
}

fn apply(parent: &str, data: &NodeData) -> String {
    match data {
        NodeData::Full(text) => text.clone(),
        NodeData::Delta {
            keep_start,
            keep_end,
            insert,
        } => {
            let mut out = String::with_capacity(keep_start + insert.len() + keep_end);
            out.push_str(&parent[..*keep_start]);
            out.push_str(insert);
            out.push_str(&parent[parent.len() - keep_end..]);
            out
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct NodeIndex(pub usize);

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct History {
    pub nodes: Vec<Node>,
    pub current: Option<NodeIndex>,

    #[serde(skip, default)]
    redo_stack: Vec<NodeIndex>,
}

impl History {
    pub fn get_latest_children(&self, node_index: NodeIndex) -> Vec<NodeIndex> {
        if node_index.0 >= self.nodes.len() {
            return Vec::new();
        }

        let mut children = self.nodes[node_index.0].children.clone();
        children.sort_by(|a, b| b.cmp(a));
        children
    }

    pub fn content_of(&self, index: NodeIndex) -> Option<String> {
        let mut chain = Vec::new();
        let mut at = index;
        loop {
            let node = self.nodes.get(at.0)?;
            chain.push(at);
            match (&node.data, node.parent) {
                (NodeData::Full(_), _) => break,
                (NodeData::Delta { .. }, Some(parent)) => at = parent,
                (NodeData::Delta { .. }, None) => return None,
            }
        }
        let mut text = String::new();
        for at in chain.into_iter().rev() {
            text = apply(&text, &self.nodes[at.0].data);
        }
        Some(text)
    }

    pub fn current_content(&self) -> Option<String> {
        self.content_of(self.current?)
    }

    fn deltas_above(&self, index: NodeIndex) -> usize {
        let mut count = 0;
        let mut at = Some(index);
        while let Some(i) = at {
            let node = &self.nodes[i.0];
            if matches!(node.data, NodeData::Full(_)) {
                break;
            }
            count += 1;
            at = node.parent;
        }
        count
    }

    fn data_for(
        &self,
        parent: Option<NodeIndex>,
        parent_text: Option<&str>,
        content: &str,
    ) -> NodeData {
        match (parent, parent_text) {
            (Some(p), Some(text)) if self.deltas_above(p) + 1 < KEYFRAME_INTERVAL => {
                match delta(text, content) {
                    NodeData::Delta { insert, .. } if insert.len() >= content.len() => {
                        NodeData::Full(content.to_string())
                    }
                    d => d,
                }
            }
            _ => NodeData::Full(content.to_string()),
        }
    }

    fn carry_on(&mut self, open: Open, content: &str, now: i64) -> bool {
        let index = open.node;
        let in_time =
            (open.touched..open.touched + BREAK).contains(&now) && now - open.started < LONGEST;
        if !in_time
            || self.current != Some(index)
            || !self.redo_stack.is_empty()
            || !self.nodes[index.0].children.is_empty()
        {
            return false;
        }
        let Some(text) = self.content_of(index) else {
            return false;
        };
        if cuts(&text, content, open.longest) {
            return false;
        }
        let parent = self.nodes[index.0].parent;
        let parent_text = parent.and_then(|p| self.content_of(p));
        let data = self.data_for(parent, parent_text.as_deref(), content);
        let node = &mut self.nodes[index.0];
        node.data = data;
        node.created_at = Some(now);
        node.preview = preview_of(content);
        true
    }

    fn folded(&self) -> Vec<bool> {
        let mut sizes: Vec<usize> = Vec::with_capacity(self.nodes.len());
        let mut started: Vec<Option<i64>> = Vec::with_capacity(self.nodes.len());
        let mut folded = vec![false; self.nodes.len()];
        for node in &self.nodes {
            let parent = node.parent.map(|p| p.0).filter(|p| *p < sizes.len());
            let (size, lost) = match &node.data {
                NodeData::Full(text) => (text.len(), usize::MAX),
                NodeData::Delta {
                    keep_start,
                    keep_end,
                    insert,
                } => {
                    let kept = keep_start + keep_end;
                    let lost = parent.map_or(0, |p| sizes[p].saturating_sub(kept));
                    (kept + insert.len(), lost)
                }
            };
            let before = parent.filter(|&p| {
                let old = &self.nodes[p];
                let (Some(then), Some(now), Some(start)) =
                    (old.created_at, node.created_at, started[p])
                else {
                    return false;
                };
                !old.whole
                    && !node.whole
                    && old.parent.is_some()
                    && old.children.len() == 1
                    && self.current != Some(NodeIndex(p))
                    && lost < CUT
                    && (then..then + BREAK).contains(&now)
                    && now - start < LONGEST
            });
            started.push(before.map_or(node.created_at, |p| started[p]));
            sizes.push(size);
            if let Some(p) = before {
                folded[p] = true;
            }
        }
        folded
    }

    fn push(&mut self, content: &str, created_at: Option<i64>) -> bool {
        let parent = self.current;
        let parent_text = parent.and_then(|p| self.content_of(p));
        if parent_text.as_deref() == Some(content) {
            return false;
        }

        let data = self.data_for(parent, parent_text.as_deref(), content);
        let new_index = NodeIndex(self.nodes.len());
        self.nodes.push(Node {
            data,
            parent,
            children: Vec::new(),
            created_at,
            preview: preview_of(content),
            whole: true,
        });

        if let Some(p) = parent {
            self.nodes[p.0].children.push(new_index);
        }

        self.current = Some(new_index);
        self.redo_stack.clear();
        true
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeSummary {
    pub parent: Option<NodeIndex>,
    pub children: Vec<NodeIndex>,
    pub created_at: Option<i64>,
    pub preview: String,
    pub folded: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct HistorySummary {
    pub nodes: Vec<NodeSummary>,
    pub current: Option<NodeIndex>,
}

impl From<&History> for HistorySummary {
    fn from(history: &History) -> Self {
        Self {
            nodes: history
                .nodes
                .iter()
                .zip(history.folded())
                .map(|(n, folded)| NodeSummary {
                    parent: n.parent,
                    children: n.children.clone(),
                    created_at: n.created_at,
                    preview: n.preview.clone(),
                    folded,
                })
                .collect(),
            current: history.current,
        }
    }
}

mod legacy {
    use super::NodeIndex;
    use serde::Deserialize;
    use std::collections::HashMap;

    #[derive(Deserialize)]
    pub struct Node {
        pub content: String,
        pub parent: Option<NodeIndex>,
        #[serde(default)]
        pub created_at: Option<i64>,
    }

    #[derive(Deserialize)]
    pub struct History {
        pub nodes: Vec<Node>,
        pub current: Option<NodeIndex>,
    }

    #[derive(Deserialize)]
    pub struct UndoTree {
        pub entries: HashMap<String, History>,
    }
}

impl From<legacy::History> for History {
    fn from(old: legacy::History) -> Self {
        let mut history = History::default();
        for (i, node) in old.nodes.iter().enumerate() {
            history.current = node.parent.filter(|p| p.0 < i);
            history.nodes_push_unchecked(&node.content, node.created_at);
        }
        history.current = old.current.filter(|c| c.0 < history.nodes.len());
        for node in &mut history.nodes {
            node.whole = false;
        }
        history
    }
}

impl History {
    fn nodes_push_unchecked(&mut self, content: &str, created_at: Option<i64>) {
        if !self.push(content, created_at) {
            let parent = self.current;
            let new_index = NodeIndex(self.nodes.len());
            self.nodes.push(Node {
                data: NodeData::Delta {
                    keep_start: content.len(),
                    keep_end: 0,
                    insert: String::new(),
                },
                parent,
                children: Vec::new(),
                created_at,
                preview: preview_of(content),
                whole: false,
            });
            if let Some(p) = parent {
                self.nodes[p.0].children.push(new_index);
            }
            self.current = Some(new_index);
        }
    }
}

fn write_json<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    crate::disk::write_atomic(path, serde_json::to_vec(value).map_err(io::Error::other)?)
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> io::Result<T> {
    let data = fs::read_to_string(path)?;
    serde_json::from_str(&data).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

#[derive(Debug, Default)]
pub struct UndoTree {
    dir: Option<PathBuf>,
    index: HashMap<String, String>,
    loaded: HashMap<String, History>,
    dirty: HashSet<String>,
    open: HashMap<String, Open>,
    index_dirty: bool,
    seen: HashMap<PathBuf, web_time::SystemTime>,
}

fn modified(path: &Path) -> Option<web_time::SystemTime> {
    fs::metadata(path).and_then(|m| m.modified()).ok()
}

impl UndoTree {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn load(path: &Path) -> io::Result<Self> {
        let backup = path.with_extension("v1.json");
        if crate::disk::is_file(path) {
            fs::rename(path, &backup)?;
        }
        fs::create_dir_all(path)?;

        let index_path = path.join(INDEX_FILE);
        if crate::disk::exists(&index_path) {
            let mut tree = Self {
                dir: Some(path.to_path_buf()),
                index: read_json(&index_path)?,
                ..Self::default()
            };
            tree.stamp(&index_path);
            return Ok(tree);
        }

        let mut tree = Self {
            dir: Some(path.to_path_buf()),
            ..Self::default()
        };
        if crate::disk::is_file(&backup) {
            let old: legacy::UndoTree = read_json(&backup)?;
            for (name, history) in old.entries {
                let id = tree.id_for(&name);
                tree.loaded.insert(id.clone(), history.into());
                tree.dirty.insert(id);
            }
        }
        tree.index_dirty = true;
        tree.save()?;
        Ok(tree)
    }

    pub fn save(&mut self) -> io::Result<()> {
        let Some(dir) = &self.dir else {
            self.dirty.clear();
            self.index_dirty = false;
            return Ok(());
        };
        let dir = dir.clone();
        let ids: Vec<String> = self.dirty.iter().cloned().collect();
        for id in ids {
            if let Some(history) = self.loaded.get(&id) {
                let file = dir.join(format!("{id}.json"));
                write_json(&file, history)?;
                self.stamp(&file);
            }
            self.dirty.remove(&id);
        }
        if self.index_dirty {
            let file = dir.join(INDEX_FILE);
            write_json(&file, &self.index)?;
            self.index_dirty = false;
            self.stamp(&file);
        }
        Ok(())
    }

    fn stamp(&mut self, path: &Path) {
        if let Some(time) = modified(path) {
            self.seen.insert(path.to_path_buf(), time);
        }
    }

    fn changed_on_disk(&self, path: &Path) -> bool {
        modified(path).is_some_and(|time| self.seen.get(path) != Some(&time))
    }

    fn refresh(&mut self) {
        let Some(dir) = self.dir.clone() else {
            return;
        };
        let index_path = dir.join(INDEX_FILE);
        if !self.index_dirty && self.changed_on_disk(&index_path) {
            match read_json(&index_path) {
                Ok(index) => {
                    self.index = index;
                    self.stamp(&index_path);
                }
                Err(e) => eprintln!("Could not re-read {}: {e}", index_path.display()),
            }
        }
        let stale: Vec<String> = self
            .loaded
            .keys()
            .filter(|id| {
                !self.dirty.contains(*id) && self.changed_on_disk(&dir.join(format!("{id}.json")))
            })
            .cloned()
            .collect();
        for id in stale {
            self.loaded.remove(&id);
        }
    }

    fn id_for(&mut self, name: &str) -> String {
        if let Some(id) = self.index.get(name) {
            return id.clone();
        }
        let id = uuid::Uuid::new_v4().simple().to_string();
        self.index.insert(name.to_string(), id.clone());
        self.index_dirty = true;
        id
    }

    fn loaded_mut(&mut self, id: &str) -> &mut History {
        if !self.loaded.contains_key(id) {
            let file = self.dir.as_ref().map(|dir| dir.join(format!("{id}.json")));
            let from_disk = match &file {
                Some(file) if crate::disk::exists(file) => read_json(file)
                    .inspect_err(|e| eprintln!("Could not read history {}: {e}", file.display()))
                    .unwrap_or_default(),
                _ => History::default(),
            };
            if let Some(file) = &file {
                self.stamp(file);
            }
            self.loaded.insert(id.to_string(), from_disk);
        }
        self.loaded.get_mut(id).expect("inserted above")
    }

    fn history_mut(&mut self, name: &str) -> Option<&mut History> {
        self.refresh();
        let id = self.index.get(name)?.clone();
        Some(self.loaded_mut(&id))
    }

    fn mark_dirty(&mut self, name: &str) {
        if let Some(id) = self.index.get(name) {
            self.dirty.insert(id.clone());
        }
    }

    pub fn add_change(&mut self, file_name: &str, content: &str) {
        self.refresh();
        let id = self.id_for(file_name);
        self.open.remove(&id);
        if self.loaded_mut(&id).push(content, now_millis()) {
            self.dirty.insert(id);
        }
    }

    pub fn autosave(&mut self, file_name: &str, content: &str) {
        self.autosave_at(file_name, content, now_millis());
    }

    fn autosave_at(&mut self, file_name: &str, content: &str, now: Option<i64>) {
        self.refresh();
        let id = self.id_for(file_name);
        let open = self.open.get(&id).copied();
        let history = self.loaded_mut(&id);
        let long = content.chars().count();
        let next = match (open, now) {
            (Some(open), Some(now)) if history.carry_on(open, content, now) => Some(Open {
                touched: now,
                longest: open.longest.max(long),
                ..open
            }),
            _ => {
                if !history.push(content, now) {
                    return;
                }
                history.current.zip(now).map(|(node, now)| Open {
                    node,
                    started: now,
                    touched: now,
                    longest: long,
                })
            }
        };
        match next {
            Some(open) => self.open.insert(id.clone(), open),
            None => self.open.remove(&id),
        };
        self.dirty.insert(id);
    }

    pub fn seal(&mut self, file_name: &str) {
        if let Some(id) = self.index.get(file_name) {
            self.open.remove(id);
        }
    }

    pub fn catch_up(&mut self, file_name: &str, on_disk: &str) {
        let known = self.current_content(file_name);
        let blank = || editor_core::frontmatter::body(on_disk).trim().is_empty();
        if known.as_deref() == Some(on_disk) || (known.is_none() && blank()) {
            return;
        }
        self.add_change(file_name, on_disk);
    }

    pub fn rename_entry(&mut self, old_name: &str, new_name: &str) {
        self.refresh();
        if let Some(id) = self.index.remove(old_name) {
            self.drop_entry(new_name);
            self.index.insert(new_name.to_string(), id);
            self.index_dirty = true;
        }
    }

    pub fn rename_prefix(&mut self, old_prefix: &str, new_prefix: &str) {
        self.refresh();
        let old_dir = format!("{old_prefix}/");
        let keys: Vec<String> = self
            .index
            .keys()
            .filter(|k| k.starts_with(&old_dir))
            .cloned()
            .collect();
        for key in keys {
            let rest = &key[old_dir.len()..];
            let new_key = format!("{new_prefix}/{rest}");
            self.rename_entry(&key, &new_key);
        }
    }

    pub fn drop_prefix(&mut self, prefix: &str) {
        self.refresh();
        let dir = format!("{prefix}/");
        let keys: Vec<String> = self
            .index
            .keys()
            .filter(|k| k.starts_with(&dir))
            .cloned()
            .collect();
        for key in keys {
            self.drop_entry(&key);
        }
    }

    fn drop_entry(&mut self, name: &str) {
        let Some(id) = self.index.remove(name) else {
            return;
        };
        self.index_dirty = true;
        self.loaded.remove(&id);
        self.dirty.remove(&id);
        if let Some(dir) = &self.dir {
            let _ = fs::remove_file(dir.join(format!("{id}.json")));
        }
    }

    pub fn dir(&self) -> Option<&Path> {
        self.dir.as_deref()
    }

    pub fn names(&self) -> Vec<String> {
        self.index.keys().cloned().collect()
    }

    pub fn get_history(&mut self, file_name: &str) -> Option<&History> {
        self.history_mut(file_name).map(|h| &*h)
    }

    pub fn current_content(&mut self, file_name: &str) -> Option<String> {
        self.get_history(file_name)?.current_content()
    }

    pub fn goto_version(&mut self, file_name: &str, target_node_index: usize) -> Option<String> {
        self.seal(file_name);
        let history = self.history_mut(file_name)?;
        let target_index = NodeIndex(target_node_index);
        let content = history.content_of(target_index)?;
        history.current = Some(target_index);
        history.redo_stack.clear();
        self.mark_dirty(file_name);
        Some(content)
    }

    pub fn undo(&mut self, file_name: &str) -> Option<String> {
        self.seal(file_name);
        let history = self.history_mut(file_name)?;
        let current_index = history.current?;
        let parent_index = history.nodes[current_index.0].parent?;

        history.redo_stack.push(current_index);
        history.current = Some(parent_index);
        let content = history.content_of(parent_index);
        self.mark_dirty(file_name);
        content
    }

    pub fn redo_latest_branch(&mut self, file_name: &str) -> Option<String> {
        self.seal(file_name);
        let history = self.history_mut(file_name)?;

        let target = match history.redo_stack.pop() {
            Some(redo_index) => redo_index,
            None => *history.get_latest_children(history.current?).first()?,
        };
        history.current = Some(target);
        let content = history.content_of(target);
        self.mark_dirty(file_name);
        content
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_preview_starts_after_the_front_matter() {
        let scene = "---\nsynopsis: \"She finds the letter.\"\nstatus: Done\n---\n\nThe sandbank had moved again.\n";
        assert_eq!(preview_of(scene), "The sandbank had moved again.");
        assert_eq!(preview_of("---\nno end"), "---");
        assert_eq!(preview_of("Plain.\n\n---\n"), "Plain.");
    }

    #[test]
    fn two_handles_on_one_folder_keep_each_others_versions() {
        let dir = tempfile::tempdir().unwrap();
        let mut a = UndoTree::load(dir.path()).unwrap();
        let mut b = UndoTree::load(dir.path()).unwrap();

        a.add_change("one.md", "from a");
        a.save().unwrap();
        b.add_change("two.md", "from b");
        b.save().unwrap();
        let mut fresh = UndoTree::load(dir.path()).unwrap();
        assert_eq!(fresh.current_content("one.md").as_deref(), Some("from a"));
        assert_eq!(fresh.current_content("two.md").as_deref(), Some("from b"));

        a.add_change("one.md", "a again");
        a.save().unwrap();
        assert_eq!(b.current_content("one.md").as_deref(), Some("a again"));
        b.add_change("one.md", "b after");
        b.save().unwrap();
        let mut fresh = UndoTree::load(dir.path()).unwrap();
        let history = fresh.get_history("one.md").unwrap();
        assert_eq!(history.nodes.len(), 3);
        assert_eq!(fresh.current_content("one.md").as_deref(), Some("b after"));
    }

    const MINUTE: i64 = 60 * 1000;

    fn autosaves(tree: &mut UndoTree, saves: &[(i64, &str)]) {
        for (at, text) in saves {
            tree.autosave_at("a.md", text, Some(*at));
        }
    }

    fn versions(tree: &mut UndoTree) -> Vec<String> {
        let history = tree.get_history("a.md").unwrap();
        (0..history.nodes.len())
            .map(|i| history.content_of(NodeIndex(i)).unwrap())
            .collect()
    }

    #[test]
    fn autosaves_carry_on_with_one_version_until_a_break() {
        let mut tree = UndoTree::new();
        tree.add_change("a.md", "Old.");
        autosaves(
            &mut tree,
            &[
                (0, "Old. One"),
                (3_000, "Old. One two"),
                (6_000, "Old. One 2"),
            ],
        );
        assert_eq!(versions(&mut tree), ["Old.", "Old. One 2"]);
        autosaves(&mut tree, &[(6_000 + BREAK, "Old. One 2 three")]);
        assert_eq!(
            versions(&mut tree),
            ["Old.", "Old. One 2", "Old. One 2 three"]
        );
    }

    #[test]
    fn a_long_sitting_still_leaves_steps() {
        let mut tree = UndoTree::new();
        for minute in 0..45 {
            let text = "word ".repeat(minute as usize + 1);
            autosaves(&mut tree, &[(minute * MINUTE, &text)]);
        }
        assert_eq!(versions(&mut tree).len(), 3);
    }

    #[test]
    fn the_text_before_a_big_cut_is_kept() {
        let long = "word ".repeat(100);
        let mut tree = UndoTree::new();
        autosaves(&mut tree, &[(0, "A"), (3_000, &long), (6_000, "word ")]);
        assert_eq!(versions(&mut tree), [long.as_str(), "word "]);

        let mut tree = UndoTree::new();
        autosaves(&mut tree, &[(0, &long)]);
        for i in 1..=20 {
            autosaves(&mut tree, &[(i * 3_000, &long[..500 - i as usize * 20])]);
        }
        let kept = versions(&mut tree);
        assert_eq!(kept.len(), 3);
        assert!(kept[0].len() > 300);
    }

    #[test]
    fn a_version_the_writer_chose_or_went_back_to_never_changes() {
        let mut tree = UndoTree::new();
        autosaves(&mut tree, &[(0, "one")]);
        tree.seal("a.md");
        autosaves(&mut tree, &[(1_000, "one two")]);
        assert_eq!(versions(&mut tree), ["one", "one two"]);
        tree.goto_version("a.md", 0);
        tree.goto_version("a.md", 1);
        autosaves(&mut tree, &[(2_000, "one two three")]);
        assert_eq!(versions(&mut tree), ["one", "one two", "one two three"]);
    }

    #[test]
    fn a_restart_or_another_window_starts_a_new_version() {
        let dir = tempfile::tempdir().unwrap();
        let mut a = UndoTree::load(dir.path()).unwrap();
        autosaves(&mut a, &[(0, "one")]);
        a.save().unwrap();
        let mut b = UndoTree::load(dir.path()).unwrap();
        autosaves(&mut b, &[(1_000, "one two")]);
        b.save().unwrap();
        autosaves(&mut a, &[(2_000, "one two three")]);
        assert_eq!(versions(&mut a), ["one", "one two", "one two three"]);
    }

    #[test]
    fn carrying_on_over_many_versions_reads_back_after_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let mut tree = UndoTree::load(dir.path()).unwrap();
        let mut expected = Vec::new();
        for i in 0..80 {
            let at = i * 2 * BREAK;
            let text = format!("Start {i} မြန်မာ end");
            autosaves(&mut tree, &[(at, "Start မြန် end"), (at + 1, &text)]);
            expected.push(text);
        }
        tree.save().unwrap();
        let mut tree = UndoTree::load(dir.path()).unwrap();
        assert_eq!(versions(&mut tree), expected);
    }

    #[test]
    fn what_changed_on_disk_becomes_a_version() {
        let mut tree = UndoTree::new();
        tree.catch_up("a.md", "---\nstatus: Draft\n---\n\n");
        assert!(tree.get_history("a.md").is_none());
        tree.catch_up("a.md", "mine");
        tree.catch_up("a.md", "mine");
        tree.catch_up("a.md", "pulled");
        assert_eq!(versions(&mut tree), ["mine", "pulled"]);
    }

    #[test]
    fn the_autosaves_of_old_fold_into_their_sitting() {
        let long = "word ".repeat(100);
        let mut history = History::default();
        let saves = [
            (0, "a".to_string()),
            (3_000, "a b".into()),
            (6_000, "a b c".into()),
            (9_000, format!("a b c {long}")),
            (12_000, "a b c d".into()),
            (12_000 + BREAK, "a b c d e".into()),
        ];
        for (at, text) in &saves {
            history.push(text, Some(*at));
        }
        let folded = |history: &History| -> Vec<bool> {
            let summary = HistorySummary::from(history);
            summary.nodes.iter().map(|n| n.folded).collect()
        };
        assert_eq!(folded(&history), [false; 6]);
        for node in &mut history.nodes {
            node.whole = false;
        }
        let long_one_is_whole = matches!(history.nodes[3].data, NodeData::Full(_));
        assert!(!long_one_is_whole);
        assert_eq!(folded(&history), [false, true, true, false, false, false]);
        history.current = Some(NodeIndex(1));
        assert!(!folded(&history)[1]);
    }

    fn content_at(tree: &mut UndoTree, name: &str, i: usize) -> String {
        tree.get_history(name)
            .unwrap()
            .content_of(NodeIndex(i))
            .unwrap()
    }

    #[test]
    fn sort_by_latest_logic() {
        let mut tree = UndoTree::new();
        tree.add_change("file.txt", "Original");

        tree.add_change("file.txt", "Branch A - 1");

        tree.undo("file.txt");

        tree.add_change("file.txt", "Branch B - 1");

        tree.undo("file.txt");

        let history = tree.get_history("file.txt").unwrap();
        let root_idx = NodeIndex(0);

        let sorted_children = history.get_latest_children(root_idx);

        assert_eq!(sorted_children.len(), 2);
        assert_eq!(sorted_children[0], NodeIndex(2));
        assert_eq!(sorted_children[1], NodeIndex(1));
    }

    #[test]
    fn save_load_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history");

        let mut tree = UndoTree::load(&path).unwrap();
        tree.add_change("a.md", "one\n\"quoted\"");
        tree.add_change("a.md", "two");
        tree.save().unwrap();
        tree.add_change("a.md", "three");
        tree.save().unwrap();

        let mut loaded = UndoTree::load(&path).unwrap();
        let history = loaded.get_history("a.md").unwrap();
        assert_eq!(history.nodes.len(), 3);
        assert_eq!(history.current, Some(NodeIndex(2)));
        assert_eq!(history.content_of(NodeIndex(0)).unwrap(), "one\n\"quoted\"");
        assert!(!path.join("index.tmp").exists());

        let summary = HistorySummary::from(history);
        let json: serde_json::Value =
            serde_json::from_str(&serde_json::to_string(&summary).unwrap()).unwrap();
        assert_eq!(json["current"], 2);
        assert_eq!(json["nodes"][0]["parent"], serde_json::Value::Null);
        assert_eq!(json["nodes"][0]["children"], serde_json::json!([1]));
        assert_eq!(json["nodes"][2]["parent"], 1);
        assert_eq!(json["nodes"][0]["preview"], "one");
        assert_eq!(json["nodes"][2]["preview"], "three");
        assert!(json["nodes"][0]["createdAt"].is_i64());
        assert!(json["nodes"][0].get("content").is_none());
    }

    #[test]
    fn redo_latest_branch() {
        let mut tree = UndoTree::new();
        tree.add_change("f", "root");
        tree.add_change("f", "old_branch");
        tree.undo("f");
        tree.add_change("f", "new_branch");

        tree.undo("f");

        let content = tree.redo_latest_branch("f").unwrap();
        assert_eq!(content, "new_branch");
    }

    #[test]
    fn delta_roundtrip() {
        let cases = [
            ("", "hello"),
            ("hello", ""),
            ("hello world", "hello there world"),
            ("aaaa", "aaaaaa"),
            ("abcabc", "abc"),
            ("café au lait", "cafés au lait"),
            ("日本語のテキスト", "日本のテキスト"),
            ("emoji 🙂 here", "emoji 🙃 here"),
            ("same", "same"),
        ];
        for (old, new) in cases {
            assert_eq!(apply(old, &delta(old, new)), new, "{old:?} -> {new:?}");
        }
    }

    #[test]
    fn stores_deltas_with_keyframes() {
        let mut tree = UndoTree::new();
        let big = "x".repeat(100_000);
        let versions: Vec<String> = (0..70).map(|i| format!("{big}{i}")).collect();
        for v in &versions {
            tree.add_change("big.md", v);
        }

        let history = tree.get_history("big.md").unwrap();
        let full = history
            .nodes
            .iter()
            .filter(|n| matches!(n.data, NodeData::Full(_)))
            .count();
        assert_eq!(full, 3);
        for (i, v) in versions.iter().enumerate() {
            assert_eq!(&history.content_of(NodeIndex(i)).unwrap(), v);
        }
    }

    #[test]
    fn branches_rebuild_from_their_own_parent() {
        let mut tree = UndoTree::new();
        tree.add_change("f", "one two three");
        tree.add_change("f", "one 2 three");
        tree.goto_version("f", 0);
        tree.add_change("f", "one two 3");
        assert_eq!(content_at(&mut tree, "f", 1), "one 2 three");
        assert_eq!(content_at(&mut tree, "f", 2), "one two 3");
        assert_eq!(tree.current_content("f").unwrap(), "one two 3");
    }

    #[test]
    fn save_writes_only_changed_histories() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history");
        let mut tree = UndoTree::load(&path).unwrap();
        tree.add_change("a.md", "a");
        tree.add_change("b.md", "b");
        tree.save().unwrap();

        let id_b = tree.index["b.md"].clone();
        let b_file = path.join(format!("{id_b}.json"));
        fs::remove_file(&b_file).unwrap();

        tree.add_change("a.md", "a2");
        tree.save().unwrap();
        assert!(!b_file.exists());
    }

    #[test]
    fn rename_survives_reload() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history");
        let mut tree = UndoTree::load(&path).unwrap();
        tree.add_change("old/a.md", "a");
        tree.add_change("old/b.md", "b");
        tree.add_change("c.md", "c");
        tree.rename_prefix("old", "new");
        tree.rename_entry("c.md", "d.md");
        tree.save().unwrap();

        let mut loaded = UndoTree::load(&path).unwrap();
        assert_eq!(loaded.current_content("new/a.md").unwrap(), "a");
        assert_eq!(loaded.current_content("new/b.md").unwrap(), "b");
        assert_eq!(loaded.current_content("d.md").unwrap(), "c");
        assert!(loaded.get_history("old/a.md").is_none());
        assert!(loaded.get_history("c.md").is_none());
    }

    #[test]
    fn rename_over_existing_drops_its_history() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history");
        let mut tree = UndoTree::load(&path).unwrap();
        tree.add_change("a.md", "a");
        tree.add_change("b.md", "b");
        tree.save().unwrap();
        let id_b = tree.index["b.md"].clone();

        tree.rename_entry("a.md", "b.md");
        tree.save().unwrap();
        assert_eq!(tree.current_content("b.md").unwrap(), "a");
        assert!(!path.join(format!("{id_b}.json")).exists());
    }

    #[test]
    fn migrates_single_file_history() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history");
        let legacy = serde_json::json!({
            "entries": {
                "a.md": {
                    "nodes": [
                        { "content": "root", "parent": null, "children": [1, 2], "created_at": 5 },
                        { "content": "root plus", "parent": 0, "children": [] },
                        { "content": "root", "parent": 0, "children": [] }
                    ],
                    "current": 1
                }
            }
        });
        fs::write(&path, legacy.to_string()).unwrap();

        let mut tree = UndoTree::load(&path).unwrap();
        assert!(path.is_dir());
        assert!(path.with_extension("v1.json").is_file());

        let history = tree.get_history("a.md").unwrap();
        assert_eq!(history.nodes.len(), 3);
        assert_eq!(history.current, Some(NodeIndex(1)));
        assert_eq!(history.nodes[0].children, vec![NodeIndex(1), NodeIndex(2)]);
        assert_eq!(history.nodes[0].created_at, Some(5));
        assert_eq!(history.nodes[1].preview, "root plus");
        assert_eq!(content_at(&mut tree, "a.md", 1), "root plus");
        assert_eq!(content_at(&mut tree, "a.md", 2), "root");

        let mut again = UndoTree::load(&path).unwrap();
        assert_eq!(again.current_content("a.md").unwrap(), "root plus");
    }

    #[test]
    fn resumes_interrupted_migration() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history");
        let legacy = serde_json::json!({
            "entries": { "a.md": { "nodes": [ { "content": "x", "parent": null, "children": [] } ], "current": 0 } }
        });
        fs::write(path.with_extension("v1.json"), legacy.to_string()).unwrap();
        fs::create_dir_all(&path).unwrap();

        let mut tree = UndoTree::load(&path).unwrap();
        assert_eq!(tree.current_content("a.md").unwrap(), "x");
    }
}
