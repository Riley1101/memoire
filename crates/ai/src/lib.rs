//! Memoire's AI, all of it in one place: who answers, OpenRouter with a key
//! kept by `memoire_core::secret` ([`provider`]) or a program the writer already
//! has ([`local`]: Claude Code or OpenAI Codex), the story codex's one-off jobs
//! ([`tasks`]), the library index the companion recalls from ([`index`]), the
//! notes it has left open ([`notes`]), what it all costs ([`usage`]), and the
//! writing companion itself ([`Assistant`]).
//!
//! The companion reads alongside the writer: it asks questions, points things
//! out, explains why, and recalls what the writer wrote before. It never
//! writes the writer's prose. The only change it may offer the page is a
//! mechanical fix (spelling, grammar, punctuation, citation format), which the
//! writer applies with a click; everything else is a margin note or a question.
//!
//! What a browser build can use is always here: the events the UI draws
//! ([`event`]), the check that keeps fixes mechanical ([`guard`]) and the
//! analyses that need no model ([`analysis`]). Everything that calls a model
//! needs the `desktop` feature.

pub mod analysis;
pub mod event;
pub mod guard;
pub mod mode;

#[cfg(feature = "desktop")]
mod agents;
#[cfg(feature = "desktop")]
mod assistant;
#[cfg(feature = "desktop")]
pub mod claude;
#[cfg(feature = "desktop")]
mod codex_cli;
#[cfg(feature = "desktop")]
pub mod context;
#[cfg(feature = "desktop")]
pub mod error;
#[cfg(feature = "desktop")]
pub mod index;
#[cfg(feature = "desktop")]
pub mod local;
#[cfg(feature = "desktop")]
pub mod notes;
#[cfg(feature = "desktop")]
pub mod provider;
#[cfg(feature = "desktop")]
pub mod runtime;
#[cfg(feature = "desktop")]
pub mod tasks;
#[cfg(feature = "desktop")]
mod tools;
#[cfg(feature = "desktop")]
pub mod usage;

pub use event::{
    AgentEvent, FixKind, MarginNote, MechanicalFix, NoteKind, Passage, Problem, Step, StepEnd,
    StepKind, Usage,
};
pub use mode::Mode;

#[cfg(feature = "desktop")]
pub use assistant::{AgentRequest, Assistant, Run};
#[cfg(feature = "desktop")]
pub use context::{CodexEntry, Selection, Turn, WritingContext};
#[cfg(feature = "desktop")]
pub use error::AiError;
#[cfg(feature = "desktop")]
pub use local::Local;
