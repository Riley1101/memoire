//! What the companion sends the UI while it reads.
//!
//! Notes and fixes are anchored by a quote of the text they're about rather
//! than by offsets: models count characters badly, and the text may have moved
//! on by the time the note arrives. The editor finds the quote near the
//! selection and drops a note whose quote it can't find.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum AgentEvent {
    Text {
        author: String,
        delta: String,
    },
    Note(MarginNote),
    Question {
        text: String,
    },
    Recall {
        query: String,
        passages: Vec<Passage>,
    },
    Fix(MechanicalFix),
    Done,
    Error {
        message: String,
        problem: Problem,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Problem {
    Credit,
    Key,
    Busy,
    Offline,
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
