//! What the companion sends the UI while it reads.
//!
//! Notes and fixes are anchored by a quote of the text they're about rather
//! than by offsets: models count characters badly, and the text may have moved
//! on by the time the note arrives. The editor finds the quote near the
//! selection and drops a note whose quote it can't find.
//!
//! A [`Step`] comes twice with the same `id`, when it starts and when it has
//! ended: one for every tool the companion uses and for what is made ready
//! before it answers. `about` is what it was done to (a name, a query, the words
//! quoted). A fix that was turned back is told without its replacement, which
//! may be a rewrite. [`AgentEvent::Thought`] is the model's own thinking, or a
//! summary of it, from those that share it. Nothing checks it, so the UI keeps
//! it out of sight until it's asked for. [`AgentEvent::ListNotes`] asks the UI to
//! show every open note together; it has them, so none are sent.
//!
//! [`Usage`] comes once, just before the end: the whole run's tokens and what
//! OpenRouter charged. `cached` is part of `input` and `reasoning` of `output`;
//! `unpriced` counts the calls whose charge isn't known, which `cost` leaves out,
//! and `planned` those a Claude or ChatGPT plan covers, which have no charge of their own.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    pub calls: u64,
    pub input: u64,
    pub output: u64,
    pub cached: u64,
    pub reasoning: u64,
    pub cost: f64,
    pub unpriced: u64,
    #[serde(default)]
    pub planned: u64,
}

impl Usage {
    pub fn call(cost: Option<f64>) -> Self {
        Self {
            calls: 1,
            cost: cost.unwrap_or(0.),
            unpriced: u64::from(cost.is_none()),
            ..Self::default()
        }
    }

    pub fn planned_call() -> Self {
        Self {
            planned: 1,
            ..Self::call(Some(0.))
        }
    }

    pub fn tokens(&self) -> u64 {
        self.input + self.output
    }
}

impl std::ops::AddAssign for Usage {
    fn add_assign(&mut self, other: Self) {
        self.calls += other.calls;
        self.input += other.input;
        self.output += other.output;
        self.cached += other.cached;
        self.reasoning += other.reasoning;
        self.cost += other.cost;
        self.unpriced += other.unpriced;
        self.planned += other.planned;
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum AgentEvent {
    Text { author: String, delta: String },
    Note(MarginNote),
    Question { text: String },
    Step(Step),
    Thought { delta: String },
    Fix(MechanicalFix),
    ListNotes,
    Usage(Usage),
    Done,
    Error { message: String, problem: Problem },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StepKind {
    Page,
    Library,
    Note,
    Ask,
    Fix,
    Echoes,
    Continuity,
    Sheet,
    Recall,
    Notes,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Step {
    pub id: u32,
    pub kind: StepKind,
    pub about: String,
    pub end: Option<StepEnd>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StepEnd {
    pub worked: bool,
    pub detail: String,
    pub entry: Option<String>,
    pub passages: Vec<Passage>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Problem {
    Credit,
    Key,
    Busy,
    Offline,
    PlanLimit,
    SignIn,
    ClaudeBusy,
    ClaudeOffline,
    CodexLimit,
    CodexSignIn,
    CodexBusy,
    CodexOffline,
    Other,
}

#[cfg_attr(feature = "desktop", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NoteKind {
    Question,
    Observation,
    Continuity,
    Craft,
    Argument,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarginNote {
    pub anchor: String,
    pub kind: NoteKind,
    pub body: String,
    pub why: Option<String>,
}

#[cfg_attr(feature = "desktop", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FixKind {
    Spelling,
    Grammar,
    Punctuation,
    Citation,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MechanicalFix {
    pub original: String,
    pub replacement: String,
    pub kind: FixKind,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Passage {
    pub writing: String,
    pub title: String,
    pub section: String,
    pub text: String,
    pub start_line: usize,
    pub end_line: usize,
}
