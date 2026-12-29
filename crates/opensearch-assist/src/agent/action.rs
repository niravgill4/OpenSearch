//! The steps the assistant can take, and the strict reading of a model's reply.

use serde::Deserialize;

use super::AgentError;
use crate::tasks::tidy_reply;

const MAX_REPLY: usize = 32 * 1024;
const MAX_URL: usize = 2048;
const MAX_QUERY: usize = 500;
const MAX_TYPED: usize = 2000;
const MAX_ANSWER: usize = 20_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    Up,
    Down,
    Top,
    Bottom,
}

/// One step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    OpenPage { url: String },
    Search { query: String },
    Click { selector_id: u32 },
    Type { selector_id: u32, text: String },
    Scroll { direction: Direction },
    Read,
    Finish { answer: String },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    action: String,
    url: Option<String>,
    query: Option<String>,
    id: Option<u32>,
    text: Option<String>,
    direction: Option<Direction>,
    answer: Option<String>,
}

/// Reads a model's reply as exactly one action. The reply must be one JSON object with the
/// fields of that action and no others; a surrounding code fence is allowed.
pub fn parse_action(reply: &str) -> Result<Action, AgentError> {
    if reply.len() > MAX_REPLY {
        return Err(AgentError::NotAnAction);
    }
    let tidy = tidy_reply(reply);
    let mut body = tidy.as_str();
    if let Some(inner) = body.strip_prefix("```").and_then(|b| b.strip_suffix("```")) {
        body = inner.strip_prefix("json").unwrap_or(inner).trim();
    }
    // Without this an array would be accepted as the object's fields in order.
    if !body.starts_with('{') {
        return Err(AgentError::NotAnAction);
    }
    let r: Reply = serde_json::from_str(body).map_err(|_| AgentError::NotAnAction)?;
    let fields = [
        r.url.is_some(),
        r.query.is_some(),
        r.id.is_some(),
        r.text.is_some(),
        r.direction.is_some(),
        r.answer.is_some(),
    ]
    .iter()
    .filter(|present| **present)
    .count();
    let text_of = |value: Option<String>, max: usize| {
        value
            .filter(|v| !v.trim().is_empty() && v.len() <= max)
            .ok_or(AgentError::NotAnAction)
    };
    let (action, expected) = match r.action.as_str() {
        "open_page" => {
            let url = text_of(r.url, MAX_URL)?;
            // A real address has no spaces or control characters.
            if url.chars().any(|c| c.is_control() || c.is_whitespace()) {
                return Err(AgentError::NotAnAction);
            }
            (Action::OpenPage { url }, 1)
        }
        "search" => (
            Action::Search {
                query: crate::text::line(&text_of(r.query, MAX_QUERY)?, MAX_QUERY),
            },
            1,
        ),
        "click" => (
            Action::Click {
                selector_id: r.id.ok_or(AgentError::NotAnAction)?,
            },
            1,
        ),
        "type" => (
            Action::Type {
                selector_id: r.id.ok_or(AgentError::NotAnAction)?,
                text: r
                    .text
                    .filter(|t| t.len() <= MAX_TYPED)
                    .ok_or(AgentError::NotAnAction)?,
            },
            2,
        ),
        "scroll" => (
            Action::Scroll {
                direction: r.direction.ok_or(AgentError::NotAnAction)?,
            },
            1,
        ),
        "read" => (Action::Read, 0),
        "finish" => (
            Action::Finish {
                answer: crate::text::clean(&text_of(r.answer, MAX_ANSWER)?, MAX_ANSWER),
            },
            1,
        ),
        _ => return Err(AgentError::NotAnAction),
    };
    if fields == expected {
        Ok(action)
    } else {
        Err(AgentError::NotAnAction)
    }
}
