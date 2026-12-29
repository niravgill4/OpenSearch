/// The longest prefix of `s` that fits in `max` bytes without splitting a character.
pub(crate) fn truncate(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// Untrusted text made safe to store and print: no control characters, at most `max` bytes.
pub(crate) fn clean(s: &str, max: usize) -> String {
    let printable: String = truncate(s, max)
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    printable.trim().to_string()
}

/// Runs of whitespace become one space, at most `max_chars` characters.
pub(crate) fn squash(s: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for word in s.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.extend(word.chars().take(max_chars));
        if out.len() >= max_chars * 4 {
            break;
        }
    }
    out.chars().take(max_chars).collect()
}
