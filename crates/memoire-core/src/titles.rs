//! What a writing is called. The title is the filename, so renaming one
//! renames the other. `title` in the front matter is there only when a
//! filename can't hold the real title ("Who Goes There?"), and counts only
//! while it still fits the filename: a file renamed elsewhere, or a `title`
//! another app wrote, never hides the name.
//!
//! Files from elsewhere often say their title twice, as `02 Terms.md` with
//! `# Terms` at the top. `settle` keeps one: the number becomes the saved
//! order and the heading leaves the text. A name whose words aren't the
//! heading's is left alone, so "12 Angry Men" stays as it is.

use crate::export::{front_matter_value, is_screenplay};
use crate::library::{ORDER_STEP, compare_places, first_free, order_key};
use editor_core::frontmatter;
use pulldown_cmark::{Event, Parser};
use std::cmp::Ordering;
use std::ops::Range;

const UNTITLED: &str = "Untitled";
const LONGEST: usize = 120;
pub const LINK: &str = "#writing/";

pub fn file_stem(title: &str) -> String {
    let spaced: String = title
        .chars()
        .map(|c| {
            if "/\\:*?\"<>|".contains(c) || c.is_control() {
                ' '
            } else {
                c
            }
        })
        .collect();
    let words = spaced.split_whitespace().collect::<Vec<_>>().join(" ");
    let short: String = words
        .trim_matches(['.', ' '])
        .chars()
        .take(LONGEST)
        .collect();
    let short = short.trim_end_matches(['.', ' ']);
    if short.is_empty() {
        UNTITLED.to_string()
    } else {
        short.to_string()
    }
}

fn without_count(stem: &str) -> &str {
    match stem.rsplit_once(' ') {
        Some((rest, n)) if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) => rest,
        _ => stem,
    }
}

pub fn is_untitled(title: &str) -> bool {
    matches!(
        without_count(title.trim()),
        "" | UNTITLED | "Untitled Screenplay"
    )
}

fn fits(stem: &str, title: &str) -> bool {
    let wanted = file_stem(title);
    stem == wanted || without_count(stem) == wanted
}

pub fn shown(name: &str, saved: Option<&str>) -> String {
    let stem = crate::name::title(name).trim();
    saved
        .map(str::trim)
        .filter(|title| !title.is_empty() && fits(stem, title))
        .unwrap_or(stem)
        .to_string()
}

pub fn of(name: &str, text: &str) -> String {
    shown(name, front_matter_value(text, "title").as_deref())
}

pub fn to_save<'a>(stem: &str, title: &'a str) -> Option<&'a str> {
    let title = title.trim();
    (!title.is_empty() && title != stem).then_some(title)
}

pub fn with_value(text: &str, key: &str, value: &str) -> String {
    let split = frontmatter::split(text);
    let mut lines = Vec::new();
    let mut dropping = false;
    for line in split.map_or("", |s| s.inner).lines() {
        dropping = match line.split_once(':') {
            Some((k, _)) if k == key => true,
            _ => dropping && line.starts_with(char::is_whitespace),
        };
        if !dropping {
            lines.push(line.to_string());
        }
    }
    lines.push(format!("{key}: {}", serde_json::json!(value)));
    let body = split.map_or(text, |s| s.body);
    format!(
        "---\n{}\n---\n\n{}",
        lines.join("\n"),
        body.trim_start_matches(['\r', '\n'])
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tidied {
    pub title: String,
    pub number: Option<usize>,
    pub text: String,
}

fn words(text: &str) -> String {
    text.chars()
        .filter(|c| !matches!(c, '\'' | '’'))
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect::<String>()
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn numbered(stem: &str) -> Option<(usize, &str)> {
    let rest = stem.trim_start_matches(|c: char| c.is_ascii_digit());
    let digits = &stem[..stem.len() - rest.len()];
    let name = rest.trim_start_matches([' ', '.', '-', '_', ')']);
    if digits.is_empty() || digits.len() > 4 || name.is_empty() || name.len() == rest.len() {
        return None;
    }
    Some((digits.parse().ok()?, name))
}

fn heading_text(line: &str) -> Option<String> {
    let level = line.chars().take_while(|c| *c == '#').count();
    if !(1..=6).contains(&level) || !line[level..].starts_with([' ', '\t']) {
        return None;
    }
    Some(plain(line))
}

pub fn plain(markdown: &str) -> String {
    let text: String = Parser::new(markdown)
        .filter_map(|event| match event {
            Event::Text(text) | Event::Code(text) => Some(text.into_string()),
            _ => None,
        })
        .collect();
    text.trim().to_string()
}

pub fn first_heading(text: &str) -> Option<String> {
    let body = crate::export::strip_front_matter(text);
    heading_text(body.lines().next()?)
}

pub fn tidy(stem: &str, text: &str) -> Option<Tidied> {
    if is_screenplay(text) {
        return None;
    }
    let title = first_heading(text)?;
    let said = words(&title);
    if said.is_empty() {
        return None;
    }
    let number = if words(stem) == said {
        None
    } else {
        let (number, _) = numbered(stem).filter(|(_, name)| words(name) == said)?;
        Some(number)
    };
    let body = crate::export::strip_front_matter(text);
    let rest = body
        .split_once('\n')
        .map_or("", |(_, rest)| rest)
        .trim_start_matches(['\r', '\n']);
    let text = match frontmatter::split(text) {
        Some(split) => format!("{}\n\n{rest}", split.block.trim_end()),
        None => rest.to_string(),
    };
    Some(Tidied {
        title,
        number,
        text,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settled {
    pub stem: String,
    pub title: String,
    pub text: String,
    pub tidied: bool,
}

pub fn settle(files: &[(String, String)]) -> Vec<Settled> {
    let mut used: Vec<String> = Vec::new();
    let mut settled = Vec::new();
    for (i, (stem, text)) in files.iter().enumerate() {
        let tidied = tidy(stem, text);
        let wanted = tidied
            .as_ref()
            .map_or_else(|| stem.clone(), |t| file_stem(&t.title));
        let free = first_free(&wanted, |candidate| {
            used.iter().any(|name| name.eq_ignore_ascii_case(candidate))
                || (tidied.is_some()
                    && files
                        .iter()
                        .enumerate()
                        .any(|(j, (name, _))| j != i && name.eq_ignore_ascii_case(candidate)))
        });
        used.push(free.clone());
        settled.push(match tidied {
            Some(t) => Settled {
                text: match to_save(&free, &t.title) {
                    Some(title) => with_value(&t.text, "title", title),
                    None => t.text,
                },
                stem: free,
                title: t.title,
                tidied: true,
            },
            None => Settled {
                title: of(stem, text),
                stem: free,
                text: text.clone(),
                tidied: false,
            },
        });
    }
    let place = |s: &Settled| {
        (
            front_matter_value(&s.text, "order"),
            format!("{}.md", s.stem),
        )
    };
    let moved = settled.iter().any(|s| s.tidied)
        && settled.windows(2).any(|pair| {
            let ((a, a_name), (b, b_name)) = (place(&pair[0]), place(&pair[1]));
            compare_places((a.as_deref(), &a_name), (b.as_deref(), &b_name)) == Ordering::Greater
        });
    if moved {
        for (i, s) in settled.iter_mut().enumerate() {
            s.text = with_value(&s.text, "order", &order_key((i + 1) * ORDER_STEP));
        }
    }
    settled
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub from: String,
    pub to: String,
    pub before: String,
    pub title: String,
    pub old_text: String,
    pub text: String,
}

impl Change {
    pub fn is_title(&self) -> bool {
        self.from != self.to || self.before != self.title || self.loses_heading()
    }

    fn loses_heading(&self) -> bool {
        first_heading(&self.old_text) != first_heading(&self.text)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kept {
    pub title: String,
    pub heading: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    pub changes: Vec<Change>,
    pub kept: Vec<Kept>,
}

impl Plan {
    pub fn titles(&self) -> usize {
        self.changes.iter().filter(|c| c.is_title()).count()
    }
}

pub fn plan(files: &[(String, String)]) -> Plan {
    let mut folders: Vec<(&str, Vec<&(String, String)>)> = Vec::new();
    for file in files {
        let dir = crate::name::dir(&file.0);
        match folders.iter_mut().find(|(known, _)| *known == dir) {
            Some((_, inside)) => inside.push(file),
            None => folders.push((dir, vec![file])),
        }
    }
    let mut plan = Plan::default();
    for (dir, inside) in folders {
        let stems: Vec<(String, String)> = inside
            .iter()
            .map(|(name, text)| (crate::name::title(name).to_string(), text.clone()))
            .collect();
        for ((name, text), new) in inside.into_iter().zip(settle(&stems)) {
            let before = of(name, text);
            if !new.tidied && numbered(&before).is_some() {
                plan.kept.push(Kept {
                    title: before.clone(),
                    heading: first_heading(text),
                });
            }
            if new.tidied || new.text != *text {
                plan.changes.push(Change {
                    from: name.clone(),
                    to: if new.tidied {
                        crate::name::join(dir, &format!("{}.md", new.stem))
                    } else {
                        name.clone()
                    },
                    before,
                    title: new.title,
                    old_text: text.clone(),
                    text: new.text,
                });
            }
        }
    }
    plan
}

pub fn encode_link(name: &str) -> String {
    crate::url::encode_component(name)
        .replace('(', "%28")
        .replace(')', "%29")
}

fn target_end(target: &str, bracketed: bool) -> usize {
    let mut depth = 0;
    for (at, c) in target.char_indices() {
        match c {
            '\n' | '"' => return at,
            '>' if bracketed => return at,
            '(' if !bracketed => depth += 1,
            ')' if !bracketed && depth == 0 => return at,
            ')' if !bracketed => depth -= 1,
            _ => {}
        }
    }
    target.len()
}

fn links(text: &str) -> Vec<(Range<usize>, String)> {
    let mut found = Vec::new();
    for (at, _) in text.match_indices("](") {
        let opened = at + 2;
        let rest = &text[opened..];
        let bracketed = rest.starts_with('<');
        let Some(target) = rest[usize::from(bracketed)..].strip_prefix(LINK) else {
            continue;
        };
        let start = opened + usize::from(bracketed) + LINK.len();
        let target = target[..target_end(target, bracketed)].trim_end();
        found.push((
            start..start + target.len(),
            crate::url::percent_decode(target),
        ));
    }
    found
}

pub fn links_to(text: &str, name: &str) -> bool {
    links(text).iter().any(|(_, target)| target == name)
}

pub fn relink(text: &str, follow: impl Fn(&str) -> Option<String>) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut done = 0;
    for (range, target) in links(text) {
        if let Some(to) = follow(&target) {
            out.push_str(&text[done..range.start]);
            out.push_str(&encode_link(&to));
            done = range.end;
        }
    }
    (done > 0).then(|| out + &text[done..])
}

pub fn relink_href(href: &str, follow: impl Fn(&str) -> Option<String>) -> Option<String> {
    let to = follow(&crate::url::percent_decode(href.strip_prefix(LINK)?))?;
    Some(format!("{LINK}{}", encode_link(&to)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, text: &str) -> (String, String) {
        (name.to_string(), text.to_string())
    }

    #[test]
    fn a_saved_title_counts_only_while_it_fits_the_file() {
        assert_eq!(file_stem("Who Goes There?"), "Who Goes There");
        assert_eq!(file_stem("  A  new/day: "), "A new day");
        assert_eq!(file_stem("Ends..."), "Ends");
        assert_eq!(file_stem("???"), "Untitled");
        let title = Some("Who Goes There?");
        assert_eq!(shown("N/Who Goes There.md", title), "Who Goes There?");
        assert_eq!(shown("N/Who Goes There 2.md", title), "Who Goes There?");
        assert_eq!(shown("N/The Bell.md", title), "The Bell");
        assert_eq!(shown("N/Part 2.md", None), "Part 2");
    }

    #[test]
    fn only_the_apps_own_placeholder_is_untitled() {
        assert!(is_untitled("Untitled"));
        assert!(is_untitled("Untitled 3"));
        assert!(is_untitled("Untitled Screenplay 2"));
        assert!(!is_untitled("Untitled Goose"));
        assert!(!is_untitled("1984"));
    }

    #[test]
    fn a_number_goes_only_when_the_heading_says_the_same() {
        let t = tidy("02 Terms", "# Terms\n\nBy noon.").unwrap();
        assert_eq!(
            (t.title.as_str(), t.number, t.text.as_str()),
            ("Terms", Some(2), "By noon.")
        );
        let t = tidy(
            "03-who-goes-there",
            "---\nstatus: Done\n---\n\n## Who *Goes* There?\nHm.",
        );
        assert_eq!(t.as_ref().unwrap().title, "Who Goes There?");
        assert_eq!(t.unwrap().text, "---\nstatus: Done\n---\n\nHm.");
        let t = tidy("12 Angry Men", "# 12 Angry Men\n\nA.").unwrap();
        assert_eq!((t.title.as_str(), t.number), ("12 Angry Men", None));
        assert_eq!(tidy("12 Angry Men", "No heading."), None);
        assert_eq!(tidy("02 Terms", "# The Bargain\n\nA."), None);
        assert_eq!(tidy("02 Terms", "Text.\n\n# Terms"), None);
    }

    #[test]
    fn a_plan_keeps_the_order_and_says_what_stays() {
        let files = [
            file("N/01 Terms.md", "# Terms\n\nA."),
            file("N/02 Boast.md", "# Boast\n\nB."),
            file("N/04 Dusk.md", "# The Bargain\n\nC."),
            file("Else/Terms.md", "D."),
        ];
        let plan = plan(&files);
        assert_eq!(plan.titles(), 2);
        let to: Vec<_> = plan.changes.iter().map(|c| c.to.as_str()).collect();
        assert_eq!(to, ["N/Terms.md", "N/Boast.md", "N/04 Dusk.md"]);
        assert_eq!(plan.changes[0].text, "---\norder: \"0010\"\n---\n\nA.");
        assert_eq!(
            plan.changes[2].text,
            "---\norder: \"0030\"\n---\n\n# The Bargain\n\nC."
        );
        assert_eq!(plan.kept[0].heading.as_deref(), Some("The Bargain"));
    }

    #[test]
    fn two_of_the_same_title_get_two_files() {
        let settled = settle(&[
            file("01 Night", "# Night\n\nA."),
            file("02 Night", "# Night\n\nB."),
        ]);
        assert_eq!(settled[0].stem, "Night");
        assert_eq!(settled[1].stem, "Night 2");
        assert_eq!(of("Night 2.md", &settled[1].text), "Night");
        assert_eq!(
            front_matter_value(&settled[1].text, "order").as_deref(),
            Some("0020")
        );
    }

    #[test]
    fn links_follow_the_files() {
        let moved = |name: &str| (name == "N/02 Terms.md").then(|| "N/Terms (a).md".to_string());
        let text = "[x](#writing/N%2F02%20Terms.md) [y](#writing/N/02 Terms.md) [z](#writing/O.md)";
        assert_eq!(
            relink(text, moved).unwrap(),
            "[x](#writing/N%2FTerms%20%28a%29.md) [y](#writing/N%2FTerms%20%28a%29.md) [z](#writing/O.md)"
        );
        assert_eq!(relink("[z](#writing/O.md)", moved), None);
    }

    #[test]
    fn a_link_to_a_name_with_brackets_is_found_however_it_is_written() {
        let name = "N/Ann (Lead).md";
        for text in [
            "[a](#writing/N%2FAnn%20(Lead).md), b",
            "[a](<#writing/N%2FAnn%20(Lead).md>), b",
            "[a](#writing/N%2FAnn%20%28Lead%29.md \"Ann\"), b",
        ] {
            assert!(links_to(text, name), "{text}");
            let fresh = relink(text, |n| (n == name).then(|| "N/Bo.md".into())).unwrap();
            assert!(links_to(&fresh, "N/Bo.md"), "{fresh}");
            assert!(fresh.ends_with("), b"), "{fresh}");
        }
        assert!(!links_to("[a](#writing/N/Ann.md)", name));
    }

    #[test]
    fn a_value_replaces_the_old_one_and_keeps_the_rest() {
        let text = "---\ntitle: >\n  Old\n  one\ntags: [a]\n---\nBody";
        assert_eq!(
            with_value(text, "title", "New?"),
            "---\ntags: [a]\ntitle: \"New?\"\n---\n\nBody"
        );
    }
}
