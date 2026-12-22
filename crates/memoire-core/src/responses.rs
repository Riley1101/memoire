use crate::error::ProviderError;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
pub struct Response<T> {
    pub success: bool,
    pub data: Option<T>,
    pub error: Option<String>,
}

impl<T> Response<T> {
    /// Creates a successful response with the provided data.
    /// Arguments:
    /// * `data` - The data to be included in the successful response.
    pub fn success(data: T) -> Self {
        Response {
            success: true,
            data: Some(data),
            error: None,
        }
    }
    /// Creates an error response with the provided error message.
    /// Arguments:
    /// * `error_msg` - The error message to be included in the error response.
    pub fn error(error_msg: String) -> Self {
        Response {
            success: false,
            data: None,
            error: Some(error_msg),
        }
    }
}

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct AutoCompleteResponse {
    suggestion: String,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct IntentResponse {
    pub intent: String,
    pub query: String,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct GrammarCheckResponse {
    pub corrections: String,
    pub explanation: String,
}

/// Strips a ```json ... ``` (or plain ``` ... ```) fence if the model wrapped its
/// JSON reply in one, since chat models often do this despite being asked not to.
pub(crate) fn strip_code_fence(text: &str) -> &str {
    let trimmed = text.trim();
    if let Some(rest) = trimmed.strip_prefix("```") {
        let rest = rest.strip_prefix("json").unwrap_or(rest);
        if let Some(end) = rest.rfind("```") {
            return rest[..end].trim();
        }
    }
    trimmed
}

/// Reads a JSON object out of a model's reply, tolerating a code fence or a
/// sentence before it.
pub fn parse_json_reply<T: for<'de> Deserialize<'de>>(raw: &str) -> Result<T, ProviderError> {
    let candidate = strip_code_fence(raw);

    if let Ok(v) = serde_json::from_str(candidate) {
        return Ok(v);
    }

    // Some models add a preamble ("Sure, here's the JSON:") despite being told not to.
    // Fall back to the outermost {...} block before giving up.
    if let (Some(start), Some(end)) = (candidate.find('{'), candidate.rfind('}')) {
        if start < end {
            if let Ok(v) = serde_json::from_str(&candidate[start..=end]) {
                return Ok(v);
            }
        }
    }

    Err(ProviderError::Api(format!(
        "Failed to parse JSON response: {candidate}"
    )))
}
