//! What an export puts in and in which order: everything under
//! a folder as the binder tree shows it, each folder a heading and each
//! writing a document. `memoire_core::export` renders what this lists.

use std::collections::{BTreeMap, HashSet};

use memoire_core::export::ExportItem;
use memoire_core::library::compare_places;
use memoire_core::titles::is_untitled;

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub folder: bool,
    pub path: String,
    pub label: String,
    pub depth: usize,
}

#[derive(Default)]
struct Node {
    folders: BTreeMap<String, Node>,
    files: Vec<String>,
}

pub fn outline<'a>(
    writings: impl IntoIterator<Item = &'a str>,
    folders: impl IntoIterator<Item = &'a str>,
    dir: &str,
    order_of: impl Fn(&str) -> Option<String>,
    title_of: impl Fn(&str) -> String,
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

    let base = memoire_core::name::base;
    let compare = |a: &String, b: &String| {
        compare_places(
            (order_of(a).as_deref(), base(a)),
            (order_of(b).as_deref(), base(b)),
        )
    };

    let mut entries = Vec::new();
    walk(&root, dir, 1, &compare, &mut entries);
    for entry in entries.iter_mut().filter(|entry| !entry.folder) {
        entry.label = title_of(&entry.path);
    }
    entries
}

fn walk(
    node: &Node,
    path: &str,
    depth: usize,
    compare: &dyn Fn(&String, &String) -> std::cmp::Ordering,
    out: &mut Vec<Entry>,
) {
    let mut files = node.files.clone();
    files.sort_by(compare);
    for name in files {
        out.push(Entry {
            folder: false,
            label: String::new(),
            path: name,
            depth,
        });
    }
    let mut folders: Vec<_> = node.folders.iter().collect();
    folders.sort_by(|a, b| compare(&format!("{path}/{}", a.0), &format!("{path}/{}", b.0)));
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

pub fn neighbour<'a>(outline: &'a [Entry], name: &str, forward: bool) -> Option<&'a str> {
    let writings: Vec<&str> = outline
        .iter()
        .filter(|entry| !entry.folder)
        .map(|entry| entry.path.as_str())
        .collect();
    let at = writings.iter().position(|path| *path == name)?;
    let to = if forward { at + 1 } else { at.checked_sub(1)? };
    writings.get(to).copied()
}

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

pub fn items(
    outline: &[Entry],
    writing_titles: bool,
    excluded: &HashSet<String>,
) -> Vec<ExportItem> {
    let kept: Vec<&Entry> = outline
        .iter()
        .filter(|e| !is_excluded(&e.path, excluded))
        .collect();
    let mut items = Vec::new();
    for (i, entry) in kept.iter().enumerate() {
        if !entry.folder {
            items.push(ExportItem::Document {
                name: entry.path.clone(),
                title: (writing_titles && !is_untitled(&entry.label)).then(|| entry.label.clone()),
            });
            continue;
        }
        let has_writing = kept[i + 1..]
            .iter()
            .take_while(|e| e.depth > entry.depth)
            .any(|e| !e.folder);
        if has_writing {
            items.push(ExportItem::Heading {
                level: entry.depth.min(6) as u8,
                text: entry.label.clone(),
            });
        }
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    fn title(name: &str) -> String {
        memoire_core::titles::shown(name, None)
    }

    #[test]
    fn a_writing_without_a_title_prints_none() {
        let entries = outline(
            ["N/Untitled 2.md", "N/Dusk.md"],
            ["N"],
            "N",
            |_| None,
            title,
        );
        let titles: Vec<_> = items(&entries, true, &HashSet::new())
            .into_iter()
            .filter_map(|item| match item {
                ExportItem::Document { title, .. } => Some(title),
                ExportItem::Heading { .. } => None,
            })
            .collect();
        assert_eq!(titles, [Some("Dusk".to_string()), None]);
    }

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
        outline(
            writings,
            folders,
            "Novel",
            |name| (name == "Novel/Part 2/B.md").then(|| "10".to_string()),
            title,
        )
    }

    #[test]
    fn the_next_writing_may_be_in_another_folder() {
        let outline = sample();
        let next = |name| neighbour(&outline, name, true);
        let previous = |name| neighbour(&outline, name, false);
        assert_eq!(next("Novel/Intro.md"), Some("Novel/Part 2/B.md"));
        assert_eq!(
            next("Novel/Part 2/Scene.md"),
            Some("Novel/Part 10/Scene.md")
        );
        assert_eq!(next("Novel/Part 10/Scene.md"), None);
        assert_eq!(previous("Novel/Part 2/B.md"), Some("Novel/Intro.md"));
        assert_eq!(previous("Novel/Intro.md"), None);
        assert_eq!(next("Other/Elsewhere.md"), None);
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
                ("Novel/Part 2/B.md".to_string(), 2),
                ("Novel/Part 2/A.md".to_string(), 2),
                ("Novel/Part 2/Scene.md".to_string(), 2),
                ("Novel/Part 10".to_string(), 1),
                ("Novel/Part 10/Scene.md".to_string(), 2),
            ]
        );
    }

    #[test]
    fn folders_can_be_put_in_an_order_of_their_own() {
        let entries = outline(
            [],
            ["Novel/Act 1", "Novel/Act 2", "Novel/Prologue"],
            "Novel",
            |path| (path == "Novel/Prologue").then(|| "0000".to_string()),
            title,
        );
        let labels: Vec<_> = entries.iter().map(|e| e.label.as_str()).collect();
        assert_eq!(labels, ["Prologue", "Act 1", "Act 2"]);
    }

    #[test]
    fn a_folder_inside_a_binder_lists_only_its_own() {
        let inner = outline(
            ["Novel/Part 2/A.md", "Novel/Intro.md"],
            ["Novel/Part 2"],
            "Novel/Part 2",
            |_| None,
            title,
        );
        assert_eq!(inner.len(), 1);
        assert_eq!(inner[0].label, "A");
    }

    #[test]
    fn empty_and_left_out_folders_get_no_heading() {
        let excluded: HashSet<String> = ["Novel/Part 10".to_string()].into();
        let items = items(&sample(), true, &excluded);
        let headings: Vec<&str> = items
            .iter()
            .filter_map(|item| match item {
                ExportItem::Heading { text, .. } => Some(text.as_str()),
                ExportItem::Document { .. } => None,
            })
            .collect();
        assert_eq!(headings, ["Part 2"]);
        let documents: Vec<(&str, Option<&str>)> = items
            .iter()
            .filter_map(|item| match item {
                ExportItem::Document { name, title } => Some((name.as_str(), title.as_deref())),
                ExportItem::Heading { .. } => None,
            })
            .collect();
        assert!(
            !documents
                .iter()
                .any(|(name, _)| *name == "Novel/Part 10/Scene.md")
        );
        assert_eq!(documents[0].1, Some("Intro"));
    }

    #[test]
    fn exclusion_covers_everything_inside() {
        let excluded: HashSet<String> = ["Novel/Part 2".to_string()].into();
        assert!(is_excluded("Novel/Part 2/A.md", &excluded));
        assert!(!is_excluded("Novel/Part 20/A.md", &excluded));
    }
}
