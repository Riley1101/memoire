//! Opening, saving and going back, with the file and the history kept in step.

use super::*;
use gpui::{TestAppContext, VisualTestContext};

fn shell_on<'a>(
    dir: &Path,
    cx: &'a mut TestAppContext,
) -> (PathBuf, Entity<Shell>, &'a mut VisualTestContext) {
    let path = dir.join("One.md");
    std::fs::write(&path, "Mine.").unwrap();
    cx.update(|cx| {
        cx.set_global(Store::default());
        theme::refresh(cx);
        crate::toast::init(cx);
        crate::keymap::bind(cx);
        cx.set_global(Versions::load(None));
    });
    let root = dir.to_path_buf();
    let (shell, cx) = cx.add_window_view(|window, cx| Shell::new(Some(root), None, window, cx));
    (path, shell, cx)
}

fn open(shell: &Entity<Shell>, path: &Path, cx: &mut VisualTestContext) {
    shell.update_in(cx, |shell, window, cx| {
        shell.open(path.to_path_buf(), "One.md".into(), window, cx);
    });
    cx.run_until_parked();
}

fn leave(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    shell.update(cx, |shell, cx| {
        assert!(shell.leave_writing(cx).is_ok());
    });
}

fn shown(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> String {
    shell.read_with(cx, |shell, cx| {
        let screen = shell.writing.as_ref().unwrap();
        screen.read(cx).editor().read(cx).file_text()
    })
}

fn versions(cx: &mut VisualTestContext) -> usize {
    cx.update(|_, cx| {
        cx.update_global::<Versions, _>(|versions, _| {
            versions.summary("One.md").map_or(0, |s| s.nodes.len())
        })
    })
}

#[gpui::test]
fn a_file_changed_by_something_else_opens_as_it_is_now(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (path, shell, cx) = shell_on(dir.path(), cx);
    open(&shell, &path, cx);
    cx.simulate_input("A ");
    leave(&shell, cx);
    assert_eq!(std::fs::read_to_string(&path).unwrap().trim(), "A Mine.");
    assert_eq!(versions(cx), 2, "what it was before, and the edit");

    std::fs::write(&path, "Pulled.").unwrap();
    open(&shell, &path, cx);
    assert_eq!(shown(&shell, cx).trim(), "Pulled.");
    assert_eq!(versions(cx), 3, "the text from before the pull is kept");
}

#[gpui::test]
fn a_file_changed_while_it_is_open_is_kept_in_the_history(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (path, shell, cx) = shell_on(dir.path(), cx);
    open(&shell, &path, cx);
    cx.simulate_input("A ");
    std::fs::write(&path, "Pulled.").unwrap();
    leave(&shell, cx);
    let pulled = cx.update(|_, cx| {
        cx.update_global::<Versions, _>(|versions, _| {
            let summary = versions.summary("One.md").unwrap();
            summary.nodes.iter().any(|node| node.preview == "Pulled.")
        })
    });
    assert!(pulled);
}

#[gpui::test]
fn a_version_gone_back_to_is_there_when_it_is_opened_again(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (path, shell, cx) = shell_on(dir.path(), cx);
    open(&shell, &path, cx);
    cx.simulate_input("A ");
    shell.update_in(cx, |shell, window, cx| {
        shell.step_version(false, window, cx);
    });
    assert_eq!(shown(&shell, cx).trim(), "Mine.");
    assert_eq!(std::fs::read_to_string(&path).unwrap().trim(), "Mine.");
    leave(&shell, cx);
    open(&shell, &path, cx);
    assert_eq!(shown(&shell, cx).trim(), "Mine.");
    assert_eq!(versions(cx), 2);
    shell.update_in(cx, |shell, window, cx| shell.step_version(true, window, cx));
    assert_eq!(shown(&shell, cx).trim(), "A Mine.");
}

#[gpui::test]
fn only_a_save_by_hand_ends_a_version(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (path, shell, cx) = shell_on(dir.path(), cx);
    open(&shell, &path, cx);
    let save = |cx: &mut VisualTestContext| {
        shell.update(cx, |shell, cx| assert!(shell.save_writing(cx)));
    };
    cx.simulate_input("A ");
    save(cx);
    cx.simulate_input("B ");
    save(cx);
    assert_eq!(versions(cx), 2);
    cx.dispatch_action(crate::editor::Save);
    cx.simulate_input("C ");
    save(cx);
    assert_eq!(versions(cx), 3);
}

#[gpui::test]
fn the_library_stays_beside_a_writing_until_it_is_closed(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (path, shell, cx) = shell_on(dir.path(), cx);
    let docked = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| library::docked_beside_writing(cx.global::<Store>(), window))
    };
    cx.simulate_resize(gpui::size(px(1280.), px(800.)));
    open(&shell, &path, cx);
    assert!(docked(cx));

    shell.update_in(cx, Shell::toggle_library);
    assert!(!docked(cx));
    leave(&shell, cx);
    open(&shell, &path, cx);
    assert!(!docked(cx), "closing it is remembered");
}

#[gpui::test]
fn in_a_small_window_the_library_does_not_cover_a_writing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (path, shell, cx) = shell_on(dir.path(), cx);
    cx.simulate_resize(gpui::size(px(800.), px(800.)));
    open(&shell, &path, cx);
    let covers = |cx: &mut VisualTestContext| {
        shell.update_in(cx, |shell, window, cx| {
            shell.library_sheet_open(cx.global::<Store>(), window)
        })
    };
    assert!(!covers(cx));
    shell.update_in(cx, Shell::toggle_library);
    assert!(covers(cx));
}

#[gpui::test]
fn the_title_lists_its_binder_and_steps_through_it(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("Novel/Part 2")).unwrap();
    for name in ["Novel/A.md", "Novel/B.md", "Novel/Part 2/C.md"] {
        std::fs::write(dir.path().join(name), "Mine.").unwrap();
    }
    let (path, shell, cx) = shell_on(dir.path(), cx);
    cx.simulate_resize(gpui::size(px(1280.), px(800.)));
    open(&shell, &path, cx);
    assert!(
        cx.debug_bounds("binder-title").is_none(),
        "it is in no binder"
    );

    shell.update_in(cx, |shell, window, cx| {
        shell.open_named("Novel/A.md", window, cx)
    });
    cx.run_until_parked();
    let is_open = |name: &str, cx: &mut VisualTestContext| {
        shell.read_with(cx, |shell, _| {
            assert_eq!(shell.open_name.as_deref(), Some(name));
        });
    };
    cx.simulate_input("Kept ");
    let title = cx.debug_bounds("binder-title").unwrap().center();
    cx.simulate_click(title, gpui::Modifiers::none());
    let row = cx.debug_bounds("binder-writing-1").unwrap().center();
    cx.simulate_click(row, gpui::Modifiers::none());
    cx.run_until_parked();
    is_open("Novel/B.md", cx);
    let left = std::fs::read_to_string(dir.path().join("Novel/A.md")).unwrap();
    assert_eq!(left.trim(), "Kept Mine.");
    assert!(cx.debug_bounds("binder-writing-1").is_none());

    cx.dispatch_action(NextWriting);
    is_open("Novel/Part 2/C.md", cx);
    cx.dispatch_action(NextWriting);
    is_open("Novel/Part 2/C.md", cx);
    cx.dispatch_action(PreviousWriting);
    is_open("Novel/B.md", cx);

    let title = cx.debug_bounds("binder-title").unwrap().center();
    cx.simulate_click(title, gpui::Modifiers::none());
    assert!(cx.debug_bounds("binder-writing-1").is_some());
    cx.simulate_keystrokes("escape");
    assert!(cx.debug_bounds("binder-writing-1").is_none());
}

#[gpui::test]
fn a_right_click_on_the_space_around_the_tiles_makes_and_exports_there(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("Novel")).unwrap();
    let (_, shell, cx) = shell_on(dir.path(), cx);
    cx.simulate_resize(gpui::size(px(1280.), px(800.)));
    let show = |binder: Option<&str>, cx: &mut VisualTestContext| {
        let binder = binder.map(str::to_string);
        shell.update_in(cx, |shell, window, cx| shell.go_home(binder, window, cx));
        cx.run_until_parked();
    };
    let right_click = |cx: &mut VisualTestContext| {
        let space = cx.debug_bounds("home-space").unwrap();
        let at = space.bottom_right() - gpui::point(px(300.), px(300.));
        cx.simulate_mouse_down(at, MouseButton::Right, gpui::Modifiers::none());
        cx.simulate_mouse_up(at, MouseButton::Right, gpui::Modifiers::none());
    };
    let pick = |item: &'static str, cx: &mut VisualTestContext| {
        right_click(cx);
        let at = cx.debug_bounds(item).unwrap().center();
        cx.simulate_click(at, gpui::Modifiers::none());
        cx.run_until_parked();
        assert!(cx.debug_bounds(item).is_none(), "the menu closes");
    };

    show(None, cx);
    right_click(cx);
    assert!(cx.debug_bounds("space-Import…").is_some());
    assert!(cx.debug_bounds("space-Export…").is_none());
    cx.simulate_keystrokes("escape");
    assert!(cx.debug_bounds("space-Import…").is_none());
    pick("space-New binder", cx);
    assert!(dir.path().join("New binder").is_dir());

    show(Some("Novel"), cx);
    pick("space-New folder", cx);
    assert!(dir.path().join("Novel/New folder").is_dir());
    show(Some("Novel"), cx);
    pick("space-Export…", cx);
    shell.update_in(cx, |shell, window, cx| {
        assert!(shell.export.is_some());
        shell.close_export(window, cx);
    });
    pick("space-Import…", cx);
    shell.update_in(cx, |shell, window, cx| {
        assert!(shell.import.is_some());
        shell.close_import(window, cx);
    });
    pick("space-New writing", cx);
    assert!(dir.path().join("Novel/Untitled.md").is_file());
    shell.read_with(cx, |shell, _| {
        assert_eq!(shell.open_name.as_deref(), Some("Novel/Untitled.md"));
    });
}

#[gpui::test]
fn the_more_button_opens_the_same_menu_and_closes_it(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("Novel")).unwrap();
    std::fs::write(dir.path().join("Novel/One.md"), "One").unwrap();
    let (_, shell, cx) = shell_on(dir.path(), cx);
    cx.simulate_resize(gpui::size(px(1280.), px(800.)));
    let click = |target: &'static str, cx: &mut VisualTestContext| {
        let at = cx.debug_bounds(target).unwrap().center();
        cx.simulate_click(at, gpui::Modifiers::none());
        cx.run_until_parked();
    };

    click("home-more", cx);
    assert!(cx.debug_bounds("space-New binder").is_some());
    assert!(cx.debug_bounds("space-All scenes").is_none());
    click("home-more", cx);
    assert!(cx.debug_bounds("space-New binder").is_none());

    shell.update_in(cx, |shell, window, cx| {
        shell.go_home(Some("Novel".into()), window, cx);
    });
    cx.run_until_parked();
    click("home-more", cx);
    let menu = cx.debug_bounds("space-Export…").unwrap();
    assert!(menu.right() <= px(1280.));
    cx.simulate_keystrokes("escape");
    assert!(cx.debug_bounds("space-Export…").is_none());
    click("home-more", cx);
    click("space-Open manuscript", cx);
    shell.read_with(cx, |shell, _| assert!(shell.book_view().is_some()));
}
