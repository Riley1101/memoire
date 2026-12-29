//! A writing's or folder's name in the library: its `/`-separated path under
//! the content directory, such as `Novel/Chapter 1/Scene.md`.

/// The folder a name is in: `Novel/Chapter 1`, or `""` at the top level.
pub fn dir(name: &str) -> &str {
    parent(name).unwrap_or_default()
}

pub fn parent(name: &str) -> Option<&str> {
    name.rsplit_once('/').map(|(dir, _)| dir)
}

pub fn base(name: &str) -> &str {
    name.rsplit_once('/').map_or(name, |(_, base)| base)
}

pub fn title(name: &str) -> &str {
    let base = base(name);
    base.strip_suffix(".md").unwrap_or(base)
}

pub fn top(name: &str) -> &str {
    name.split_once('/').map_or(name, |(top, _)| top)
}

pub fn binder(name: &str) -> Option<&str> {
    name.split_once('/').map(|(binder, _)| binder)
}

pub fn join(dir: &str, base: &str) -> String {
    if dir.is_empty() {
        base.to_string()
    } else {
        format!("{dir}/{base}")
    }
}

pub fn sibling(name: &str, base: &str) -> String {
    join(dir(name), base)
}

pub fn is_within(name: &str, folder: &str) -> bool {
    name.strip_prefix(folder)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

pub fn after_move(name: &str, from: &str, to: &str) -> Option<String> {
    is_within(name, from).then(|| format!("{to}{}", &name[from.len()..]))
}

pub fn moved(name: &str, from: &str, to: &str, folder: bool) -> Option<String> {
    if folder {
        after_move(name, from, to)
    } else {
        (name == from).then(|| to.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_move_takes_along_only_what_is_inside() {
        assert_eq!(
            after_move("Novel/A.md", "Novel", "Book").unwrap(),
            "Book/A.md"
        );
        assert_eq!(after_move("Novel", "Novel", "Book").unwrap(), "Book");
        assert_eq!(after_move("Novella/A.md", "Novel", "Book"), None);
        assert!(!is_within("Novel", "Novel/Part 1"));
        assert_eq!(moved("Novel/A.md", "Novel", "Book", false), None);
        assert_eq!(moved("A.md", "A.md", "B.md", false).unwrap(), "B.md");
    }

    #[test]
    fn a_nested_name_comes_apart() {
        let name = "Novel/Chapter 1/Scene.md";
        assert_eq!(dir(name), "Novel/Chapter 1");
        assert_eq!(base(name), "Scene.md");
        assert_eq!(title(name), "Scene");
        assert_eq!(top(name), "Novel");
        assert_eq!(binder(name), Some("Novel"));
        assert_eq!(sibling(name, "Other.md"), "Novel/Chapter 1/Other.md");
    }

    #[test]
    fn a_top_level_name_has_no_folder() {
        assert_eq!(dir("Scene.md"), "");
        assert_eq!(parent("Scene.md"), None);
        assert_eq!(base("Scene.md"), "Scene.md");
        assert_eq!(top("Scene.md"), "Scene.md");
        assert_eq!(binder("Scene.md"), None);
        assert_eq!(sibling("Scene.md", "Other.md"), "Other.md");
    }
}
