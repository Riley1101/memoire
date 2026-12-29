//! Going back and forward, and opening where the last session ended.

use super::*;
use crate::store::Persist;
use gpui::{TestAppContext, VisualTestContext, size};
use std::cell::RefCell;
use std::collections::BTreeMap;

type Saved = Rc<RefCell<BTreeMap<String, String>>>;

fn library(root: &Path) {
    let long = "A line of the writing that says something.\n\n".repeat(80);
    for (name, text) in [
        ("Novel/A.md", long.as_str()),
        ("Novel/B.md", "Second."),
        ("Novel/C.md", "Third."),
        ("Other.md", "Elsewhere."),
    ] {
        let path = root.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
}

fn launch<'a>(
    root: &Path,
    saved: &Saved,
    cx: &'a mut TestAppContext,
) -> (Entity<Shell>, &'a mut VisualTestContext) {
    let kept = saved.clone();
    let persist: Persist = Rc::new(move |values| *kept.borrow_mut() = values.clone());
    let values = saved.borrow().clone();
    cx.update(|cx| {
        cx.set_global(Store::new(values, persist));
        theme::refresh(cx);
        crate::toast::init(cx);
        crate::keymap::bind(cx);
        cx.set_global(Versions::load(None));
    });
    let root = root.to_path_buf();
    let (shell, cx) = cx.add_window_view(|window, cx| {
        let mut shell = Shell::new(Some(root), None, window, cx);
        shell.reopen_last(window, cx);
        shell
    });
    cx.simulate_resize(size(px(1500.), px(900.)));
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    (shell, cx)
}

fn act(
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
    f: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>),
) {
    shell.update_in(cx, f);
    cx.run_until_parked();
}

fn open(shell: &Entity<Shell>, name: &str, cx: &mut VisualTestContext) {
    act(shell, cx, |shell, window, cx| {
        assert!(shell.open_named(name, window, cx));
    });
}

fn back(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> String {
    act(shell, cx, Shell::go_back);
    at(shell, cx)
}

fn forward(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> String {
    act(shell, cx, Shell::go_forward);
    at(shell, cx)
}

fn at(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> String {
    shell.read_with(cx, |shell, cx| match shell.here(cx) {
        None => "page".into(),
        Some(trail::Stop::Home { dir }) => format!("home:{}", dir.unwrap_or_default()),
        Some(trail::Stop::Writing { name, .. }) => name,
        Some(trail::Stop::Book { at, .. }) => format!("book:{}", at.unwrap().0),
        Some(trail::Stop::Codex { .. }) => "codex".into(),
    })
}

fn put_caret_down(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> trail::Stop {
    act(shell, cx, |shell, _, cx| {
        let editor = shell.writing.as_ref().unwrap().read(cx).editor().clone();
        editor.update(cx, |editor, cx| {
            let spot = crate::editor::Spot {
                item: 30,
                offset: px(7.),
            };
            editor.caret_to_spot(spot, cx);
            editor.land(spot, cx);
        });
    });
    here(shell, cx)
}

fn here(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> trail::Stop {
    shell.read_with(cx, |shell, cx| shell.here(cx).unwrap())
}

#[gpui::test]
fn back_and_forward_walk_the_places_and_keep_the_line(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    library(dir.path());
    let (shell, cx) = launch(dir.path(), &Saved::default(), cx);
    open(&shell, "Novel/A.md", cx);
    let left = put_caret_down(&shell, cx);
    open(&shell, "Other.md", cx);
    act(&shell, cx, Shell::open_codex);
    assert_eq!(at(&shell, cx), "codex");
    assert_eq!(back(&shell, cx), "Other.md");
    assert_eq!(back(&shell, cx), "Novel/A.md");
    assert_eq!(here(&shell, cx), left);
    assert_eq!(back(&shell, cx), "home:");
    assert_eq!(back(&shell, cx), "home:");
    assert_eq!(forward(&shell, cx), "Novel/A.md");
    assert_eq!(here(&shell, cx), left);
    assert_eq!(forward(&shell, cx), "Other.md");
    assert_eq!(forward(&shell, cx), "codex");
    assert_eq!(forward(&shell, cx), "codex");
    assert_eq!(back(&shell, cx), "Other.md");
    open(&shell, "Novel/B.md", cx);
    assert_eq!(forward(&shell, cx), "Novel/B.md", "a new move ends forward");
}

#[gpui::test]
fn the_keys_move_and_settings_is_not_a_stop(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    library(dir.path());
    let (shell, cx) = launch(dir.path(), &Saved::default(), cx);
    let (back, forward) = if cfg!(target_os = "macos") {
        ("cmd-[", "cmd-]")
    } else {
        ("alt-left", "alt-right")
    };
    open(&shell, "Novel/A.md", cx);
    let left = put_caret_down(&shell, cx);
    act(&shell, cx, Shell::open_settings);
    assert_eq!(at(&shell, cx), "page");
    cx.simulate_keystrokes(back);
    cx.run_until_parked();
    assert_eq!(here(&shell, cx), left);
    cx.simulate_keystrokes(back);
    cx.run_until_parked();
    assert_eq!(at(&shell, cx), "home:");
    cx.simulate_keystrokes(forward);
    cx.run_until_parked();
    assert_eq!(at(&shell, cx), "Novel/A.md");
}

#[gpui::test]
fn a_manuscript_jumps_and_zooms_are_stops(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    library(dir.path());
    let (shell, cx) = launch(dir.path(), &Saved::default(), cx);
    open(&shell, "Novel/B.md", cx);
    act(&shell, cx, Shell::toggle_book);
    assert_eq!(at(&shell, cx), "book:Novel/B.md");
    open(&shell, "Novel/A.md", cx);
    assert_eq!(at(&shell, cx), "book:Novel/A.md");
    assert_eq!(back(&shell, cx), "book:Novel/B.md");
    assert_eq!(back(&shell, cx), "Novel/B.md");
    assert_eq!(forward(&shell, cx), "book:Novel/B.md");
    assert_eq!(forward(&shell, cx), "book:Novel/A.md");
}

#[gpui::test]
fn a_rename_is_followed_and_the_trash_is_passed_over(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    library(dir.path());
    let (shell, cx) = launch(dir.path(), &Saved::default(), cx);
    for name in ["Novel/A.md", "Novel/B.md", "Novel/C.md"] {
        open(&shell, name, cx);
    }
    act(&shell, cx, |shell, window, cx| {
        let entry = library::Entry::Folder("Novel".into());
        shell.start_sidebar_rename(entry, window, cx);
        shell.finish_sidebar_rename("Saga".into(), window, cx);
    });
    assert_eq!(at(&shell, cx), "Saga/C.md");
    act(&shell, cx, |shell, _, cx| {
        shell.trash_item("Saga/B.md", false, cx);
    });
    assert_eq!(back(&shell, cx), "Saga/A.md");
    assert_eq!(back(&shell, cx), "home:");
}

#[gpui::test]
fn closing_goes_to_the_folder_and_back_returns(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    library(dir.path());
    let (shell, cx) = launch(dir.path(), &Saved::default(), cx);
    open(&shell, "Novel/A.md", cx);
    act(&shell, cx, Shell::close_writing);
    assert_eq!(at(&shell, cx), "home:Novel");
    assert_eq!(back(&shell, cx), "Novel/A.md");
}

#[gpui::test]
fn the_next_launch_opens_at_the_same_line(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    library(dir.path());
    let saved = Saved::default();
    let left = {
        let (shell, cx) = launch(dir.path(), &saved, cx);
        open(&shell, "Novel/A.md", cx);
        let left = put_caret_down(&shell, cx);
        act(&shell, cx, |shell, _, cx| {
            assert!(shell.leave_for_good(cx).is_ok());
            cx.notify();
        });
        left
    };
    let (shell, cx) = launch(dir.path(), &saved, cx);
    assert_eq!(here(&shell, cx), left);
    assert_eq!(back(&shell, cx), "home:Novel", "with no past, its folder");
    assert_eq!(back(&shell, cx), "home:");
    assert_eq!(forward(&shell, cx), "home:Novel");
}

#[gpui::test]
fn a_launch_opens_the_manuscript_or_the_writing_an_older_version_kept(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    library(dir.path());
    let saved = Saved::default();
    saved
        .borrow_mut()
        .insert(key::LAST_WRITING.into(), "Novel/B.md".into());
    {
        let (shell, cx) = launch(dir.path(), &saved, cx);
        assert_eq!(at(&shell, cx), "Novel/B.md");
        act(&shell, cx, Shell::toggle_book);
        act(&shell, cx, |shell, _, cx| {
            assert!(shell.leave_for_good(cx).is_ok());
        });
    }
    {
        let (shell, cx) = launch(dir.path(), &saved, cx);
        assert_eq!(at(&shell, cx), "book:Novel/B.md");
    }
    std::fs::remove_dir_all(dir.path().join("Novel")).unwrap();
    let (shell, cx) = launch(dir.path(), &saved, cx);
    assert_eq!(at(&shell, cx), "home:");
}

fn leads_to(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> String {
    shell.read_with(cx, |shell, _| shell.back_leads_to())
}

fn click(target: &'static str, cx: &mut VisualTestContext) {
    let at = cx.debug_bounds(target).expect(target).center();
    cx.simulate_click(at, gpui::Modifiers::none());
    cx.run_until_parked();
}

#[gpui::test]
fn the_arrow_names_the_place_it_goes_to(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    library(dir.path());
    let (shell, cx) = launch(dir.path(), &Saved::default(), cx);
    assert!(cx.debug_bounds("home-back").is_none(), "nowhere to go yet");
    act(&shell, cx, |shell, window, cx| {
        shell.open_manuscript("Novel", Some("Novel/A.md"), window, cx);
    });
    assert_eq!(leads_to(&shell, cx), "Home");
    open(&shell, "Novel/B.md", cx);
    assert_eq!(leads_to(&shell, cx), "A", "a scene of the same manuscript");
    act(&shell, cx, Shell::toggle_book);
    assert_eq!(at(&shell, cx), "Novel/B.md");
    assert_eq!(leads_to(&shell, cx), "Manuscript");
    act(&shell, cx, Shell::open_codex);
    assert_eq!(leads_to(&shell, cx), "B");
    act(&shell, cx, Shell::open_settings);
    assert_eq!(leads_to(&shell, cx), "Codex");
    assert_eq!(back(&shell, cx), "codex");
    assert_eq!(back(&shell, cx), "Novel/B.md");
    assert_eq!(back(&shell, cx), "book:Novel/B.md");
}

#[gpui::test]
fn a_writing_opened_at_launch_goes_up_to_its_folder(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    library(dir.path());
    let saved = Saved::default();
    saved
        .borrow_mut()
        .insert(key::LAST_WRITING.into(), "Novel/B.md".into());
    let (shell, cx) = launch(dir.path(), &saved, cx);
    assert_eq!(leads_to(&shell, cx), "Novel");
    assert_eq!(back(&shell, cx), "home:Novel");
}

#[gpui::test]
fn the_title_goes_up_and_home_goes_back(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    library(dir.path());
    let deep = dir.path().join("Novel/Part/Deep.md");
    std::fs::create_dir_all(deep.parent().unwrap()).unwrap();
    std::fs::write(deep, "Deep.").unwrap();
    let (shell, cx) = launch(dir.path(), &Saved::default(), cx);
    open(&shell, "Novel/Part/Deep.md", cx);
    click("title-folder", cx);
    assert_eq!(at(&shell, cx), "home:Novel/Part");
    click("home-back", cx);
    assert_eq!(at(&shell, cx), "Novel/Part/Deep.md");
    click("title-binder", cx);
    assert_eq!(at(&shell, cx), "home:Novel");
}

#[gpui::test]
fn each_binder_keeps_its_own_view(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    library(dir.path());
    std::fs::create_dir_all(dir.path().join("Poems")).unwrap();
    std::fs::write(dir.path().join("Poems/One.md"), "One.").unwrap();
    let (shell, cx) = launch(dir.path(), &Saved::default(), cx);
    let cards = |binder: &str, cx: &mut VisualTestContext| {
        act(&shell, cx, |shell, window, cx| {
            shell.go_home(Some(binder.into()), window, cx);
        });
        shell.read_with(cx, |shell, cx| shell.home.read(cx).cards())
    };
    assert!(!cards("Novel", cx));
    click("home-more", cx);
    click("space-Cards", cx);
    assert!(!cards("Poems", cx));
    assert!(cards("Novel", cx));
    act(&shell, cx, |shell, window, cx| {
        let entry = library::Entry::Folder("Novel".into());
        shell.start_sidebar_rename(entry, window, cx);
        shell.finish_sidebar_rename("Saga".into(), window, cx);
    });
    assert!(cards("Saga", cx), "it follows a rename");
}
