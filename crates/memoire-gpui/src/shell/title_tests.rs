//! Renaming a writing by its title, the links that follow it, and tidying
//! titles said twice.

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

fn rename_in_sidebar(
    shell: &Entity<Shell>,
    entry: crate::library::Entry,
    to: &str,
    cx: &mut VisualTestContext,
) {
    shell.update_in(cx, |shell, window, cx| {
        shell.start_sidebar_rename(entry, window, cx);
        shell.finish_sidebar_rename(to.to_string(), window, cx);
    });
    cx.run_until_parked();
}

#[gpui::test]
fn links_follow_a_rename_even_on_the_open_page(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let files = [
        ("Novel/Bell.md", "Hm. [me](#writing/Novel%2FBell.md)"),
        ("Novel/Open.md", "See [b](#writing/Novel%2FBell.md)."),
        ("Shut.md", "See [b](#writing/Novel%2FBell.md)."),
    ];
    let (shell, cx) = shell_with(dir.path(), &files, cx);
    let read = |name: &str| std::fs::read_to_string(dir.path().join(name)).unwrap();
    shell.update_in(cx, |shell, window, cx| {
        shell.open_named("Novel/Open.md", window, cx);
    });
    cx.run_until_parked();
    let editor = shell.read_with(cx, Shell::open_editor).unwrap();

    rename_in_sidebar(
        &shell,
        crate::library::Entry::Writing("Novel/Bell.md".into()),
        "Dusk",
        cx,
    );
    let to = "[b](#writing/Novel%2FDusk.md)";
    assert!(read("Shut.md").contains(to));
    assert!(read("Novel/Open.md").contains(to));
    assert!(read("Novel/Dusk.md").contains("[me](#writing/Novel%2FDusk.md)"));
    editor.read_with(cx, |editor, _| {
        assert!(editor.file_text().contains(to));
        assert!(!editor.is_dirty());
    });

    rename_in_sidebar(
        &shell,
        crate::library::Entry::Folder("Novel".into()),
        "Saga",
        cx,
    );
    let to = "(#writing/Saga%2FDusk.md)";
    assert!(read("Shut.md").contains(to));
    assert!(read("Saga/Open.md").contains(to));
    let open = shell.read_with(cx, Shell::open_editor).unwrap();
    assert!(open.read_with(cx, |editor, _| editor.file_text().contains(to)));
}

#[gpui::test]
fn links_in_an_open_book_follow_only_a_rename_that_happened(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let files = [
        ("Novel/A.md", "See [b](#writing/Novel%2FBell.md)."),
        ("Novel/Bell.md", "Hm."),
        ("Novel/Taken.md", "Other."),
    ];
    let (shell, cx) = shell_with(dir.path(), &files, cx);
    let read = |name: &str| std::fs::read_to_string(dir.path().join(name)).unwrap();
    shell.update_in(cx, |shell, window, cx| {
        shell.open_manuscript("Novel", Some("Novel/A.md"), window, cx);
    });
    cx.run_until_parked();
    let shown = |cx: &mut VisualTestContext| {
        shell.read_with(cx, |shell, cx| {
            let book = shell.book_view().unwrap().read(cx);
            book.editor("Novel/A.md").unwrap().read(cx).file_text()
        })
    };
    let bell = || crate::library::Entry::Writing("Novel/Bell.md".into());

    rename_in_sidebar(&shell, bell(), "Taken", cx);
    assert!(dir.path().join("Novel/Bell.md").exists());
    assert!(shown(cx).contains("Novel%2FBell.md"));

    rename_in_sidebar(&shell, bell(), "Dusk (old)", cx);
    let name = "Novel/Dusk (old).md";
    assert!(memoire_core::titles::links_to(&shown(cx), name));
    assert!(memoire_core::titles::links_to(&read("Novel/A.md"), name));
}
