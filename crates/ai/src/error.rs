//! What can go wrong with AI, in words fit to show the writer.

use thiserror::Error;

use crate::local::Local;

#[derive(Error, Debug)]
#[non_exhaustive]
pub enum AiError {
    #[error("AI is turned off.")]
    Disabled,

    #[error("No OpenRouter API key is set.")]
    MissingKey,

    #[error("{0} isn't installed on this computer.")]
    Missing(Local),

    #[error("{0} isn't signed in. Sign in from AI settings, then try again.")]
    SignedOut(Local),

    #[error("{0}")]
    Local(String),

    #[error("Couldn't reach the saved key: {0}")]
    Keyring(#[from] memoire_core::secret::SecretError),

    #[error("Network error: {0}")]
    Http(#[from] reqwest::Error),

    #[error("OpenRouter error: {0}")]
    Api(String),

    #[error("The model's answer couldn't be read. Try again, or use a larger model.")]
    Unreadable,

    #[error("The library index failed: {0}")]
    Index(#[from] rusqlite::Error),

    #[error("{0}")]
    Agent(String),
}

impl From<adk_rust::AdkError> for AiError {
    fn from(error: adk_rust::AdkError) -> Self {
        Self::Agent(error.to_string())
    }
}
