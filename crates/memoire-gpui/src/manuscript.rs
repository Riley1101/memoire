//! What an export puts in and in which order (`export.js`): everything under
//! a folder as the binder tree shows it, each folder a heading and each
//! writing a document. `memoire_core::export` renders what this lists.

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashSet};

use memoire_core::import::natural_cmp;
use serde_json::{Value, json};

/// One line of the contents list. `path` is content-relative:
/// "Novel/Part One" or "Novel/Part One/Scene.md".
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub folder: bool,
    pub path: String,
    pub label: String,
    /// 1 for what sits directly in the folder exported.
    pub depth: usize,
}

#[derive(Default)]
struct Node {
    folders: BTreeMap<String, Node>,
    files: Vec<String>,
}

/// A file's name without `.md`, as `formatFileName` shows it.
pub fn label_of(name: &str) -> String {
    let base = name.rsplit('/').next().unwrap_or(name);
    base.strip_suffix(".md").unwrap_or(base).trim().to_string()
}

/// Everything under `dir` (a binder or a folder in one), in the binder
/// tree's order: within a folder its writings first, by their manual order
/// (`order` in the front matter) and then by name, then its sub-folders.
/// `order_of` gives a writing's order key, if it has one.
pub fn outline<'a>(
    writings: impl IntoIterator<Item = &'a str>,
    folders: impl IntoIterator<Item = &'a str>,
    dir: &str,
    order_of: impl Fn(&str) -> Option<String>,
) -> Vec<Entry> {
    let mut root = Node::default();
    let prefix = format!("{dir}/");
    for folder in folders {
        if let Some(rest) = folder.strip_prefix(&prefix) {
            let mut node = &mut root;
            for segment in rest.split('/') {
                node = node.folders.entry(segment.to_string()).or_default();
            }
        }
    }
    for name in writings {
        let Some(rest) = name.strip_prefix(&prefix) else {
            continue;
        };
        let mut segments: Vec<&str> = rest.split('/').collect();
        segments.pop();
        let mut node = &mut root;
        for segment in segments {
            node = node.folders.entry(segment.to_string()).or_default();
        }
        node.files.push(name.to_string());
    }

    // `ordering.svelte.js`: keys padded to four digits, ordered writings
    // first, then by name.
    let key = |name: &str| order_of(name).map(|k| format!("{:0>4}", k.trim()));
    let by_name = |a: &String, b: &String| natural_cmp(&label_base(a), &label_base(b));
    let compare = |a: &String, b: &String| match (key(a), key(b)) {
        (Some(x), Some(y)) if x != y => x.cmp(&y),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        _ => by_name(a, b),
    };

    let mut entries = Vec::new();
    walk(&root, dir, 1, &compare, &mut entries);
    entries
}

/// The file's name with its extension, as `baseOf` gives it.
fn label_base(name: &str) -> String {
    name.rsplit('/').next().unwrap_or(name).to_string()
}

fn walk(
    node: &Node,
    path: &str,
    depth: usize,
    compare: &dyn Fn(&String, &String) -> Ordering,
    out: &mut Vec<Entry>,
) {
    let mut files = node.files.clone();
    files.sort_by(compare);
    for name in files {
        out.push(Entry {
            folder: false,
            label: label_of(&name),
            path: name,
            depth,
        });
    }
    let mut folders: Vec<_> = node.folders.iter().collect();
    folders.sort_by(|a, b| natural_cmp(a.0, b.0));
    for (name, child) in folders {
        let child_path = format!("{path}/{name}");
        out.push(Entry {
            folder: true,
            path: child_path.clone(),
            label: name.clone(),
            depth,
        });
        walk(child, &child_path, depth + 1, compare, out);
    }
}

/// Whether `path`, or any folder above it, is left out.
pub fn is_excluded(path: &str, excluded: &HashSet<String>) -> bool {
    if excluded.is_empty() {
        return false;
    }
    let mut p = path;
    loop {
        if excluded.contains(p) {
            return true;
        }
        match p.rfind('/') {
            Some(i) => p = &p[..i],
            None => return false,
        }
    }
}

/// The export request's items for an outline: each folder a heading (level
/// by depth) when a writing is left inside it, each writing a document.
pub fn items(outline: &[Entry], writing_titles: bool, excluded: &HashSet<String>) -> Vec<Value> {
    let kept: Vec<&Entry> = outline
        .iter()
        .filter(|e| !is_excluded(&e.path, excluded))
        .collect();
    let mut items = Vec::new();
    for (i, entry) in kept.iter().enumerate() {
        if !entry.folder {
            items.push(json!({
                "kind": "document",
                "name": entry.path,
                "title": writing_titles.then(|| entry.label.clone()),
            }));
            continue;
        }
        let has_writing = kept[i + 1..]
            .iter()
            .take_while(|e| e.depth > entry.depth)
            .any(|e| !e.folder);
        if has_writing {
            items.push(json!({
                "kind": "heading",
                "level": entry.depth.min(6),
                "text": entry.label,
            }));
        }
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<Entry> {
        let writings = [
            "Novel/Part 2/Scene.md",
            "Novel/Part 10/Scene.md",
            "Novel/Intro.md",
            "Novel/Part 2/B.md",
            "Novel/Part 2/A.md",
            "Other/Elsewhere.md",
        ];
        let folders = ["Novel", "Novel/Part 2", "Novel/Part 10", "Novel/Empty"];
        outline(writings, folders, "Novel", |name| {
            (name == "Novel/Part 2/B.md").then(|| "10".to_string())
        })
    }

    #[test]
    fn writings_come_before_folders_and_numbers_sort_naturally() {
        let paths: Vec<_> = sample().into_iter().map(|e| (e.path, e.depth)).collect();
        assert_eq!(
            paths,
            [
                ("Novel/Intro.md".to_string(), 1),
                ("Novel/Empty".to_string(), 1),
                ("Novel/Part 2".to_string(), 1),
                // Ordered first, then by name.
                ("Novel/Part 2/B.md".to_string(), 2),
                ("Novel/Part 2/A.md".to_string(), 2),
                ("Novel/Part 2/Scene.md".to_string(), 2),
                ("Novel/Part 10".to_string(), 1),
                ("Novel/Part 10/Scene.md".to_string(), 2),
            ]
        );
    }

    #[test]
    fn a_folder_inside_a_binder_lists_only_its_own() {
        let inner = outline(
            ["Novel/Part 2/A.md", "Novel/Intro.md"],
            ["Novel/Part 2"],
            "Novel/Part 2",
            |_| None,
        );
        assert_eq!(inner.len(), 1);
        assert_eq!(inner[0].label, "A");
    }

    #[test]
    fn empty_and_left_out_folders_get_no_heading() {
        let excluded: HashSet<String> = ["Novel/Part 10".to_string()].into();
        let items = items(&sample(), true, &excluded);
        let headings: Vec<_> = items
            .iter()
            .filter(|i| i["kind"] == "heading")
            .map(|i| i["text"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(headings, ["Part 2"]);
        assert!(!items.iter().any(|i| i["name"] == "Novel/Part 10/Scene.md"));
        assert_eq!(items[0]["title"], "Intro");
    }

    #[test]
    fn exclusion_covers_everything_inside() {
        let excluded: HashSet<String> = ["Novel/Part 2".to_string()].into();
        assert!(is_excluded("Novel/Part 2/A.md", &excluded));
        assert!(!is_excluded("Novel/Part 20/A.md", &excluded));
    }
}
