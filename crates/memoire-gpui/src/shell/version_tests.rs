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
