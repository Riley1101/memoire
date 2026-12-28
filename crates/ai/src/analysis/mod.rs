//! Readings that need no model: they run offline, in the browser build and
//! with AI turned off, and cost nothing. Ranges are byte offsets into the text
//! given, as they're computed here rather than guessed by a model.

pub mod echoes;
pub mod syllables;

pub use echoes::{Echo, EchoKind, find_echoes};
pub use syllables::{LineMeter, count_syllables, scan_lines};
