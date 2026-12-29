//! Turning selectors from untrusted lists into a style sheet that can only hide elements.

const MAX_SELECTOR: usize = 1_000;
const MAX_STYLESHEET: usize = 2 * 1024 * 1024;

pub(super) fn hide_rules(mut selectors: Vec<String>) -> String {
    selectors.sort_unstable();
    let mut css = String::new();
    for selector in selectors.iter().filter(|s| is_contained(s)) {
        if css.len() >= MAX_STYLESHEET {
            break;
        }
        // One rule each, so that a selector the engine dislikes loses only itself.
        css.push_str(selector);
        css.push_str("{display:none!important}\n");
    }
    css
}

/// True when the selector cannot escape its own rule: no braces or at-rules, and every
/// quote and bracket is closed.
fn is_contained(selector: &str) -> bool {
    if selector.len() > MAX_SELECTOR
        || selector.starts_with('@')
        || selector.contains(['{', '}', '<'])
        || selector.contains("/*")
        || selector.chars().any(char::is_control)
    {
        return false;
    }
    let mut open = Vec::new();
    let mut quote = None;
    let mut chars = selector.chars();
    while let Some(c) = chars.next() {
        match (c, quote) {
            ('\\', _) => {
                if chars.next().is_none() {
                    return false;
                }
            }
            (_, Some(q)) if c == q => quote = None,
            (_, Some(_)) => {}
            ('"' | '\'', None) => quote = Some(c),
            ('(', None) => open.push(')'),
            ('[', None) => open.push(']'),
            (')' | ']', None) if open.pop() != Some(c) => return false,
            _ => {}
        }
    }
    open.is_empty() && quote.is_none()
}
