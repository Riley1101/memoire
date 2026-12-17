//! Pasted HTML as Markdown: a web page, a Word or Google Docs document, or
//! another app's rich text keeps its headings, lists, emphasis and links.
//! A port of the Svelte app's `html-paste.js`; the engine takes Markdown
//! (`InsertMarkdown`), so only what the document model can hold comes
//! through and everything else becomes its text.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;
use scraper::{ElementRef, Node};

/// A pattern compiled once.
macro_rules! regex {
    ($pattern:expr) => {{
        static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new($pattern).unwrap());
        &*RE
    }};
}

/// What to insert for a paste: the HTML's Markdown when there is HTML worth
/// reading, else the plain text. A code editor's HTML is only colouring,
/// so its plain text is taken instead.
pub fn pasted_markdown(plain: &str, html: Option<&str>) -> String {
    let Some(html) = html.filter(|h| !h.trim().is_empty()) else {
        return plain.to_owned();
    };
    let Some(body) = parse(html) else {
        return plain.to_owned();
    };
    if is_code_editor(&body) {
        return plain.to_owned();
    }
    let markdown = to_markdown(&body);
    if markdown.is_empty() {
        plain.to_owned()
    } else {
        markdown
    }
}

/// A parsed node: just what the conversion reads.
#[derive(Debug)]
enum Html {
    Text(String),
    Element {
        tag: String,
        attrs: HashMap<String, String>,
        children: Vec<Html>,
    },
}

impl Html {
    fn tag(&self) -> Option<&str> {
        match self {
            Html::Element { tag, .. } => Some(tag),
            Html::Text(_) => None,
        }
    }

    fn is(&self, name: &str) -> bool {
        self.tag() == Some(name)
    }

    fn attr(&self, name: &str) -> Option<&str> {
        match self {
            Html::Element { attrs, .. } => attrs.get(name).map(String::as_str),
            Html::Text(_) => None,
        }
    }

    fn children(&self) -> &[Html] {
        match self {
            Html::Element { children, .. } => children,
            Html::Text(_) => &[],
        }
    }

    fn style(&self) -> String {
        self.attr("style").unwrap_or_default().to_lowercase()
    }
}

/// The document's `<body>`.
fn parse(html: &str) -> Option<Html> {
    let document = scraper::Html::parse_document(html);
    let body = document
        .root_element()
        .children()
        .filter_map(ElementRef::wrap)
        .find(|e| e.value().name() == "body")?;
    Some(convert(body))
}

fn convert(element: ElementRef) -> Html {
    let children = element
        .children()
        .filter_map(|child| match child.value() {
            Node::Text(text) => Some(Html::Text(text.to_string())),
            Node::Element(_) => ElementRef::wrap(child).map(convert),
            _ => None,
        })
        .collect();
    Html::Element {
        tag: element.value().name().to_owned(),
        attrs: element
            .value()
            .attrs()
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect(),
        children,
    }
}

/// VS Code and its kin copy a monospace `white-space: pre` block of
/// coloured spans.
fn is_code_editor(body: &Html) -> bool {
    body.children()
        .iter()
        .find(|c| c.tag().is_some())
        .is_some_and(|first| {
            let style = first.style();
            first.is("div")
                && style.contains("monospace")
                && regex!(r"white-space:\s*pre\s*(;|$)").is_match(&style)
        })
}

/// Elements whose content is never text the writer meant.
const SKIP: &[&str] = &[
    "script", "style", "head", "meta", "link", "title", "template", "noscript", "button", "svg",
];

/// Elements that start a block of their own.
const BLOCK: &[&str] = &[
    "p",
    "div",
    "section",
    "article",
    "main",
    "header",
    "footer",
    "aside",
    "nav",
    "figure",
    "figcaption",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "blockquote",
    "ul",
    "ol",
    "li",
    "pre",
    "hr",
    "table",
    "dl",
    "dt",
    "dd",
    "address",
    "body",
    "html",
];

fn in_set(node: &Html, set: &[&str]) -> bool {
    node.tag().is_some_and(|t| set.contains(&t))
}

/// Markdown for a parsed fragment, or '' when it holds no text.
fn to_markdown(root: &Html) -> String {
    let nodes = match root {
        Html::Element { children, .. } => children.iter().collect(),
        Html::Text(_) => vec![root],
    };
    blocks(&nodes).join("\n\n").trim().to_owned()
}

/// Bold by tag or by style. Google Docs wraps a whole paste in a `<b>`
/// styled `font-weight:normal`, which is not bold.
fn is_bold(node: &Html) -> bool {
    let css = node.style();
    if regex!(r"font-weight:\s*(normal|[1-5]00)\b").is_match(&css) {
        return false;
    }
    node.is("strong") || node.is("b") || regex!(r"font-weight:\s*(bold|[6-9]00)\b").is_match(&css)
}

fn is_italic(node: &Html) -> bool {
    let css = node.style();
    if regex!(r"font-style:\s*normal\b").is_match(&css) {
        return false;
    }
    node.is("em") || node.is("i") || regex!(r"font-style:\s*italic\b").is_match(&css)
}

fn is_strike(node: &Html) -> bool {
    in_set(node, &["s", "del", "strike"])
        || regex!(r"text-decoration[^;]*line-through").is_match(&node.style())
}

/// The blocks in a list of nodes, as Markdown blocks. Inline content
/// between blocks becomes a paragraph.
fn blocks(nodes: &[&Html]) -> Vec<String> {
    let mut out = Vec::new();
    let mut pending: Vec<&Html> = Vec::new();
    let flush = |pending: &mut Vec<&Html>, out: &mut Vec<String>| {
        let text = paragraph(pending);
        if !text.is_empty() {
            out.push(text);
        }
        pending.clear();
    };
    for &node in nodes {
        if in_set(node, SKIP) {
            continue;
        }
        if in_set(node, BLOCK) {
            flush(&mut pending, &mut out);
            out.extend(block(node));
        } else if node.is("br") && pending.is_empty() {
            // A <br> between blocks is spacing, not a line of its own.
        } else {
            pending.push(node);
        }
    }
    flush(&mut pending, &mut out);
    out
}

fn paragraph(nodes: &[&Html]) -> String {
    let text = inline(nodes);
    let text = regex!(r"(?m)^[ \t]+|[ \t]+$").replace_all(&text, "");
    let text = regex!(r"\A\\\n|\\\n\z").replace_all(&text, "");
    if text.trim().is_empty() {
        String::new()
    } else {
        escape_line_start(&text)
    }
}

fn block(node: &Html) -> Vec<String> {
    let tag = node.tag().unwrap_or_default();
    let children: Vec<&Html> = node.children().iter().collect();
    if let Some(level) = tag
        .strip_prefix('h')
        .and_then(|n| n.parse::<usize>().ok())
        .filter(|n| (1..=6).contains(n))
    {
        let text = joined_lines(&inline(&children));
        return if text.is_empty() {
            vec![]
        } else {
            vec![format!("{} {text}", "#".repeat(level))]
        };
    }
    match tag {
        "hr" => vec!["---".into()],
        "pre" => vec![code_block(node)],
        "blockquote" => {
            let inner = blocks(&children).join("\n\n");
            if inner.is_empty() {
                return vec![];
            }
            let quoted: Vec<String> = inner
                .split('\n')
                .map(|line| {
                    if line.is_empty() {
                        ">".to_owned()
                    } else {
                        format!("> {line}")
                    }
                })
                .collect();
            vec![quoted.join("\n")]
        }
        "ul" | "ol" => vec![list(node)],
        "table" => vec![table(node)],
        _ => blocks(&children),
    }
}

/// Inline Markdown on one line: its hard breaks become spaces.
fn joined_lines(text: &str) -> String {
    regex!(r"\s*\\\n\s*")
        .replace_all(text, " ")
        .trim()
        .to_owned()
}

fn code_block(node: &Html) -> String {
    let source = node
        .children()
        .iter()
        .find(|c| c.is("code"))
        .unwrap_or(node);
    let class = source.attr("class").unwrap_or_default();
    let language = regex!(r"(?:^|\s)(?:language|lang)-([\w+-]+)")
        .captures(class)
        .map_or("", |c| c.get(1).map_or("", |m| m.as_str()));
    let text = text_of(source);
    let text = text.strip_suffix('\n').unwrap_or(&text);
    let fence = "`".repeat(3.max(longest_run(text, '`') + 1));
    format!("{fence}{language}\n{text}\n{fence}")
}

fn list(node: &Html) -> String {
    let ordered = node.is("ol");
    let mut number = node
        .attr("start")
        .and_then(|s| s.trim().parse::<u64>().ok())
        .filter(|n| *n != 0)
        .unwrap_or(1);
    let mut items: Vec<String> = Vec::new();
    for item in node.children() {
        if item.is("ul") || item.is("ol") {
            // A list nested straight in a list, as some editors write it:
            // it belongs to the item before.
            let nested = list(item);
            let nested = regex!(r"(?m)^").replace_all(&nested, "   ");
            if let Some(last) = items.last_mut() {
                last.push('\n');
                last.push_str(&nested);
            }
            continue;
        }
        if !item.is("li") {
            continue;
        }
        let checkbox = find_checkbox(item);
        let marker = if ordered {
            number += 1;
            format!("{}. ", number - 1)
        } else {
            "- ".to_owned()
        };
        let task = match checkbox {
            Some(b) if b.attr("checked").is_some() => "[x] ",
            Some(_) => "[ ] ",
            None => "",
        };
        let children: Vec<&Html> = item
            .children()
            .iter()
            .filter(|c| !checkbox.is_some_and(|b| std::ptr::eq(*c, b)))
            .collect();
        let body = blocks(&children).join("\n");
        let pad = format!("\n{}", " ".repeat(marker.len()));
        let body = body.replace('\n', &pad);
        let body = regex!(r"(?m)\n\s+$").replace_all(&body, "\n");
        items.push(format!("{marker}{task}{body}"));
    }
    items.join("\n")
}

fn is_checkbox(node: &Html) -> bool {
    node.is("input") && node.attr("type") == Some("checkbox")
}

fn find_checkbox(item: &Html) -> Option<&Html> {
    item.children().iter().find_map(|child| {
        if is_checkbox(child) {
            Some(child)
        } else if child.is("p") {
            child.children().iter().find(|c| is_checkbox(c))
        } else {
            None
        }
    })
}

fn table(node: &Html) -> String {
    fn walk(node: &Html, rows: &mut Vec<Vec<String>>) {
        if node.is("tr") {
            rows.push(
                node.children()
                    .iter()
                    .filter(|c| c.is("td") || c.is("th"))
                    .map(|cell| {
                        let children: Vec<&Html> = cell.children().iter().collect();
                        joined_lines(&inline(&children)).replace('|', "\\|")
                    })
                    .collect(),
            );
            return;
        }
        for child in node.children() {
            walk(child, rows);
        }
    }
    let mut rows = Vec::new();
    walk(node, &mut rows);
    let Some(width) = rows.iter().map(Vec::len).max() else {
        return String::new();
    };
    let line = |row: &[String]| {
        let cells: Vec<&str> = (0..width)
            .map(|i| row.get(i).map_or("", String::as_str))
            .collect();
        format!("| {} |", cells.join(" | "))
    };
    let mut out = vec![
        line(&rows[0]),
        format!("| {} |", vec!["---"; width].join(" | ")),
    ];
    out.extend(rows[1..].iter().map(|row| line(row)));
    out.join("\n")
}

/// Inline content as Markdown: emphasis, links, code, images and line
/// breaks. Whitespace is collapsed the way the browser would draw it.
fn inline(nodes: &[&Html]) -> String {
    let mut out = String::new();
    for &node in nodes {
        let (tag, children) = match node {
            Html::Text(value) => {
                out.push_str(&escape_text(&regex!(r"\s+").replace_all(value, " ")));
                continue;
            }
            Html::Element { tag, children, .. } => (tag.as_str(), children),
        };
        if SKIP.contains(&tag) {
            continue;
        }
        match tag {
            "br" => {
                out.push_str("\\\n");
                continue;
            }
            "img" => {
                if let Some(src) = node.attr("src").filter(|s| !s.is_empty()) {
                    let alt = escape_text(node.attr("alt").unwrap_or_default());
                    out.push_str(&format!("![{alt}]({})", destination(src)));
                }
                continue;
            }
            "code" => {
                let text = regex!(r"\s+").replace_all(&text_of(node), " ").into_owned();
                if !text.is_empty() {
                    let ticks = "`".repeat(longest_run(&text, '`') + 1);
                    let pad = if text.starts_with('`') || text.ends_with('`') {
                        " "
                    } else {
                        ""
                    };
                    out.push_str(&format!("{ticks}{pad}{text}{pad}{ticks}"));
                }
                continue;
            }
            _ => {}
        }
        let children: Vec<&Html> = children.iter().collect();
        let mut inner = inline(&children);
        if tag == "a"
            && let Some(href) = node.attr("href")
            && !href.is_empty()
            && !href.starts_with("javascript:")
        {
            inner = if inner.trim().is_empty() {
                String::new()
            } else {
                format!("[{inner}]({})", destination(href))
            };
        }
        if is_strike(node) {
            inner = wrap(&inner, "~~");
        }
        if is_italic(node) {
            inner = wrap(&inner, "*");
        }
        if is_bold(node) {
            inner = wrap(&inner, "**");
        }
        out.push_str(&inner);
    }
    out
}

/// Wraps text in an emphasis marker, keeping the spaces at either end
/// outside it: `** bold**` is not bold in Markdown.
fn wrap(text: &str, marker: &str) -> String {
    let core = text.trim();
    if core.is_empty() {
        return text.to_owned();
    }
    let start = text.len() - text.trim_start().len();
    let end = start + core.len();
    format!("{}{marker}{core}{marker}{}", &text[..start], &text[end..])
}

/// A link or image destination, in angle brackets when it has spaces or
/// parentheses.
fn destination(url: &str) -> String {
    if url.chars().any(|c| c.is_whitespace() || "()<>".contains(c)) {
        format!("<{}>", url.replace('<', "%3C").replace('>', "%3E"))
    } else {
        url.to_owned()
    }
}

/// Text that Markdown would otherwise read as syntax.
fn escape_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if "\\`*_[]<".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// A paragraph's first characters, where Markdown would read a heading, a
/// quote, a list or a rule.
fn escape_line_start(text: &str) -> String {
    if text.starts_with(['#', '>', '+', '-']) {
        return format!("\\{text}");
    }
    let digits = text.len() - text.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    if digits > 0 && text[digits..].starts_with(['.', ')']) {
        return format!("{}\\{}", &text[..digits], &text[digits..]);
    }
    text.to_owned()
}

/// All the text under a node, verbatim.
fn text_of(node: &Html) -> String {
    match node {
        Html::Text(value) => value.clone(),
        Html::Element { tag, .. } if tag == "br" => "\n".into(),
        Html::Element { children, .. } => children.iter().map(text_of).collect(),
    }
}

fn longest_run(text: &str, character: char) -> usize {
    let (mut longest, mut run) = (0, 0);
    for c in text.chars() {
        run = if c == character { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    longest
}

#[cfg(test)]
mod tests {
    use super::*;

    fn md(html: &str) -> String {
        to_markdown(&parse(html).unwrap())
    }

    #[test]
    fn keeps_headings_paragraphs_and_emphasis() {
        assert_eq!(
            md("<h2>Part one</h2><p>A <strong>bold</strong> and <em>soft</em> word.</p>"),
            "## Part one\n\nA **bold** and *soft* word."
        );
    }

    #[test]
    fn keeps_the_spaces_at_an_emphasis_edge_outside_it() {
        assert_eq!(md("<p>a<b> bold </b>b</p>"), "a **bold** b");
    }

    #[test]
    fn reads_google_docs_styling_and_its_not_bold_wrapper() {
        assert_eq!(
            md(
                r#"<b style="font-weight:normal;" id="docs-internal-guid-1"><p><span style="font-weight:700">Loud</span> <span style="font-style:italic">soft</span></p></b>"#
            ),
            "**Loud** *soft*"
        );
    }

    #[test]
    fn keeps_links_and_images() {
        assert_eq!(
            md(r#"<p><a href="https://x.org/a b">here</a><img src="p.png" alt="pic"></p>"#),
            "[here](<https://x.org/a b>)![pic](p.png)"
        );
    }

    #[test]
    fn drops_script_links() {
        assert_eq!(md(r#"<p><a href="javascript:alert(1)">x</a></p>"#), "x");
    }

    #[test]
    fn writes_lists_nested_and_task_lists() {
        assert_eq!(
            md(
                r#"<ul><li>one<ul><li>inner</li></ul></li><li><input type="checkbox" checked>done</li></ul><ol start="3"><li>three</li></ol>"#
            ),
            "- one\n  - inner\n- [x] done\n\n3. three"
        );
    }

    #[test]
    fn writes_a_code_block_with_its_language_and_inline_code() {
        assert_eq!(
            md(
                "<pre><code class=\"language-js\">let a = `b`;\n</code></pre><p>run <code>ls</code></p>"
            ),
            "```js\nlet a = `b`;\n```\n\nrun `ls`"
        );
    }

    #[test]
    fn writes_a_table() {
        assert_eq!(
            md("<table><tr><th>A</th><th>B</th></tr><tr><td>1</td><td>x|y</td></tr></table>"),
            "| A | B |\n| --- | --- |\n| 1 | x\\|y |"
        );
    }

    #[test]
    fn escapes_what_markdown_would_read_as_syntax() {
        assert_eq!(
            md("<p># not a heading *or* [link]</p><p>1. not a list</p>"),
            "\\# not a heading \\*or\\* \\[link\\]\n\n1\\. not a list"
        );
    }

    #[test]
    fn quotes_a_blockquote_and_skips_scripts_and_styles() {
        assert_eq!(
            md("<style>p{}</style><blockquote><p>said</p><p>twice</p></blockquote>"),
            "> said\n>\n> twice"
        );
    }

    #[test]
    fn turns_br_into_a_hard_break() {
        assert_eq!(md("<p>line<br>next</p>"), "line\\\nnext");
    }

    #[test]
    fn reads_a_clipboard_fragment() {
        let html = "<meta charset='utf-8'><html><body><!--StartFragment--><p>Hi <i>there</i></p><!--EndFragment--></body></html>";
        assert_eq!(pasted_markdown("Hi there", Some(html)), "Hi *there*");
    }

    #[test]
    fn takes_a_code_editors_plain_text() {
        let html = r#"<meta charset='utf-8'><div style="color: #ccc;font-family: 'Droid Sans Mono', monospace;white-space: pre;"><div><span>let a = 1;</span></div></div>"#;
        assert_eq!(pasted_markdown("let a = 1;", Some(html)), "let a = 1;");
        assert_eq!(pasted_markdown("plain", None), "plain");
    }
}
