//! The companion's tools. They're how it speaks to the page: a note in the
//! margin, a question, passages recalled from the library, a mechanical fix.
//! Each of those sends an [`AgentEvent`] to the UI as it's called, so notes
//! appear while the reply is still coming, and answers the model so it knows
//! what landed. Two only look things up for the model: a codex sheet, and the
//! words the passage repeats ([`crate::analysis`]). One has the UI show all the
//! open notes together, and tells the model what they say.
//!
//! Every use of a tool is also a [`Step`] ([`ToolEnv::watch`]), told as it starts
//! and as it ends, so the writer can see all that was done, turned back or not.
//!
//! A [`ToolKind`] names each one, with the line that tells a reader how to use
//! it, so any mode can be given any of them ([`crate::agents`]).
//!
//! A note or fix whose quote isn't in the text the agent was shown is turned
//! back (straight quotation marks for curly ones are let pass, and the writer's
//! are kept), as is a fix that isn't mechanical ([`crate::guard`]): the model is
//! told why and can leave a note instead, if it has that tool. The continuity check
//! says which clashes it couldn't place on the page, so the model can.

use crate::analysis::{self, EchoKind};
use crate::context::{WritingContext, quoted_like};
use crate::event::{
    AgentEvent, FixKind, MarginNote, MechanicalFix, NoteKind, Passage, Step, StepEnd, StepKind,
};
use crate::guard;
use crate::index::Index;
use crate::provider::Settings;
use crate::tasks;
use crate::usage::Meter;
use adk_rust::prelude::*;
use adk_rust::serde_json::{Value, json};
use futures_channel::mpsc::UnboundedSender;
use memoire_core::codex::{Clash, full_sheet};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::ops::Range;
use std::sync::atomic::{AtomicU32, Ordering};

const MAX_RECALL: usize = 8;
const MAX_FIX_CHARS: usize = 600;
const MAX_ECHOES: usize = 20;
const ECHO_QUOTES: usize = 3;
const ECHO_AROUND: usize = 3;
const ECHOES_TOLD: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolKind {
    AddNote,
    Ask,
    ProposeFix,
    FindEchoes,
    CheckContinuity,
    ReadSheet,
    Recall,
    ListNotes,
}

impl ToolKind {
    #[cfg(test)]
    pub const ALL: [ToolKind; 8] = [
        ToolKind::AddNote,
        ToolKind::Ask,
        ToolKind::ProposeFix,
        ToolKind::FindEchoes,
        ToolKind::CheckContinuity,
        ToolKind::ReadSheet,
        ToolKind::Recall,
        ToolKind::ListNotes,
    ];

    pub fn guidance(self) -> &'static str {
        match self {
            ToolKind::AddNote => {
                "- Use `add_note` for each observation or question about a specific part of the text."
            }
            ToolKind::Ask => "- Use `ask` for a broader question for the writer to think about.",
            ToolKind::ProposeFix => {
                "- Use `propose_fix` only for spelling, grammar, punctuation or citation format. A fix that changes wording or meaning will be refused."
            }
            ToolKind::FindEchoes => {
                "- Use `find_echoes` when repeated or filler words may be getting in the way, or the writer asks about them. It only counts: most of what it finds is fine or deliberate, so mention only what a reader would trip on."
            }
            ToolKind::CheckContinuity => {
                "- Use `check_continuity` to compare the passage with the codex sheets of what it names. It marks the clashes in the margin; don't note those again."
            }
            ToolKind::ReadSheet => {
                "- Use `read_sheet` for the full codex sheet of someone or something the passage names, before saying anything its summary doesn't cover."
            }
            ToolKind::Recall => {
                "- Use `recall` to look up what the writer wrote elsewhere in their library before claiming something about it."
            }
            ToolKind::ListNotes => {
                "- Use `list_notes` when the writer asks to see, list or go through their notes. It shows them all together in the conversation, so don't repeat them: say in one sentence which to start with."
            }
        }
    }

    pub fn build(self, env: ToolEnv) -> Option<Arc<dyn Tool>> {
        Some(match self {
            ToolKind::AddNote => add_note(env),
            ToolKind::Ask => ask(env),
            ToolKind::ProposeFix => propose_fix(env),
            ToolKind::FindEchoes => find_echoes(env),
            ToolKind::CheckContinuity => check_continuity(env),
            ToolKind::ReadSheet => read_sheet(env),
            ToolKind::Recall => {
                let index = env.index.clone()?;
                recall(env, index)
            }
            ToolKind::ListNotes => list_notes(env),
        })
    }
}

#[derive(Clone)]
pub struct ToolEnv {
    pub events: UnboundedSender<AgentEvent>,
    pub context: Arc<WritingContext>,
    pub index: Option<Arc<Index>>,
    pub settings: Settings,
    pub meter: Meter,
    pub steps: Arc<AtomicU32>,
}

impl ToolEnv {
    pub fn begin(&self, kind: StepKind, about: &str) -> Step {
        let step = Step {
            id: self.steps.fetch_add(1, Ordering::Relaxed),
            kind,
            about: about.trim().to_string(),
            end: None,
        };
        self.send(AgentEvent::Step(step.clone()));
        step
    }

    pub fn finish(&self, step: Step, end: StepEnd) {
        let end = Some(end);
        self.send(AgentEvent::Step(Step { end, ..step }));
    }

    async fn watch(
        self,
        kind: StepKind,
        args: Value,
        work: impl Future<Output = Result<Value>>,
    ) -> Result<Value> {
        let step = self.begin(kind, about(kind, &args));
        let done = work.await;
        let end = match &done {
            Ok(answer) => self.ended(&step, answer),
            Err(error) => StepEnd {
                detail: error.to_string(),
                ..StepEnd::default()
            },
        };
        self.finish(step, end);
        done
    }

    fn ended(&self, step: &Step, answer: &Value) -> StepEnd {
        let many = |key: &str| answer[key].as_array().map_or(0, Vec::len);
        let done = |detail: String| StepEnd {
            worked: true,
            detail,
            ..StepEnd::default()
        };
        match step.kind {
            StepKind::Note | StepKind::Fix if answer["accepted"] == false => StepEnd {
                detail: answer["reason"].as_str().unwrap_or_default().to_string(),
                ..StepEnd::default()
            },
            StepKind::Echoes => done(repeats_told(&answer["echoes"])),
            StepKind::Continuity if self.context.sheets.is_empty() => {
                done("Nothing here has a codex entry".into())
            }
            StepKind::Continuity => done(match many("clashes") {
                0 => "No clashes".into(),
                1 => "1 clash".into(),
                n => format!("{n} clashes"),
            }),
            StepKind::Sheet => match self.context.sheet(&step.about) {
                Some(sheet) => StepEnd {
                    entry: Some(sheet.path.clone()),
                    ..done(String::new())
                },
                None => StepEnd {
                    detail: "The passage names no such entry".into(),
                    ..StepEnd::default()
                },
            },
            StepKind::Recall => StepEnd {
                passages: Vec::<Passage>::deserialize(&answer["passages"]).unwrap_or_default(),
                ..done(match many("passages") {
                    0 => "Found nothing".into(),
                    1 => "1 passage".into(),
                    n => format!("{n} passages"),
                })
            },
            StepKind::Notes => done(match many("notes") {
                0 => "None are open".into(),
                1 => "1 note".into(),
                n => format!("{n} notes"),
            }),
            _ => done(String::new()),
        }
    }

    fn send(&self, event: AgentEvent) {
        let _ = self.events.unbounded_send(event);
    }
}

fn about(kind: StepKind, args: &Value) -> &str {
    let key = match kind {
        StepKind::Note => "anchor",
        StepKind::Ask => "question",
        StepKind::Fix => "original",
        StepKind::Sheet => "name",
        StepKind::Recall => "query",
        _ => return "",
    };
    args[key].as_str().unwrap_or_default()
}

fn repeats_told(echoes: &Value) -> String {
    let told: Vec<String> = Vec::<Repeats>::deserialize(echoes)
        .unwrap_or_default()
        .iter()
        .take(ECHOES_TOLD)
        .map(|r| match r.kind {
            EchoKind::SameOpener => format!("{} sentences starting “{}”", r.times, r.word),
            _ if r.times == 1 => format!("“{}” once", r.word),
            _ => format!("“{}” {} times", r.word, r.times),
        })
        .collect();
    if told.is_empty() {
        return "Nothing stood out".into();
    }
    told.join(", ")
}

fn refused(reason: &str, advice: impl std::fmt::Display) -> Value {
    json!({ "accepted": false, "reason": reason, "advice": advice.to_string() })
}

fn accepted() -> Value {
    json!({ "accepted": true })
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
struct AddNoteArgs {
    #[schemars(description = "The exact words the note is about, copied from the passage.")]
    anchor: String,
    #[schemars(description = "question, observation, continuity, craft or argument.")]
    kind: NoteKind,
    #[schemars(
        description = "The note: an observation or a question, in one or two short sentences. Never a rewrite of the text."
    )]
    body: String,
    #[schemars(
        description = "Why it matters to a reader, in a few words. Leave out if the note already makes it clear."
    )]
    why: Option<String>,
}

fn add_note(env: ToolEnv) -> Arc<dyn Tool> {
    Arc::new(
        FunctionTool::new(
            "add_note",
            "Leave a note in the margin beside the quoted words: an observation or a question \
             for the writer. Never a rewrite.",
            move |_ctx, args| {
                let env = env.clone();
                env.clone().watch(StepKind::Note, args.clone(), async move {
                    let args: AddNoteArgs = adk_rust::serde_json::from_value(args)
                        .map_err(|e| AdkError::tool(e.to_string()))?;
                    let Some(anchor) = env.context.as_written(&args.anchor) else {
                        return Ok(refused(
                            "those words aren't in the passage",
                            "quote them exactly as written",
                        ));
                    };
                    env.send(AgentEvent::Note(MarginNote {
                        anchor,
                        kind: args.kind,
                        body: args.body,
                        why: args.why,
                    }));
                    Ok(accepted())
                })
            },
        )
        .with_parameters_schema::<AddNoteArgs>()
        .with_concurrency_safe(true),
    )
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
struct AskArgs {
    #[schemars(description = "One question for the writer to think about, in one sentence.")]
    question: String,
}

fn ask(env: ToolEnv) -> Arc<dyn Tool> {
    Arc::new(
        FunctionTool::new(
            "ask",
            "Put a question to the writer about their work, to help them think it through.",
            move |_ctx, args| {
                let env = env.clone();
                env.clone().watch(StepKind::Ask, args.clone(), async move {
                    let args: AskArgs = adk_rust::serde_json::from_value(args)
                        .map_err(|e| AdkError::tool(e.to_string()))?;
                    env.send(AgentEvent::Question {
                        text: args.question,
                    });
                    Ok(accepted())
                })
            },
        )
        .with_parameters_schema::<AskArgs>()
        .with_concurrency_safe(true),
    )
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
struct ProposeFixArgs {
    #[schemars(description = "The text as written, copied exactly: as little as the fix needs.")]
    original: String,
    #[schemars(description = "The corrected text.")]
    replacement: String,
    #[schemars(description = "spelling, grammar, punctuation or citation.")]
    kind: FixKind,
    #[schemars(description = "The rule broken, in a few words.")]
    reason: String,
}

fn propose_fix(env: ToolEnv) -> Arc<dyn Tool> {
    Arc::new(
        FunctionTool::new(
            "propose_fix",
            "Propose a spelling, grammar, punctuation or citation-format fix the writer may \
             apply. Only mechanical corrections: anything that changes wording or meaning is \
             refused.",
            move |_ctx, args| {
                let env = env.clone();
                env.clone().watch(StepKind::Fix, args.clone(), async move {
                    let args: ProposeFixArgs = adk_rust::serde_json::from_value(args)
                        .map_err(|e| AdkError::tool(e.to_string()))?;
                    let written = env.context.as_written(&args.original).and_then(|written| {
                        let replacement = if written == args.original {
                            args.replacement.clone()
                        } else {
                            quoted_like(&written, &args.replacement)?
                        };
                        Some((written, replacement))
                    });
                    let Some((original, replacement)) = written else {
                        return Ok(refused(
                            "those words aren't in the passage",
                            "quote them exactly as written",
                        ));
                    };
                    if original.contains('\n') {
                        return Ok(refused(
                            "it runs over more than one line",
                            "propose each line's fix on its own",
                        ));
                    }
                    if [&original, &replacement]
                        .iter()
                        .any(|text| text.chars().count() > MAX_FIX_CHARS)
                    {
                        return Ok(refused(
                            "it's too long",
                            "quote only the words the fix changes",
                        ));
                    }
                    if args.kind != FixKind::Citation
                        && let Err(why) = guard::check_mechanical(&original, &replacement)
                    {
                        return Ok(refused(
                            "it isn't a mechanical fix",
                            format!("{why}. Leave it, or make it a note if you can leave notes"),
                        ));
                    }
                    env.send(AgentEvent::Fix(MechanicalFix {
                        original,
                        replacement,
                        kind: args.kind,
                        reason: args.reason,
                    }));
                    Ok(accepted())
                })
            },
        )
        .with_parameters_schema::<ProposeFixArgs>()
        .with_concurrency_safe(true),
    )
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
struct RecallArgs {
    #[schemars(
        description = "Words to look for in the writer's library: names, places, things, phrases."
    )]
    query: String,
    #[schemars(description = "Only this book (binder); leave out to search everything.")]
    binder: Option<String>,
    #[schemars(description = "How many passages, at most 8.")]
    limit: Option<usize>,
}

fn recall(env: ToolEnv, index: Arc<Index>) -> Arc<dyn Tool> {
    Arc::new(
        FunctionTool::new(
            "recall",
            "Find passages in the writer's own library: earlier chapters, notes, codex. Use it \
             before claiming anything about what the writer wrote elsewhere.",
            move |_ctx, args| {
                let env = env.clone();
                let index = index.clone();
                env.watch(StepKind::Recall, args.clone(), async move {
                    let args: RecallArgs = adk_rust::serde_json::from_value(args)
                        .map_err(|e| AdkError::tool(e.to_string()))?;
                    let limit = args.limit.unwrap_or(5).clamp(1, MAX_RECALL);
                    let query = args.query;
                    let passages = tokio::task::spawn_blocking(move || {
                        index.search(&query, limit, args.binder.as_deref())
                    })
                    .await
                    .map_err(|e| AdkError::tool(e.to_string()))?
                    .map_err(|e| AdkError::tool(e.to_string()))?;
                    Ok(json!({ "passages": passages }))
                })
            },
        )
        .with_parameters_schema::<RecallArgs>()
        .with_read_only(true)
        .with_concurrency_safe(true),
    )
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
struct CheckContinuityArgs {}

fn check_continuity(env: ToolEnv) -> Arc<dyn Tool> {
    Arc::new(
        FunctionTool::new(
            "check_continuity",
            "Check the passage against the full codex sheets of what it names, and mark each \
             place where it plainly contradicts a sheet. Use it before giving continuity notes. \
             A clash with `marked` false couldn't be placed: note it yourself, quoting the page \
             exactly.",
            move |_ctx, args| {
                let env = env.clone();
                env.clone().watch(StepKind::Continuity, args, async move {
                    if env.context.sheets.is_empty() {
                        return Ok(
                            json!({ "clashes": [], "note": "the passage names no codex entries" }),
                        );
                    }
                    let found = tasks::check_continuity(
                        &env.settings,
                        &env.meter,
                        &env.context.sheets,
                        &env.context.window,
                    )
                    .await
                    .map_err(|e| AdkError::tool(e.to_string()))?;
                    Ok(json!({ "clashes": mark(&env, &found.clashes) }))
                })
            },
        )
        .with_parameters_schema::<CheckContinuityArgs>()
        .with_read_only(true),
    )
}

fn mark(env: &ToolEnv, clashes: &[Clash]) -> Vec<Value> {
    let mut told = Vec::new();
    for clash in clashes {
        let anchor = env.context.as_written(&clash.writing);
        told.push(json!({
            "entry": clash.entry,
            "sheet": clash.sheet,
            "writing": clash.writing,
            "paragraph": clash.paragraph,
            "marked": anchor.is_some(),
        }));
        let Some(anchor) = anchor else { continue };
        env.send(AgentEvent::Note(MarginNote {
            anchor,
            kind: NoteKind::Continuity,
            body: format!(
                "{}'s sheet says \u{201c}{}\u{201d}; here it's \u{201c}{}\u{201d}.",
                clash.entry, clash.sheet, clash.writing
            ),
            why: Some(
                "Readers notice when an established detail changes without a reason.".to_string(),
            ),
        }));
    }
    told
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
struct ReadSheetArgs {
    #[schemars(description = "The entry's name, or another name it goes by.")]
    name: String,
}

fn read_sheet(env: ToolEnv) -> Arc<dyn Tool> {
    Arc::new(
        FunctionTool::new(
            "read_sheet",
            "Read the writer's full codex sheet for a character, place, group or thing the \
             passage names: its details, relationships and notes.",
            move |_ctx, args| {
                let env = env.clone();
                env.clone()
                    .watch(StepKind::Sheet, args.clone(), async move {
                        let args: ReadSheetArgs = adk_rust::serde_json::from_value(args)
                            .map_err(|e| AdkError::tool(e.to_string()))?;
                        Ok(match env.context.sheet(&args.name) {
                            Some(sheet) => json!({ "sheet": full_sheet(sheet) }),
                            None => {
                                let names: Vec<&str> =
                                    env.context.sheets.iter().map(|s| s.name.as_str()).collect();
                                json!({
                                    "sheet": null,
                                    "note": "the passage names no such codex entry",
                                    "entries": names,
                                })
                            }
                        })
                    })
            },
        )
        .with_parameters_schema::<ReadSheetArgs>()
        .with_read_only(true)
        .with_concurrency_safe(true),
    )
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
struct ListNotesArgs {}

fn list_notes(env: ToolEnv) -> Arc<dyn Tool> {
    Arc::new(
        FunctionTool::new(
            "list_notes",
            "Show the writer every note and fix still open on this writing, together in one \
             list. Use it when they ask to see their notes. With none open, nothing is shown.",
            move |_ctx, args| {
                let env = env.clone();
                env.clone().watch(StepKind::Notes, args, async move {
                    let notes = &env.context.notes;
                    if !notes.is_empty() {
                        env.send(AgentEvent::ListNotes);
                    }
                    Ok(json!({ "notes": notes, "shown": !notes.is_empty() }))
                })
            },
        )
        .with_parameters_schema::<ListNotesArgs>()
        .with_read_only(true)
        .with_concurrency_safe(true),
    )
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
struct FindEchoesArgs {}

fn find_echoes(env: ToolEnv) -> Arc<dyn Tool> {
    Arc::new(
        FunctionTool::new(
            "find_echoes",
            "Count what the passage repeats: words used again too soon, filler words and \
             phrases, and runs of sentences that start the same way. Each comes with a few \
             places, quoted as written. Repetition is often deliberate.",
            move |_ctx, args| {
                let env = env.clone();
                env.clone().watch(StepKind::Echoes, args, async move {
                    Ok(json!({ "echoes": echoes(&env.context) }))
                })
            },
        )
        .with_parameters_schema::<FindEchoesArgs>()
        .with_read_only(true)
        .with_concurrency_safe(true),
    )
}

#[derive(Debug, Serialize, Deserialize)]
struct Repeats {
    kind: EchoKind,
    word: String,
    times: usize,
    places: Vec<String>,
}

fn echoes(context: &WritingContext) -> Vec<Repeats> {
    let text = context.shown();
    let names: HashSet<String> = context
        .sheets
        .iter()
        .flat_map(|sheet| std::iter::once(&sheet.name).chain(&sheet.aliases))
        .flat_map(|name| name.split_whitespace())
        .map(str::to_lowercase)
        .collect();
    let mut found: Vec<Repeats> = Vec::new();
    for echo in analysis::find_echoes(&text) {
        let repeated = echo.kind == EchoKind::Repeated;
        if repeated && names.contains(&echo.word) {
            continue;
        }
        let at = found
            .iter()
            .position(|r| r.kind == echo.kind && r.word == echo.word)
            .unwrap_or_else(|| {
                found.push(Repeats {
                    kind: echo.kind,
                    word: echo.word.clone(),
                    times: usize::from(repeated),
                    places: Vec::new(),
                });
                found.len() - 1
            });
        let repeats = &mut found[at];
        repeats.times += 1;
        for range in echo.earlier.into_iter().chain([echo.range]) {
            let place = around(&text, range);
            if repeats.places.len() < ECHO_QUOTES && !repeats.places.contains(&place) {
                repeats.places.push(place);
            }
        }
    }
    found.sort_by_key(|repeats| std::cmp::Reverse(repeats.times));
    found.truncate(MAX_ECHOES);
    found
}

fn around(text: &str, range: Range<usize>) -> String {
    let before = text[..range.start].rsplit('\n').next().unwrap_or_default();
    let after = text[range.end..].split('\n').next().unwrap_or_default();
    let start = before
        .rmatch_indices(char::is_whitespace)
        .nth(ECHO_AROUND)
        .map_or(0, |(i, space)| i + space.len());
    let end = after
        .match_indices(char::is_whitespace)
        .nth(ECHO_AROUND)
        .map_or(after.len(), |(i, _)| i);
    let start = range.start - before.len() + start;
    text[start..range.end + end].trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use memoire_core::codex::{Entity, EntityKind, Field, MatchMode};

    fn ilse() -> Entity {
        Entity {
            path: "Codex/Ilse.md".into(),
            scope: None,
            name: "Ilse Marrow".into(),
            kind: EntityKind::Character,
            aliases: vec!["The Keeper".into()],
            summary: "Keeps the light.".into(),
            fields: vec![Field {
                key: "eyes".into(),
                value: "Grey".into(),
            }],
            relationships: Vec::new(),
            match_mode: MatchMode::default(),
            pinned: false,
            notes: String::new(),
        }
    }

    fn context(window: &str) -> WritingContext {
        WritingContext {
            window: window.into(),
            sheets: vec![ilse()],
            ..Default::default()
        }
    }

    #[test]
    fn echoes_are_counted_and_quoted_as_written() {
        let context = context(
            "“The lantern’s out,” said Ilse.\nIlse lit the lantern again. The lantern was just a lantern.",
        );
        let found = echoes(&context);
        let lantern = found.iter().find(|r| r.word == "lantern").unwrap();
        assert_eq!((lantern.kind, lantern.times), (EchoKind::Repeated, 4));
        assert_eq!(lantern.places.len(), ECHO_QUOTES);
        assert!(
            found
                .iter()
                .any(|r| r.kind == EchoKind::Crutch && r.times == 1)
        );
        assert!(!found.iter().any(|r| r.word == "ilse"), "{found:?}");
        for place in found.iter().flat_map(|r| &r.places) {
            assert!(place.contains(' ') && !place.contains('\n'), "{place}");
            assert_eq!(context.as_written(place).as_ref(), Some(place));
        }
    }

    #[test]
    fn echoes_come_only_from_the_selection() {
        let mut context = context("The lantern. The lantern. Nothing here.");
        context.selection = Some(crate::context::Selection {
            text: "Nothing here.".into(),
        });
        assert!(echoes(&context).is_empty());
    }

    #[test]
    fn a_sheet_is_found_by_any_of_its_names() {
        let context = context("");
        for name in ["Ilse Marrow", " ilse marrow ", "the keeper"] {
            let sheet = context.sheet(name).expect(name);
            assert!(full_sheet(sheet).contains("Eyes: Grey"));
        }
        assert!(context.sheet("Aria").is_none());
    }

    #[test]
    fn a_clash_that_cannot_be_placed_is_said_so() {
        let (events, mut sent) = futures_channel::mpsc::unbounded();
        let env = ToolEnv {
            events,
            context: Arc::new(context("Her blue eyes shone.")),
            index: None,
            settings: Settings::open_router("test", "scripted"),
            meter: Meter::new(crate::usage::Job::Check, None),
            steps: Arc::default(),
        };
        let clash = |writing: &str| Clash {
            entry: "Ilse".into(),
            sheet: "grey".into(),
            writing: writing.into(),
            paragraph: 1,
        };
        let told = mark(&env, &[clash("blue eyes"), clash("eyes are blue")]);
        assert_eq!(told[0]["marked"], true);
        assert_eq!(told[1]["marked"], false);
        drop(env);
        let notes: Vec<AgentEvent> =
            futures_executor::block_on(adk_rust::futures::StreamExt::collect(&mut sent));
        assert!(
            matches!(notes.as_slice(), [AgentEvent::Note(n)] if n.anchor == "blue eyes"),
            "{notes:?}"
        );
    }
}
