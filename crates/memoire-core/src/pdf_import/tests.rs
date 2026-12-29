//! PDFs made by Memoire's own export, read back, and pages laid out by hand
//! for what the export never does.

use super::layout::{Bookmark, PlacedGlyph, rebuild};
use super::*;
use crate::pdf::{PageSize, PdfLayout, typeset};

const WIDTH: f64 = 0.5;

fn put(page: &mut Vec<PlacedGlyph>, x: f64, y: f64, size: f64, text: &str) {
    let mut bold = false;
    let mut x = x;
    for c in text.chars() {
        if c == '*' {
            bold = !bold;
            continue;
        }
        let end = x + size * WIDTH;
        if c != ' ' {
            page.push(PlacedGlyph {
                text: c.to_string(),
                x,
                end,
                y,
                size,
                bold,
                italic: false,
            });
        }
        x = end;
    }
}

fn body(text: &str) -> DocBlock {
    DocBlock::Body(text.to_owned())
}

fn prose(page: &mut Vec<PlacedGlyph>, from: f64, lines: usize) {
    for i in 0..lines {
        put(page, 50., from + i as f64 * 14., 10., &"word ".repeat(12));
    }
}

fn page_of_prose() -> Vec<PlacedGlyph> {
    let mut page = Vec::new();
    prose(&mut page, 100., 20);
    page
}

fn texts(blocks: &[DocBlock]) -> Vec<String> {
    blocks
        .iter()
        .map(|block| match block {
            DocBlock::Title(t) => format!("title {t}"),
            DocBlock::Heading(level, t) => format!("{level} {t}"),
            DocBlock::Body(t) => t.clone(),
        })
        .collect()
}

#[test]
fn indents_hyphens_and_short_lines() {
    let mut page = page_of_prose();
    put(
        &mut page,
        65.,
        380.,
        10.,
        "The *lanterns* were lit again, and extraor-",
    );
    put(
        &mut page,
        50.,
        394.,
        10.,
        "dinary it was, on the well-worn quay and by the well-",
    );
    put(&mut page, 50., 408., 10., "worn steps.");
    put(&mut page, 65., 422., 10., "She left.");
    let layout = rebuild(vec![page], &[]);
    assert_eq!(
        layout.blocks[1..],
        [
            body(
                "The **lanterns** were lit again, and extraordinary it was, on the well-worn quay and by the well-worn steps."
            ),
            body("She left."),
        ]
    );
}

#[test]
fn a_paragraph_runs_over_the_page_and_past_its_footnote() {
    let mut first = page_of_prose();
    put(
        &mut first,
        65.,
        380.,
        10.,
        "It began on a night like any other in the harbour and so",
    );
    put(&mut first, 50., 480., 7., "1 A note.");
    let mut second = Vec::new();
    put(&mut second, 50., 100., 10., "it went on.");
    let layout = rebuild(vec![first, second], &[]);
    assert_eq!(
        layout.blocks[1..],
        [
            body("It began on a night like any other in the harbour and so it went on."),
            body("1 A note."),
        ]
    );
}

#[test]
fn running_heads_and_page_numbers_go_but_repeated_speech_stays() {
    let pages = (0..4)
        .map(|i| {
            let mut page = page_of_prose();
            put(&mut page, 50., 50., 10., "THE NIGHT HARBOUR");
            put(&mut page, 65., 380., 10., "“No,” she said.");
            put(&mut page, 200., 600., 10., &format!("{}", i + 7));
            page
        })
        .collect();
    let found = texts(&rebuild(pages, &[]).blocks).join("\n");
    assert!(!found.contains("HARBOUR"), "{found}");
    assert!(!found.contains(|c: char| c.is_ascii_digit()), "{found}");
    assert_eq!(found.matches("“No,” she said.").count(), 4, "{found}");
}

#[test]
fn chapter_numbers_at_the_top_of_pages_are_kept() {
    let pages = (1..=3)
        .map(|n| {
            let mut page = page_of_prose();
            put(&mut page, 170., 50., 10., &format!("Chapter {n}"));
            page
        })
        .collect();
    let found = texts(&rebuild(pages, &[]).blocks);
    let headings: Vec<_> = found.iter().filter(|t| t.starts_with("1 ")).collect();
    assert_eq!(headings, ["1 Chapter 1", "1 Chapter 2", "1 Chapter 3"]);
}

#[test]
fn a_chapter_takes_the_title_under_its_number() {
    let mut pages = vec![Vec::new()];
    put(&mut pages[0], 100., 200., 30., "The Night Harbour");
    put(&mut pages[0], 150., 260., 14., "A. Writer");
    for (number, title) in [("ONE", "Fog"), ("TWO", "Low Tide")] {
        let mut page = Vec::new();
        put(&mut page, 150., 40., 14., &format!("CHAPTER {number}"));
        put(&mut page, 150., 62., 18., title);
        prose(&mut page, 100., 20);
        pages.push(page);
    }
    let found = texts(&rebuild(pages, &[]).blocks);
    assert_eq!(
        found[..3],
        ["title The Night Harbour", "A. Writer", "1 CHAPTER ONE: Fog"]
    );
    assert_eq!(found[4], "1 CHAPTER TWO: Low Tide");
}

#[test]
fn bookmarks_name_headings_that_look_like_text() {
    let mut page = page_of_prose();
    put(&mut page, 50., 394., 10., "Winter");
    prose(&mut page, 422., 3);
    put(&mut page, 50., 478., 10., "Spring");
    prose(&mut page, 506., 3);
    let bookmarks = ["Winter", "Spring"].map(|title| Bookmark {
        level: 1,
        title: title.into(),
    });
    let found = texts(&rebuild(vec![page], &bookmarks).blocks);
    assert_eq!((&*found[1], &*found[3]), ("1 Winter", "1 Spring"));
}

#[test]
fn a_drop_cap_joins_its_word() {
    let mut page = Vec::new();
    put(&mut page, 50., 128., 40., "T");
    put(
        &mut page,
        72.,
        100.,
        10.,
        "he harbour lay quiet under the thin fog, as it did ev-",
    );
    put(
        &mut page,
        72.,
        114.,
        10.,
        "ery year, and nobody on the long quay spoke of it in",
    );
    put(&mut page, 72., 128., 10., "those days.");
    prose(&mut page, 156., 20);
    let found = texts(&rebuild(vec![page], &[]).blocks);
    assert_eq!(
        found[0],
        "The harbour lay quiet under the thin fog, as it did every year, and nobody on the long quay spoke of it in those days."
    );
}

#[test]
fn scene_breaks_bullets_and_text_that_looks_like_markdown() {
    let mut page = page_of_prose();
    put(&mut page, 190., 394., 10., "#");
    put(&mut page, 50., 422., 10., "• a lamp");
    put(&mut page, 50., 436., 10., "• a rope");
    put(&mut page, 50., 464., 10., "1986. The records stop.");
    let found = texts(&rebuild(vec![page], &[]).blocks);
    assert_eq!(
        found[1..],
        ["***", "- a lamp", "- a rope", "1986\\. The records stop."]
    );
}

#[test]
fn a_printed_table_of_contents_is_left_out() {
    let mut contents = Vec::new();
    put(&mut contents, 50., 60., 18., "Contents");
    for (i, title) in ["Fog", "Rope", "Tide"].iter().enumerate() {
        let y = 100. + i as f64 * 14.;
        put(
            &mut contents,
            50.,
            y,
            10.,
            &format!("{title} ........ {}", i + 2),
        );
    }
    let found = texts(&rebuild(vec![contents, page_of_prose()], &[]).blocks);
    assert_eq!(found.len(), 1, "{found:?}");
}

fn novel(manuscript: bool) -> Vec<u8> {
    let line = "The lanterns were lit along the _whole_ of the quay, and the extraordinary fog came in under them. ";
    let chapter = |title: &str| {
        let paragraph = line.repeat(4);
        format!(
            "# {title}\n\n{paragraph}\n\n“Now,” she said.\n\n{paragraph}\n\n---\n\n{paragraph}\n\n"
        )
    };
    let text = chapter("Arrival") + &chapter("Departure") + &chapter("Return");
    let events = pulldown_cmark::Parser::new(&text).collect();
    let typst = crate::pdf::events_to_typst(events, &mut Vec::new());
    let layout = PdfLayout {
        title: "The Night Harbour",
        author: "A. Writer",
        page_size: PageSize::A4,
        manuscript,
        chapter_page_breaks: true,
        lang: "en",
        toc_depth: Some(1),
        running_head: Some("Writer / HARBOUR".into()),
        front: "",
        screenplay: false,
    };
    typeset(&layout, &typst, Vec::new()).unwrap()
}

#[test]
fn a_book_exported_by_memoire_comes_back() {
    let line = "The lanterns were lit along the *whole* of the quay, and the extraordinary fog came in under them. ";
    let paragraph = line.repeat(4);
    let paragraph = paragraph.trim();
    for manuscript in [false, true] {
        let read = read_pdf(novel(manuscript), "Novel.pdf").unwrap();
        let found = texts(&read.blocks);
        let from = found.iter().position(|t| t == "1 Arrival").unwrap();
        let mut want = Vec::new();
        for title in ["1 Arrival", "1 Departure", "1 Return"] {
            want.extend([
                title,
                paragraph,
                "“Now,” she said.",
                paragraph,
                "***",
                paragraph,
            ]);
        }
        assert_eq!(found[from..], want, "manuscript: {manuscript}");
        assert_eq!(
            found[0], "title The Night Harbour",
            "manuscript: {manuscript}"
        );
        assert_eq!(read.warnings.len(), 1, "{:?}", read.warnings);
    }
}

#[test]
fn files_with_no_text_to_read_say_why() {
    let damaged = read_pdf(b"not a pdf".to_vec(), "a.pdf");
    assert!(matches!(damaged, Err(ImportError::Pdf(_))));

    let blank = "%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 200]>>endobj\ntrailer<</Root 1 0 R>>\n%%EOF";
    let blank = read_pdf(blank.into(), "a.pdf");
    assert!(matches!(blank, Err(ImportError::PdfNoText(_))));
}
