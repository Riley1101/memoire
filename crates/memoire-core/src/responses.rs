use crate::error::ProviderError;
use serde::Deserialize;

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

pub fn parse_json_reply<T: for<'de> Deserialize<'de>>(raw: &str) -> Result<T, ProviderError> {
    let candidate = strip_code_fence(raw);

    if let Ok(v) = serde_json::from_str(candidate) {
        return Ok(v);
    }

    if let (Some(start), Some(end)) = (candidate.find('{'), candidate.rfind('}'))
        && start < end
        && let Ok(v) = serde_json::from_str(&candidate[start..=end])
    {
        return Ok(v);
    }

    Err(ProviderError::Api(format!(
        "Failed to parse JSON response: {candidate}"
    )))
}
