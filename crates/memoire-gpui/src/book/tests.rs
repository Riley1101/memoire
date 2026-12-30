//! The manuscript through the shell: opening, writing across scenes, zooming in
//! and out, and staying in step with the files.

use crate::shell::Shell;
use crate::store::Store;
use crate::versions::Versions;
use gpui::{
    Context, Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext, Window, point, px,
    size,
};
use std::path::Path;

fn write(root: &Path, name: &str, text: &str) {
    let path = root.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn read(root: &Path, name: &str) -> String {
    std::fs::read_to_string(root.join(name)).unwrap()
}

fn novel(root: &Path) {
    write(root, "Novel/Opening.md", "It began.");
    write(root, "Novel/Part 1/Arrival.md", "The boat came in.");
    write(root, "Novel/Part 1/Bridge.md", "They crossed at dusk.");
    write(root, "Novel/Part 2/Cellar.md", "It was dark below.");
    write(root, "Other.md", "Elsewhere.");
}

fn shell_on<'a>(
    root: &Path,
    cx: &'a mut TestAppContext,
) -> (Entity<Shell>, &'a mut VisualTestContext) {
    cx.update(|cx| {
        cx.set_global(Store::default());
        crate::theme::refresh(cx);
        crate::toast::init(cx);
        crate::keymap::bind(cx);
        cx.set_global(Versions::load(None));
    });
    let root = root.to_path_buf();
    let (shell, cx) = cx.add_window_view(|window, cx| Shell::new(Some(root), None, window, cx));
    cx.simulate_resize(size(px(1500.), px(1600.)));
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    (shell, cx)
}

fn manuscript(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    shell.update_in(cx, |shell, window, cx| {
        shell.open_manuscript("Novel", None, window, cx);
    });
    cx.run_until_parked();
}

fn open(shell: &Entity<Shell>, root: &Path, name: &str, cx: &mut VisualTestContext) {
    shell.update_in(cx, |shell, window, cx| {
        shell.open(root.join(name), name.into(), window, cx);
    });
    cx.run_until_parked();
}

fn at(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> (Option<String>, bool) {
    shell.read_with(cx, |shell, cx| {
        (
            shell.open_name().map(str::to_string),
            shell.book_binder(cx).is_some(),
        )
    })
}

fn is_at(shell: &Entity<Shell>, name: &str, book: bool, cx: &mut VisualTestContext) {
    assert_eq!(at(shell, cx), (Some(name.to_string()), book));
}

fn save(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    shell.update(cx, |shell, cx| assert!(shell.save_writing(cx)));
}

#[gpui::test]
fn it_shows_every_writing_and_typing_lands_in_the_scene_clicked(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    novel(dir.path());
    let (shell, cx) = shell_on(dir.path(), cx);
    manuscript(&shell, cx);
    is_at(&shell, "Novel/Opening.md", true, cx);
    let seams: Vec<_> = ["seam-0", "seam-1", "seam-2", "seam-3"]
        .map(|id| cx.debug_bounds(id).expect("every scene is drawn"))
        .into();
    assert!(seams.windows(2).all(|pair| pair[0].top() < pair[1].top()));

    let below = point(seams[2].left() + px(2.), seams[2].bottom() + px(20.));
    cx.simulate_click(below, Modifiers::none());
    cx.run_until_parked();
    is_at(&shell, "Novel/Part 1/Bridge.md", true, cx);
    cx.simulate_input("Then ");
    save(&shell, cx);
    assert_eq!(
        read(dir.path(), "Novel/Part 1/Bridge.md").trim(),
        "Then They crossed at dusk."
    );
    assert_eq!(read(dir.path(), "Novel/Opening.md").trim(), "It began.");
}

#[gpui::test]
fn the_arrows_walk_from_one_scene_into_the_next(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    novel(dir.path());
    let (shell, cx) = shell_on(dir.path(), cx);
    manuscript(&shell, cx);
    cx.simulate_keystrokes("down");
    cx.run_until_parked();
    is_at(&shell, "Novel/Part 1/Arrival.md", true, cx);
    cx.simulate_input("A");
    cx.simulate_keystrokes("up");
    cx.run_until_parked();
    is_at(&shell, "Novel/Opening.md", true, cx);
    cx.simulate_keystrokes("end right");
    cx.run_until_parked();
    is_at(&shell, "Novel/Part 1/Arrival.md", true, cx);
    cx.simulate_keystrokes("left");
    cx.run_until_parked();
    is_at(&shell, "Novel/Opening.md", true, cx);
    cx.simulate_input("!");
    cx.simulate_keystrokes("secondary-shift-m");
    save(&shell, cx);
    assert_eq!(read(dir.path(), "Novel/Opening.md").trim(), "It began.!");
    assert_eq!(
        read(dir.path(), "Novel/Part 1/Arrival.md").trim(),
        "AThe boat came in."
    );
}

#[gpui::test]
fn zooming_keeps_the_editor_and_its_undo(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    novel(dir.path());
    let (shell, cx) = shell_on(dir.path(), cx);
    let name = "Novel/Part 1/Bridge.md";
    open(&shell, dir.path(), name, cx);
    cx.simulate_input("X");
    cx.simulate_keystrokes("secondary-shift-m");
    cx.run_until_parked();
    is_at(&shell, name, true, cx);
    cx.simulate_input("Y");
    cx.simulate_keystrokes("secondary-shift-m");
    cx.run_until_parked();
    is_at(&shell, name, false, cx);
    cx.simulate_input("Z");
    save(&shell, cx);
    assert_eq!(read(dir.path(), name).trim(), "XYZThey crossed at dusk.");
    for _ in 0..3 {
        cx.simulate_keystrokes("secondary-z");
    }
    save(&shell, cx);
    assert_eq!(read(dir.path(), name).trim(), "They crossed at dusk.");
}

#[gpui::test]
fn zooming_out_and_back_returns_to_the_same_line(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let long = "A line of the writing that says something.\n\n".repeat(80);
    for name in ["A", "B", "C"] {
        write(dir.path(), &format!("Novel/{name}.md"), &long);
    }
    let (shell, cx) = shell_on(dir.path(), cx);
    open(&shell, dir.path(), "Novel/B.md", cx);
    let place = |cx: &mut VisualTestContext| {
        shell.read_with(cx, |shell, cx| {
            let editor = shell.open_editor(cx).unwrap();
            let editor = editor.read(cx);
            let view = editor.scroll().viewport_bounds();
            let block = editor.scroll().bounds_for_item(31).unwrap();
            block.top() - view.top()
        })
    };
    shell.update(cx, |shell, cx| {
        shell.open_editor(cx).unwrap().update(cx, |editor, cx| {
            let spot = crate::editor::Spot {
                item: 30,
                offset: px(7.),
            };
            editor.caret_to_spot(spot, cx);
            editor.land(spot, cx);
        });
    });
    cx.run_until_parked();
    let before = place(cx);
    cx.simulate_keystrokes("secondary-shift-m");
    cx.run_until_parked();
    is_at(&shell, "Novel/B.md", true, cx);
    assert!(hidden(&shell, "Novel/B.md", cx) > 0);
    cx.simulate_keystrokes("secondary-shift-m");
    cx.run_until_parked();
    is_at(&shell, "Novel/B.md", false, cx);
    assert_eq!(place(cx), before);
}

#[gpui::test]
fn it_is_in_place_from_the_first_frame(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    novel(dir.path());
    long_novel(dir.path());
    let (shell, cx) = shell_on(dir.path(), cx);
    let first_line = |shell: &Entity<Shell>, cx: &gpui::App| {
        let editor = shell.read(cx).open_editor(cx).unwrap();
        let scroll = editor.read(cx).scroll();
        scroll.bounds_for_item(1).unwrap().top() - scroll.viewport_bounds().top()
    };
    let mut opens_in_place = |go: &dyn Fn(&mut Shell, &mut Window, &mut Context<Shell>)| {
        let first = cx.update(|window, cx| {
            shell.update(cx, |shell, cx| go(shell, window, cx));
            window.draw(cx).clear(cx);
            first_line(&shell, cx)
        });
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        cx.run_until_parked();
        let settled = cx.update(|_, cx| first_line(&shell, cx));
        assert_eq!(first, settled);
        assert!(
            first > px(0.),
            "the scene's name shows above its first line"
        );
    };
    opens_in_place(&|shell, window, cx| shell.open_manuscript("Novel", None, window, cx));
    opens_in_place(&|shell, window, cx| shell.toggle_book(window, cx));
    opens_in_place(&|shell, window, cx| shell.toggle_book(window, cx));
    opens_in_place(&|shell, window, cx| {
        shell.go_back(window, cx);
        shell.open_manuscript("Novel", None, window, cx);
    });
}

#[gpui::test]
fn scrolling_changes_the_scene_but_not_where_typing_goes(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let long = "A line.\n\n".repeat(60);
    for name in ["A", "B", "C"] {
        write(dir.path(), &format!("Novel/{name}.md"), &long);
    }
    let (shell, cx) = shell_on(dir.path(), cx);
    manuscript(&shell, cx);
    is_at(&shell, "Novel/A.md", true, cx);
    for _ in 0..8 {
        cx.simulate_event(gpui::ScrollEvent {
            position: point(px(800.), px(500.)),
            delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-600.))),
            ..Default::default()
        });
        cx.run_until_parked();
    }
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(400));
    cx.run_until_parked();
    let (now, _) = at(&shell, cx);
    assert_ne!(now.as_deref(), Some("Novel/A.md"), "the page moved on");
    cx.simulate_input("Typed ");
    cx.run_until_parked();
    is_at(&shell, "Novel/A.md", true, cx);
    save(&shell, cx);
    assert!(read(dir.path(), "Novel/A.md").starts_with("Typed A line."));
}

#[gpui::test]
fn it_opens_again_where_it_was_left(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    novel(dir.path());
    let (shell, cx) = shell_on(dir.path(), cx);
    manuscript(&shell, cx);
    open(&shell, dir.path(), "Novel/Part 2/Cellar.md", cx);
    is_at(&shell, "Novel/Part 2/Cellar.md", true, cx);
    shell.update_in(cx, Shell::close_writing);
    cx.run_until_parked();
    assert_eq!(at(&shell, cx), (None, false));
    manuscript(&shell, cx);
    is_at(&shell, "Novel/Part 2/Cellar.md", true, cx);
    open(&shell, dir.path(), "Other.md", cx);
    is_at(&shell, "Other.md", false, cx);
}

#[gpui::test]
fn the_place_it_was_left_at_follows_a_rename(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    novel(dir.path());
    let (shell, cx) = shell_on(dir.path(), cx);
    manuscript(&shell, cx);
    open(&shell, dir.path(), "Novel/Part 2/Cellar.md", cx);
    shell.update_in(cx, Shell::close_writing);
    cx.run_until_parked();
    shell.update_in(cx, |shell, window, cx| {
        shell.rename_folder("Novel/Part 2", "End", cx);
        shell.rename_folder("Novel", "Saga", cx);
        shell.open_manuscript("Saga", None, window, cx);
    });
    cx.run_until_parked();
    is_at(&shell, "Saga/End/Cellar.md", true, cx);
}

#[gpui::test]
fn a_status_an_order_and_a_deletion_show_without_losing_the_place(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    novel(dir.path());
    let (shell, cx) = shell_on(dir.path(), cx);
    manuscript(&shell, cx);
    open(&shell, dir.path(), "Novel/Part 1/Bridge.md", cx);
    cx.simulate_input("Kept ");
    shell.update(cx, |shell, cx| {
        shell.set_status("Novel/Part 1/Arrival.md", "First Draft", cx);
        shell.reorder(
            "Novel/Part 1",
            "Novel/Part 1/Bridge.md",
            "Novel/Part 1/Arrival.md",
            true,
            cx,
        );
    });
    cx.run_until_parked();
    is_at(&shell, "Novel/Part 1/Bridge.md", true, cx);
    let names = |cx: &mut VisualTestContext| {
        shell.read_with(cx, |shell, cx| {
            let book = shell.book_view().unwrap().read(cx);
            book.leaves()
                .map(|leaf| (leaf.label.clone(), leaf.status.clone()))
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(
        names(cx),
        [
            ("Opening".into(), None),
            ("Bridge".into(), None),
            ("Arrival".into(), Some("First Draft".to_string())),
            ("Cellar".into(), None),
        ]
    );
    cx.simulate_input("too ");
    save(&shell, cx);
    assert!(read(dir.path(), "Novel/Part 1/Bridge.md").contains("Kept too They crossed"));

    shell.update_in(cx, |shell, window, cx| {
        shell.sidebar_act(
            crate::library::MenuAct::Trash,
            crate::library::Entry::Writing("Novel/Part 1/Arrival.md".into()),
            window,
            cx,
        );
    });
    cx.run_until_parked();
    is_at(&shell, "Novel/Part 1/Bridge.md", true, cx);
    assert_eq!(names(cx).len(), 3);
    assert!(!dir.path().join("Novel/Part 1/Arrival.md").exists());
}

#[gpui::test]
fn an_older_version_comes_back_in_its_place(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    novel(dir.path());
    let (shell, cx) = shell_on(dir.path(), cx);
    manuscript(&shell, cx);
    open(&shell, dir.path(), "Novel/Part 1/Bridge.md", cx);
    cx.simulate_input("New ");
    cx.simulate_keystrokes("secondary-s secondary-alt-z");
    cx.run_until_parked();
    is_at(&shell, "Novel/Part 1/Bridge.md", true, cx);
    save(&shell, cx);
    assert_eq!(
        read(dir.path(), "Novel/Part 1/Bridge.md").trim(),
        "They crossed at dusk."
    );
}

#[gpui::test]
fn a_drag_past_a_seam_selects_only_in_its_own_scene(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    novel(dir.path());
    let (shell, cx) = shell_on(dir.path(), cx);
    manuscript(&shell, cx);
    let seam = |id, cx: &mut VisualTestContext| cx.debug_bounds(id).unwrap();
    let (one, two) = (seam("seam-1", cx), seam("seam-2", cx));
    let none = Modifiers::none();
    let from = point(one.left() + px(2.), one.bottom() + px(20.));
    cx.simulate_mouse_down(from, MouseButton::Left, none);
    cx.run_until_parked();
    let to = point(two.right(), two.bottom() + px(20.));
    cx.simulate_mouse_move(to, MouseButton::Left, none);
    cx.simulate_mouse_up(to, MouseButton::Left, none);
    cx.simulate_input("Gone.");
    save(&shell, cx);
    assert_eq!(read(dir.path(), "Novel/Part 1/Arrival.md").trim(), "Gone.");
    assert_eq!(
        read(dir.path(), "Novel/Part 1/Bridge.md").trim(),
        "They crossed at dusk."
    );
}

#[gpui::test]
#[ignore = "a timing, run by hand: cargo test --release -- --ignored long_book"]
fn a_long_book_opens_and_types_quickly(cx: &mut TestAppContext) {
    use web_time::Instant;
    let dir = tempfile::tempdir().unwrap();
    let paragraph =
        "The map had moved again in the night, and nobody would say who did it. ".repeat(6);
    let scene = format!("{paragraph}\n\n").repeat(12);
    let parts: usize = std::env::var("PARTS").map_or(10, |n| n.parse().unwrap());
    for part in 1..=parts {
        for n in 1..=10 {
            write(
                dir.path(),
                &format!("Novel/Part {part}/Scene {n}.md"),
                &scene,
            );
        }
    }
    let (shell, cx) = shell_on(dir.path(), cx);
    let start = Instant::now();
    manuscript(&shell, cx);
    let opened = start.elapsed();
    let words = shell.read_with(cx, |shell, cx| {
        shell.book_view().unwrap().read(cx).word_count(cx)
    });
    let start = Instant::now();
    for _ in 0..50 {
        cx.simulate_input("a");
    }
    let typed = start.elapsed() / 50;
    let start = Instant::now();
    for _ in 0..50 {
        cx.simulate_event(gpui::ScrollEvent {
            position: point(px(800.), px(500.)),
            delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-300.))),
            ..Default::default()
        });
    }
    let scrolled = start.elapsed() / 50;
    let names: Vec<String> = shell.read_with(cx, |shell, cx| {
        let book = shell.book_view().unwrap().read(cx);
        book.leaves()
            .take(21)
            .map(|leaf| leaf.name.clone())
            .collect()
    });
    let start = Instant::now();
    for name in &names[1..] {
        open(&shell, dir.path(), name, cx);
    }
    let crossed = start.elapsed() / 20;
    eprintln!(
        "{words} words: open {opened:?}, a key {typed:?}, a scroll {scrolled:?}, \
         the next scene {crossed:?}"
    );
    assert!(words >= 100_000);
}

#[gpui::test]
fn typing_with_the_caret_off_screen_is_not_lost(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let long = "A line.\n\n".repeat(160);
    write(dir.path(), "Novel/A.md", &long);
    let (shell, cx) = shell_on(dir.path(), cx);
    open(&shell, dir.path(), "Novel/A.md", cx);
    for _ in 0..8 {
        cx.simulate_event(gpui::ScrollEvent {
            position: point(px(800.), px(500.)),
            delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-600.))),
            ..Default::default()
        });
        cx.run_until_parked();
    }
    cx.simulate_input("Typed ");
    save(&shell, cx);
    assert!(read(dir.path(), "Novel/A.md").starts_with("Typed A line."));
}

fn drag(
    from: gpui::Point<gpui::Pixels>,
    to: gpui::Point<gpui::Pixels>,
    cx: &mut VisualTestContext,
) {
    let none = Modifiers::none();
    cx.simulate_mouse_down(from, MouseButton::Left, none);
    cx.simulate_mouse_move(from + point(px(12.), px(0.)), MouseButton::Left, none);
    cx.run_until_parked();
    cx.simulate_mouse_move(to, MouseButton::Left, none);
    cx.run_until_parked();
    cx.simulate_mouse_up(to, MouseButton::Left, none);
    cx.run_until_parked();
}

fn order(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Vec<String> {
    shell.read_with(cx, |shell, _| {
        let outline = shell.library().outline("Novel");
        outline.iter().map(|entry| entry.path.clone()).collect()
    })
}

#[gpui::test]
fn cards_drag_across_parts_and_parts_into_an_order(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    novel(dir.path());
    let (shell, cx) = shell_on(dir.path(), cx);
    shell.update_in(cx, |shell, window, cx| {
        shell.go_home(Some("Novel".into()), window, cx);
    });
    cx.run_until_parked();
    for target in ["home-more", "space-Cards"] {
        let at = cx.debug_bounds(target).unwrap().center();
        cx.simulate_click(at, Modifiers::none());
        cx.run_until_parked();
    }
    cx.run_until_parked();

    let bounds = |id, cx: &mut VisualTestContext| cx.debug_bounds(id).unwrap();
    let cellar = bounds("tile-3", cx);
    let arrival = bounds("tile-1", cx);
    drag(
        cellar.center(),
        point(arrival.left() + px(10.), arrival.center().y),
        cx,
    );
    assert_eq!(
        order(&shell, cx),
        [
            "Novel/Opening.md",
            "Novel/Part 1",
            "Novel/Part 1/Cellar.md",
            "Novel/Part 1/Arrival.md",
            "Novel/Part 1/Bridge.md",
            "Novel/Part 2",
        ]
    );

    let (one, two) = (bounds("part-1", cx), bounds("part-2", cx));
    drag(two.center(), point(one.center().x, one.top() + px(3.)), cx);
    let now = order(&shell, cx);
    let at = |name: &str| now.iter().position(|path| path == name).unwrap();
    assert!(at("Novel/Part 2") < at("Novel/Part 1"), "{now:?}");
    assert!(dir.path().join("Novel/Part 2").is_dir(), "its name stays");

    shell.update(cx, |shell, cx| {
        shell.rename_folder("Novel/Part 2", "Zero", cx);
    });
    let now = order(&shell, cx);
    let at = |name: &str| now.iter().position(|path| path == name).unwrap();
    assert!(at("Novel/Zero") < at("Novel/Part 1"), "{now:?}");

    let bridge = bounds("tile-3", cx);
    cx.simulate_click(bridge.center(), Modifiers::none());
    cx.run_until_parked();
    is_at(&shell, "Novel/Part 1/Bridge.md", false, cx);
}

fn long_novel(root: &Path) {
    let long = "A line of the writing that says something new.\n\n".repeat(40);
    for name in ["Part 1/A", "Part 1/B", "Part 2/C"] {
        write(root, &format!("Novel/{name}.md"), &long);
    }
}

fn click(id: &'static str, cx: &mut VisualTestContext) {
    let at = cx.debug_bounds(id).expect(id).center();
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
}

fn hidden(shell: &Entity<Shell>, name: &str, cx: &mut VisualTestContext) -> usize {
    shell.read_with(cx, |shell, cx| {
        let book = shell.book_view().unwrap().read(cx);
        book.editor(name).unwrap().read(cx).hidden_words()
    })
}

#[gpui::test]
fn long_scenes_show_their_first_paragraphs_until_asked(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    long_novel(dir.path());
    let (shell, cx) = shell_on(dir.path(), cx);
    manuscript(&shell, cx);
    for id in ["seam-0", "seam-1", "seam-2"] {
        assert!(cx.debug_bounds(id).is_some(), "{id} fits on one screen");
    }
    assert!(hidden(&shell, "Novel/Part 1/A.md", cx) > 200);
    let gap = |cx: &mut VisualTestContext| {
        let [a, b] = ["seam-0", "seam-1"].map(|id| cx.debug_bounds(id).unwrap().top());
        b - a
    };
    let short = gap(cx);

    click("more-0", cx);
    assert_eq!(hidden(&shell, "Novel/Part 1/A.md", cx), 0);
    assert!(hidden(&shell, "Novel/Part 1/B.md", cx) > 0, "only that one");
    shell.update(cx, |shell, cx| {
        let editor = shell.open_editor(cx).unwrap();
        editor.update(cx, |editor, _| editor.scroll().scroll_to(41, px(0.)));
        cx.notify();
    });
    cx.run_until_parked();
    click("more-0", cx);
    assert_eq!(gap(cx), short);
}

#[gpui::test]
fn nothing_folded_is_edited_unseen(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    long_novel(dir.path());
    let (shell, cx) = shell_on(dir.path(), cx);
    let name = "Novel/Part 1/A.md";
    manuscript(&shell, cx);
    cx.simulate_input("Typed ");
    cx.run_until_parked();
    assert!(
        hidden(&shell, name, cx) > 0,
        "typing in what shows keeps it"
    );
    cx.simulate_keystrokes("secondary-a");
    cx.run_until_parked();
    assert_eq!(hidden(&shell, name, cx), 0, "selecting it all shows it all");

    shell.update_in(cx, Shell::toggle_book);
    cx.run_until_parked();
    cx.simulate_keystrokes("secondary-a secondary-shift-m");
    cx.run_until_parked();
    assert!(hidden(&shell, name, cx) > 0);
    cx.simulate_input("End");
    cx.run_until_parked();
    assert_eq!(hidden(&shell, name, cx), 0, "typing past the fold opens it");
    save(&shell, cx);
    let text = read(dir.path(), name);
    assert!(text.starts_with("Typed A line"), "{text}");
    assert!(text.trim_end().ends_with("new.End"), "{text}");
}

#[gpui::test]
fn the_arrows_stay_in_what_shows_going_up_and_open_it_going_down(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    long_novel(dir.path());
    let (shell, cx) = shell_on(dir.path(), cx);
    manuscript(&shell, cx);
    open(&shell, dir.path(), "Novel/Part 1/B.md", cx);
    cx.simulate_keystrokes("left");
    cx.run_until_parked();
    is_at(&shell, "Novel/Part 1/A.md", true, cx);
    assert!(hidden(&shell, "Novel/Part 1/A.md", cx) > 0);
    cx.simulate_keystrokes("right");
    cx.run_until_parked();
    is_at(&shell, "Novel/Part 1/A.md", true, cx);
    assert_eq!(hidden(&shell, "Novel/Part 1/A.md", cx), 0);
}

#[gpui::test]
fn dragging_a_scene_in_the_sidebar_keeps_what_was_just_typed(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    novel(dir.path());
    let (shell, cx) = shell_on(dir.path(), cx);
    let (from, to) = ("Novel/Part 1/Bridge.md", "Novel/Part 2/Bridge.md");
    for book in [true, false] {
        if book {
            manuscript(&shell, cx);
        }
        open(&shell, dir.path(), if book { from } else { to }, cx);
        cx.simulate_input("New ");
        let (name, into) = if book {
            (from, "Novel/Part 2")
        } else {
            (to, "Novel/Part 1")
        };
        shell.update_in(cx, |shell, window, cx| {
            shell.move_dragged(name, into, window, cx);
        });
        cx.run_until_parked();
        let landed = if book { to } else { from };
        is_at(&shell, landed, book, cx);
        cx.simulate_input("Then ");
        save(&shell, cx);
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(5));
        cx.run_until_parked();
        assert!(read(dir.path(), landed).starts_with("Then New "));
        assert!(!dir.path().join(name).exists(), "no copy left behind");
        if book {
            shell.update_in(cx, Shell::close_writing);
            cx.run_until_parked();
        }
    }
}

#[gpui::test]
fn a_duplicate_joins_the_manuscript_and_undo_survives_it(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    novel(dir.path());
    let (shell, cx) = shell_on(dir.path(), cx);
    manuscript(&shell, cx);
    cx.simulate_input("X");
    shell.update_in(cx, |shell, window, cx| {
        let entry = crate::library::Entry::Writing("Novel/Part 1/Bridge.md".into());
        shell.sidebar_act(crate::library::MenuAct::Duplicate, entry, window, cx);
    });
    cx.run_until_parked();
    let names = shell.read_with(cx, |shell, cx| {
        shell.book_view().unwrap().read(cx).leaves().count()
    });
    assert_eq!(names, 5);
    cx.simulate_keystrokes("secondary-z");
    save(&shell, cx);
    assert_eq!(read(dir.path(), "Novel/Opening.md").trim(), "It began.");
}

#[gpui::test]
fn a_file_deleted_elsewhere_moves_on_without_losing_typing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    novel(dir.path());
    let (shell, cx) = shell_on(dir.path(), cx);
    manuscript(&shell, cx);
    std::fs::remove_file(dir.path().join("Novel/Opening.md")).unwrap();
    shell.update(cx, Shell::reload_library);
    cx.run_until_parked();
    is_at(&shell, "Novel/Part 1/Arrival.md", true, cx);
    cx.simulate_input("Y");
    std::fs::remove_file(dir.path().join("Novel/Part 1/Arrival.md")).unwrap();
    shell.update(cx, Shell::reload_library);
    cx.run_until_parked();
    save(&shell, cx);
    assert_eq!(
        read(dir.path(), "Novel/Part 1/Arrival.md").trim(),
        "YThe boat came in."
    );
}

#[gpui::test]
fn a_fold_never_ends_on_a_line_that_leads_into_the_next(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let words = "The tide went out and nobody saw it go. ".repeat(4);
    let text = format!("{words}\n\n{words}\n\n## After\n\nThen this.\n\n{words}\n\n{words}\n");
    write(dir.path(), "Novel/A.md", &text);
    let (shell, cx) = shell_on(dir.path(), cx);
    manuscript(&shell, cx);
    let fold = shell.read_with(cx, |shell, cx| {
        let editor = shell.open_editor(cx).unwrap();
        editor.read(cx).scroll().fold()
    });
    assert_eq!(fold, Some(4));
}
