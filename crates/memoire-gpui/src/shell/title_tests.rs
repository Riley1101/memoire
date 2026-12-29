//! Renaming a writing by its title, and tidying titles said twice.

use super::*;
use gpui::{TestAppContext, VisualTestContext};

fn shell_with<'a>(
    dir: &Path,
    files: &[(&str, &str)],
    cx: &'a mut TestAppContext,
) -> (Entity<Shell>, &'a mut VisualTestContext) {
    for (name, text) in files {
        let path = dir.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    cx.update(|cx| {
        cx.set_global(Store::default());
        theme::refresh(cx);
        crate::toast::init(cx);
        crate::keymap::bind(cx);
        cx.set_global(Versions::load(None));
    });
    let root = dir.to_path_buf();
    cx.add_window_view(|window, cx| Shell::new(Some(root), None, window, cx))
}

#[gpui::test]
fn a_title_a_file_cant_hold_is_kept_beside_it(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (shell, cx) = shell_with(dir.path(), &[("Novel/Bell.md", "Hm.")], cx);
    let read = |name: &str| std::fs::read_to_string(dir.path().join(name)).unwrap();

    shell.update(cx, |shell, cx| {
        shell.rename_writing("Novel/Bell.md", "Who Goes There?", cx);
        assert_eq!(
            shell.library.title_of("Novel/Who Goes There.md"),
            "Who Goes There?"
        );
        assert_eq!(
            crate::titles::title_of("Novel/Who Goes There.md", cx),
            "Who Goes There?"
        );
    });
    assert_eq!(
        read("Novel/Who Goes There.md"),
        "---\ntitle: \"Who Goes There?\"\n---\n\nHm."
    );

    shell.update(cx, |shell, cx| {
        shell.rename_writing("Novel/Who Goes There.md", "Bell", cx);
    });
    assert_eq!(read("Novel/Bell.md"), "Hm.");
}

#[gpui::test]
fn tidying_shows_first_and_keeps_order_links_and_versions(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let files = [
        ("Novel/Part/01 Terms.md", "# Terms\n\nA."),
        ("Novel/Part/02 Boast.md", "# Boast\n\nB."),
        ("Novel/Part/12 Angry Men.md", "C."),
        ("Notes.md", "[t](#writing/Novel%2FPart%2F01%20Terms.md)"),
    ];
    let (shell, cx) = shell_with(dir.path(), &files, cx);
    let read = |name: &str| std::fs::read_to_string(dir.path().join(name)).unwrap();
    shell.update_in(cx, |shell, window, cx| {
        shell.open_manuscript("Novel", Some("Novel/Part/01 Terms.md"), window, cx);
        shell.open_tidy("Novel", window, cx);
    });
    cx.run_until_parked();
    let dialog = shell.read_with(cx, |shell, _| shell.tidy.as_ref().unwrap().0.clone());
    assert_eq!(dialog.read_with(cx, |dialog, _| dialog.plan.titles()), 2);
    assert_eq!(read("Novel/Part/01 Terms.md"), "# Terms\n\nA.");

    dialog.update(cx, |_, cx| cx.emit(crate::tidy_dialog::TidyEvent::Tidy));
    cx.run_until_parked();

    shell.read_with(cx, |shell, _| {
        assert!(shell.tidy.is_none());
        assert!(shell.book_view().is_some());
        assert_eq!(shell.open_name.as_deref(), Some("Novel/Part/Terms.md"));
        let labels: Vec<_> = shell
            .library
            .outline("Novel/Part")
            .iter()
            .map(|e| e.label.clone())
            .collect();
        assert_eq!(labels, ["Terms", "Boast", "12 Angry Men"]);
    });
    assert_eq!(
        read("Novel/Part/Terms.md"),
        "---\norder: \"0010\"\n---\n\nA."
    );
    assert_eq!(read("Notes.md"), "[t](#writing/Novel%2FPart%2FTerms.md)");
    let before = cx.update(|_, cx| {
        cx.update_global::<Versions, _>(|versions, _| versions.step("Novel/Part/Terms.md", false))
    });
    assert_eq!(before.as_deref(), Some("# Terms\n\nA."));
}

#[gpui::test]
fn nothing_to_tidy_opens_nothing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (shell, cx) = shell_with(dir.path(), &[("Novel/12 Angry Men.md", "C.")], cx);
    shell.update_in(cx, |shell, window, cx| {
        shell.open_tidy("Novel", window, cx);
        assert!(shell.tidy.is_none());
    });
}
