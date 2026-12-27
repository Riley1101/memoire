//! The companion's tools. They're how it speaks to the page: a note in the
//! margin, a question, passages recalled from the library, a mechanical fix.
//! Each sends an [`AgentEvent`] to the UI as it's called, so notes appear while
//! the reply is still coming, and answers the model so it knows what landed.
//!
//! A note or fix whose quote isn't in the text the agent was shown is turned
//! back (straight quotation marks for curly ones are let pass, and the writer's
//! are kept), as is a fix that isn't mechanical ([`crate::guard`]): the model is
//! told why and can leave a note instead.

use crate::context::{WritingContext, quoted_like};
use crate::event::{AgentEvent, FixKind, MarginNote, MechanicalFix, NoteKind};
use crate::guard;
use crate::index::Index;
use crate::provider::Settings;
use crate::tasks;
use crate::usage::Meter;
use adk_rust::prelude::*;
use adk_rust::serde_json::{Value, json};
use futures_channel::mpsc::UnboundedSender;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

const MAX_RECALL: usize = 8;
const MAX_FIX_CHARS: usize = 600;

#[derive(Clone)]
pub struct ToolEnv {
    pub events: UnboundedSender<AgentEvent>,
    pub context: Arc<WritingContext>,
    pub index: Option<Arc<Index>>,
    pub settings: Settings,
    pub meter: Meter,
}

impl ToolEnv {
    fn send(&self, event: AgentEvent) {
        let _ = self.events.unbounded_send(event);
    }
}

fn refused(reason: impl std::fmt::Display) -> Value {
    json!({ "accepted": false, "reason": reason.to_string() })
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

pub fn add_note(env: ToolEnv) -> Arc<dyn Tool> {
    Arc::new(
        FunctionTool::new(
            "add_note",
            "Leave a note in the margin beside the quoted words: an observation or a question \
             for the writer. Never a rewrite.",
            move |_ctx, args| {
                let env = env.clone();
                async move {
                    let args: AddNoteArgs = adk_rust::serde_json::from_value(args)
                        .map_err(|e| AdkError::tool(e.to_string()))?;
                    let Some(anchor) = env.context.as_written(&args.anchor) else {
                        return Ok(refused(
                            "the anchor isn't in the passage; quote the words exactly as written",
                        ));
                    };
                    env.send(AgentEvent::Note(MarginNote {
                        anchor,
                        kind: args.kind,
                        body: args.body,
                        why: args.why,
                    }));
                    Ok(accepted())
                }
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

pub fn ask(env: ToolEnv) -> Arc<dyn Tool> {
    Arc::new(
        FunctionTool::new(
            "ask",
            "Put a question to the writer about their work, to help them think it through.",
            move |_ctx, args| {
                let env = env.clone();
                async move {
                    let args: AskArgs = adk_rust::serde_json::from_value(args)
                        .map_err(|e| AdkError::tool(e.to_string()))?;
                    env.send(AgentEvent::Question {
                        text: args.question,
                    });
                    Ok(accepted())
                }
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

pub fn propose_fix(env: ToolEnv) -> Arc<dyn Tool> {
    Arc::new(
        FunctionTool::new(
            "propose_fix",
            "Propose a spelling, grammar, punctuation or citation-format fix the writer may \
             apply. Only mechanical corrections: anything that changes wording or meaning is \
             refused, so leave a note instead.",
            move |_ctx, args| {
                let env = env.clone();
                async move {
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
                            "the original isn't in the passage; quote it exactly as written",
                        ));
                    };
                    if original.contains('\n') {
                        return Ok(refused(
                            "a fix stays within one line; propose each line's fix on its own",
                        ));
                    }
                    if [&original, &replacement]
                        .iter()
                        .any(|text| text.chars().count() > MAX_FIX_CHARS)
                    {
                        return Ok(refused("too long; quote only the words the fix changes"));
                    }
                    if args.kind != FixKind::Citation
                        && let Err(why) = guard::check_mechanical(&original, &replacement)
                    {
                        return Ok(refused(format!(
                            "not a mechanical fix: {why}. Leave a note instead"
                        )));
                    }
                    env.send(AgentEvent::Fix(MechanicalFix {
                        original,
                        replacement,
                        kind: args.kind,
                        reason: args.reason,
                    }));
                    Ok(accepted())
                }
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

pub fn recall(env: ToolEnv, index: Arc<Index>) -> Arc<dyn Tool> {
    Arc::new(
        FunctionTool::new(
            "recall",
            "Find passages in the writer's own library: earlier chapters, notes, codex. Use it \
             before claiming anything about what the writer wrote elsewhere.",
            move |_ctx, args| {
                let env = env.clone();
                let index = index.clone();
                async move {
                    let args: RecallArgs = adk_rust::serde_json::from_value(args)
                        .map_err(|e| AdkError::tool(e.to_string()))?;
                    let limit = args.limit.unwrap_or(5).clamp(1, MAX_RECALL);
                    let query = args.query.clone();
                    let passages = tokio::task::spawn_blocking(move || {
                        index.search(&query, limit, args.binder.as_deref())
                    })
                    .await
                    .map_err(|e| AdkError::tool(e.to_string()))?
                    .map_err(|e| AdkError::tool(e.to_string()))?;
                    env.send(AgentEvent::Recall {
                        query: args.query,
                        passages: passages.clone(),
                    });
                    Ok(json!({ "passages": passages }))
                }
            },
        )
        .with_parameters_schema::<RecallArgs>()
        .with_read_only(true)
        .with_concurrency_safe(true),
    )
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
struct CheckContinuityArgs {}

pub fn check_continuity(env: ToolEnv) -> Arc<dyn Tool> {
    Arc::new(
        FunctionTool::new(
            "check_continuity",
            "Check the passage against the full codex sheets of what it names, and mark each \
             place where it plainly contradicts a sheet. Use it before giving continuity notes.",
            move |_ctx, _args| {
                let env = env.clone();
                async move {
                    if env.context.sheets.is_empty() {
                        return Ok(json!({ "clashes": [], "note": "the passage names no codex entries" }));
                    }
                    let found = tasks::check_continuity(
                        &env.settings,
                        &env.meter,
                        &env.context.sheets,
                        &env.context.window,
                    )
                    .await
                    .map_err(|e| AdkError::tool(e.to_string()))?;
                    for clash in &found.clashes {
                        if let Some(anchor) = env.context.as_written(&clash.writing) {
                            env.send(AgentEvent::Note(MarginNote {
                                anchor,
                                kind: NoteKind::Continuity,
                                body: format!(
                                    "{}'s sheet says \u{201c}{}\u{201d}; here it's \u{201c}{}\u{201d}.",
                                    clash.entry, clash.sheet, clash.writing
                                ),
                                why: Some(
                                    "Readers notice when an established detail changes without a reason."
                                        .to_string(),
                                ),
                            }));
                        }
                    }
                    Ok(json!({ "clashes": found.clashes }))
                }
            },
        )
        .with_parameters_schema::<CheckContinuityArgs>()
        .with_read_only(true),
    )
}
