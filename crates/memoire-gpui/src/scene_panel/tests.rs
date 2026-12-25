use super::check::{Checked, Finding};
use super::*;
use gpui::{TestAppContext, VisualTestContext};
use memoire_core::codex::{Clash, EntityInput, EntityKind, MatchMode};
use tempfile::TempDir;

const TEXT: &str = "---\nsynopsis: \"One.\\nTwo.\"\n---\n\nAda sailed. Tobias waited for Ada.\n\n> Ada wrote back to Tobias.\n\nTobias slept.\n";

struct Scene {
    dir: TempDir,
    editor: Entity<EditorView>,
    panel: Entity<ScenePanel>,
}

impl Scene {
    fn new(cx: &mut TestAppContext) -> (Self, &mut VisualTestContext) {
        cx.update(|cx| {
            cx.set_global(Store::default());
            theme::refresh(cx);
            crate::toast::init(cx);
        });
        let dir = tempfile::tempdir().unwrap();
        save_entry(&dir, "Ada");
        let path = dir.path().join("Scene.md");
        std::fs::write(&path, TEXT).unwrap();
        let entries = codex::list_entities(dir.path(), None).unwrap();
        let document = editor_core::parse("Scene.md", TEXT);
        let saved_to = path.clone();
        let editor = cx.new(|cx| {
            let mut editor = EditorView::new(document, Some(saved_to), cx);
            editor.set_codex(entries, cx);
            editor
        });
        let files = vec![("Scene.md".to_string(), path)];
        let (root, shown) = (Some(dir.path().to_path_buf()), editor.clone());
        let (panel, cx) = cx.add_window_view(|window, cx| {
            ScenePanel::new(shown, root, "Scene.md".into(), files, window, cx)
        });
        cx.run_until_parked();
        (Self { dir, editor, panel }, cx)
    }

    fn unknown(&self, cx: &mut VisualTestContext) -> Vec<(String, usize)> {
        self.panel.update(cx, |panel, cx| {
            panel
                .unknown_here(cx)
                .iter()
                .map(|n| (n.name.clone(), n.count))
                .collect()
        })
    }
}

fn save_entry(dir: &TempDir, name: &str) {
    let input = EntityInput {
        scope: None,
        name: name.into(),
        kind: EntityKind::Character,
        aliases: Vec::new(),
        summary: "Chartmaker.".into(),
        fields: Vec::new(),
        relationships: Vec::new(),
        match_mode: MatchMode::CaseSensitive,
        pinned: false,
        notes: String::new(),
    };
    codex::save_entity(dir.path(), &input, None).unwrap();
}

#[gpui::test]
fn an_entry_lists_every_mention_and_follows_edits(cx: &mut TestAppContext) {
    let (scene, cx) = Scene::new(cx);
    let path = scene
        .editor
        .read_with(cx, |editor, _| editor.named_entries()[0].0.path.clone());
    scene
        .panel
        .update(cx, |panel, cx| panel.open_entry(path, cx));
    let mentions = |cx: &mut VisualTestContext| {
        scene.panel.read_with(cx, |panel, _| match &panel.view {
            View::Entry(open) => open
                .mentions
                .iter()
                .map(|m| (m.block, m.end))
                .collect::<Vec<_>>(),
            _ => panic!("the entry isn't open"),
        })
    };
    let found = mentions(cx);
    assert_eq!(
        found.iter().map(|(_, end)| *end).collect::<Vec<_>>(),
        [3, 33, 3],
        "both in the paragraph and the one in the quote"
    );

    let (block, end) = found[1];
    scene.panel.update_in(cx, |panel, window, cx| {
        panel.jump(block, end, window, cx);
    });
    scene.editor.update_in(cx, |editor, window, cx| {
        gpui::EntityInputHandler::replace_text_in_range(editor, None, " and Ada", window, cx);
    });
    cx.run_until_parked();
    assert_eq!(mentions(cx).len(), 4);
}

#[gpui::test]
fn a_synopsis_keeps_its_lines_and_saves_when_asked(cx: &mut TestAppContext) {
    let (scene, cx) = Scene::new(cx);
    let saved = |cx: &mut VisualTestContext| {
        scene
            .editor
            .read_with(cx, |editor, _| editor.meta().get("synopsis").to_string())
    };
    scene.panel.update_in(cx, |panel, window, cx| {
        panel.synopsis.focus_handle(cx).focus(window, cx);
    });
    cx.run_until_parked();
    scene.panel.update(cx, ScenePanel::save_synopsis);
    assert_eq!(saved(cx), "One.\nTwo.");

    scene.panel.update(cx, |panel, cx| {
        panel
            .synopsis
            .update(cx, |field, cx| field.set_text("Three.\nFour.", cx));
        panel.synopsis_edited = true;
        panel.save_synopsis(cx);
    });
    assert_eq!(saved(cx), "Three.\nFour.");
}

#[gpui::test]
fn a_renamed_suggestion_leaves_the_list_and_still_matches(cx: &mut TestAppContext) {
    let (scene, cx) = Scene::new(cx);
    assert_eq!(scene.unknown(cx), [("Tobias".to_string(), 3)]);

    scene.panel.update_in(cx, |panel, window, cx| {
        let found = panel.unknown_here(cx)[0].clone();
        panel.start_adding(Some(&found), window, cx);
        let name = panel.adding.as_ref().unwrap().name.clone();
        name.update(cx, |field, cx| {
            field.set_text("Tobias Wren", cx);
        });
        panel.add_entry(window, cx);
    });
    assert!(scene.unknown(cx).is_empty());
    let named: Vec<(String, usize)> = scene.editor.read_with(cx, |editor, _| {
        editor
            .named_entries()
            .iter()
            .map(|(entry, n)| (entry.name.clone(), *n))
            .collect()
    });
    assert_eq!(named, [("Ada".into(), 3), ("Tobias Wren".into(), 3)]);
    assert_eq!(
        codex::list_entities(scene.dir.path(), None).unwrap().len(),
        2
    );
}

#[gpui::test]
fn every_view_draws(cx: &mut TestAppContext) {
    let (scene, cx) = Scene::new(cx);
    scene.panel.update(cx, |panel, cx| {
        panel.status_menu = true;
        cx.notify();
    });
    cx.run_until_parked();
    scene.panel.update(cx, |panel, cx| {
        let editor = panel.editor.read(cx);
        let clash = Clash {
            entry: "Ada".into(),
            sheet: "Chartmaker.".into(),
            writing: "sailed".into(),
            paragraph: 2,
        };
        let paragraphs = editor.paragraphs();
        assert_eq!(paragraphs.len(), 3);
        let checked = Checked {
            findings: vec![Finding::new(clash, &paragraphs)],
            revision: editor.revision(),
        };
        panel.checking = Some(Checking::Done(checked));
        panel.show(View::Check, cx);
    });
    cx.run_until_parked();
}

#[test]
fn the_width_stays_in_bounds() {
    let mut store = Store::default();
    assert_eq!(saved_width(&store), DEFAULT_WIDTH);
    store.set(key::SCENE_WIDTH, "9000");
    assert_eq!(saved_width(&store), MAX_WIDTH);
    store.set(key::SCENE_WIDTH, "wide");
    assert_eq!(saved_width(&store), DEFAULT_WIDTH);
}
