//! Seeing a page and acting on it, through small scripts run inside it.
//!
//! The page shares its JavaScript world with these scripts and can lie to them, so what comes
//! back is only ever a description to be checked. The address is taken from the browser, not
//! from the page.

use std::collections::HashSet;

use serde::Deserialize;

use super::{sensitive, Action, AgentError, Direction};
use crate::text;

const MAX_JSON: usize = 1024 * 1024;
const MAX_ELEMENTS: usize = 150;
const MAX_LABEL: usize = 100;
const MAX_TEXT: usize = 6000;

/// Numbers the visible things that can be used on a page and returns them, with the page's
/// title and text, as a JSON string. The values of input boxes are not read.
pub const OBSERVE_SCRIPT: &str = include_str!("observe.js");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElementKind {
    Link,
    Button,
    TextField,
    PasswordField,
    /// Payment card or bank details.
    CardField,
    FileField,
    Checkbox,
    Choice,
    Other,
}

impl ElementKind {
    fn words(self) -> &'static str {
        match self {
            ElementKind::Link => "link",
            ElementKind::Button => "button",
            ElementKind::TextField => "text box",
            ElementKind::PasswordField => "password box",
            ElementKind::CardField => "payment box",
            ElementKind::FileField => "file picker",
            ElementKind::Checkbox => "tick box",
            ElementKind::Choice => "list",
            ElementKind::Other => "item",
        }
    }
}

/// One numbered thing on the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Element {
    pub id: u32,
    pub kind: ElementKind,
    pub label: String,
    /// Where it leads, for links.
    pub href: Option<String>,
    /// The `type` of an input, lower case.
    pub input_type: String,
    pub autocomplete: String,
    /// The field's `name` and `id`.
    pub field_name: String,
    /// Using it would send a form.
    pub submits: bool,
    /// Where that form goes.
    pub sends_to: Option<String>,
    /// The page marks it as a download.
    pub download: bool,
}

/// What the assistant sees.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Observation {
    /// From the browser, never from the page.
    pub url: String,
    pub title: String,
    pub text: String,
    pub elements: Vec<Element>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawPage {
    title: String,
    text: String,
    elements: Vec<RawElement>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawElement {
    id: u32,
    tag: String,
    #[serde(rename = "type")]
    input_type: String,
    role: String,
    editable: bool,
    label: String,
    href: Option<String>,
    autocomplete: String,
    name: String,
    form: bool,
    action: Option<String>,
    download: bool,
}

impl Observation {
    /// Reads what [`OBSERVE_SCRIPT`] returned. WebViews that hand a script's string back as
    /// quoted JSON are understood too.
    pub fn from_json(page_url: &str, json: &str) -> Result<Self, AgentError> {
        if json.len() > MAX_JSON * 2 {
            return Err(AgentError::UnreadablePage);
        }
        let unquoted: String;
        let mut json = json.trim();
        if json.starts_with('"') {
            unquoted = serde_json::from_str(json).map_err(|_| AgentError::UnreadablePage)?;
            json = &unquoted;
        }
        if json.len() > MAX_JSON || !json.starts_with('{') {
            return Err(AgentError::UnreadablePage);
        }
        let raw: RawPage = serde_json::from_str(json).map_err(|_| AgentError::UnreadablePage)?;
        let mut ids = HashSet::new();
        let elements = raw
            .elements
            .into_iter()
            .filter(|e| ids.insert(e.id))
            .take(MAX_ELEMENTS)
            .map(element)
            .collect();
        Ok(Self {
            url: text::line(page_url, 4096),
            title: text::line(&raw.title, 300),
            text: text::clean(&raw.text, MAX_TEXT),
            elements,
        })
    }

    pub fn element(&self, id: u32) -> Option<&Element> {
        self.elements.iter().find(|e| e.id == id)
    }

    /// The page as a model is shown it.
    pub fn describe(&self) -> String {
        let mut out = format!(
            "Address: {}\nTitle: {}\nItems:\n",
            text::line(&self.url, 300),
            self.title
        );
        for e in &self.elements {
            out.push_str(&format!("[{}] {} \"{}\"", e.id, e.kind.words(), e.label));
            if let Some(href) = &e.href {
                out.push_str(&format!(" -> {}", text::line(href, 120)));
            }
            out.push('\n');
        }
        out.push_str("Text:\n");
        out.push_str(&self.text);
        out
    }
}

fn element(raw: RawElement) -> Element {
    let tag = raw.tag.to_ascii_lowercase();
    let input_type = text::line(&raw.input_type.to_ascii_lowercase(), 30);
    let role = raw.role.to_ascii_lowercase();
    let label = text::line(&raw.label, MAX_LABEL);
    let autocomplete = text::line(&raw.autocomplete.to_ascii_lowercase(), 100);
    let field_name = text::line(&raw.name, 100);

    let mut kind = match (tag.as_str(), input_type.as_str()) {
        ("input", "submit" | "button" | "reset" | "image") => ElementKind::Button,
        ("input", "checkbox" | "radio") => ElementKind::Checkbox,
        ("input", "file") => ElementKind::FileField,
        ("input", "password") => ElementKind::PasswordField,
        ("input" | "textarea", _) => ElementKind::TextField,
        ("select", _) => ElementKind::Choice,
        ("button" | "summary", _) => ElementKind::Button,
        ("a", _) if role != "button" => ElementKind::Link,
        _ if raw.editable => ElementKind::TextField,
        _ if role == "button" => ElementKind::Button,
        _ if role == "link" => ElementKind::Link,
        _ => ElementKind::Other,
    };
    if matches!(kind, ElementKind::TextField | ElementKind::Choice) {
        if let Some(secret) = sensitive::secret_field(&autocomplete, &field_name, &label) {
            kind = secret;
        }
    }
    let submits = raw.form
        && match tag.as_str() {
            "input" => matches!(input_type.as_str(), "submit" | "image"),
            "button" => !matches!(input_type.as_str(), "button" | "reset"),
            _ => false,
        };
    Element {
        id: raw.id,
        kind,
        label,
        href: raw
            .href
            .filter(|h| !h.is_empty())
            .map(|h| text::line(&h, 2048)),
        input_type,
        autocomplete,
        field_name,
        submits,
        sends_to: raw
            .action
            .filter(|a| submits && !a.is_empty())
            .map(|a| text::line(&a, 2048)),
        download: raw.download,
    }
}

/// A string as a JavaScript literal that is safe anywhere, inside HTML too.
fn js_string(s: &str) -> String {
    let quoted = serde_json::Value::String(s.to_string()).to_string();
    let mut out = String::with_capacity(quoted.len());
    for c in quoted.chars() {
        match c {
            '<' | '>' | '&' | '\'' | '`' | '\u{2028}' | '\u{2029}' => {
                out.push_str(&format!("\\u{:04x}", u32::from(c)));
            }
            c => out.push(c),
        }
    }
    out
}

/// The script that performs a click, typing or scrolling; `None` for the steps the browser
/// does itself. Run it only after [`Policy::decide`](super::Policy::decide) allowed the step
/// or the person agreed. It returns `"ok"`, `"missing"` or `"refused"`, and checks again that
/// the target is not a password, card or file field.
pub fn script_for(action: &Action) -> Option<String> {
    let (id, typed) = match action {
        Action::Click { selector_id } => (*selector_id, None),
        Action::Type { selector_id, text } => (*selector_id, Some(js_string(text))),
        Action::Scroll { direction } => {
            let call = match direction {
                Direction::Up => "window.scrollBy(0, -0.8 * window.innerHeight)",
                Direction::Down => "window.scrollBy(0, 0.8 * window.innerHeight)",
                Direction::Top => "window.scrollTo(0, 0)",
                Direction::Bottom => "window.scrollTo(0, document.documentElement.scrollHeight)",
            };
            return Some(format!("(function () {{ {call}; return \"ok\"; }})()"));
        }
        _ => return None,
    };
    let act = match typed {
        None => "el.scrollIntoView({ block: \"center\" }); el.click(); return \"ok\";".to_string(),
        Some(value) => format!("var value = {value};\n{TYPE_BODY}"),
    };
    Some(format!(
        "(function () {{\n\
         var found = document.querySelectorAll('[data-os-assist-id=\"{id}\"]');\n\
         if (found.length !== 1) return \"missing\";\n\
         var el = found[0];\n\
         {GUARD}\n\
         {act}\n\
         }})()"
    ))
}

const GUARD: &str = r#"var kind = String(el.getAttribute("type") || "").toLowerCase();
var hints = [el.getAttribute("autocomplete"), el.getAttribute("name"), el.id].join(" ").toLowerCase();
if (kind === "password" || kind === "file" || /password|passwd|one-time-code|\bcc-|card.?number|cvv|cvc/.test(hints)) return "refused";"#;

const TYPE_BODY: &str = r#"if (el.disabled || el.readOnly) return "refused";
el.scrollIntoView({ block: "center" });
el.focus();
if (el.tagName === "INPUT" || el.tagName === "TEXTAREA") {
  if (["submit", "button", "reset", "image", "checkbox", "radio", "hidden"].indexOf(el.type) >= 0) return "refused";
  var proto = el.tagName === "INPUT" ? HTMLInputElement.prototype : HTMLTextAreaElement.prototype;
  Object.getOwnPropertyDescriptor(proto, "value").set.call(el, value);
} else if (el.tagName === "SELECT") {
  var wanted = value.trim().toLowerCase();
  var option = Array.prototype.find.call(el.options, function (o) {
    return o.value.toLowerCase() === wanted || o.text.trim().toLowerCase() === wanted;
  });
  if (!option) return "missing";
  el.value = option.value;
} else if (el.isContentEditable) {
  el.textContent = value;
} else {
  return "refused";
}
el.dispatchEvent(new Event("input", { bubbles: true }));
el.dispatchEvent(new Event("change", { bubbles: true }));
return "ok";"#;
