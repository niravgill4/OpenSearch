use opensearch_index::Analyzer;

/// Structured representation of a Google-style search query.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedQuery {
    pub terms: Vec<String>,
    pub or_groups: Vec<Vec<String>>,
    pub phrases: Vec<Vec<String>>,
    pub excluded: Vec<String>,
    pub site: Option<String>,
    pub filetype: Option<String>,
    pub after_unix: Option<u64>,
    pub before_unix: Option<u64>,
}

impl ParsedQuery {
    /// Parses a raw query string supporting `"phrases"`, `OR`, `-exclude`, `site:`, `filetype:`,
    /// `after:`, and `before:`.
    pub fn parse(raw: &str) -> Self {
        let mut q = Self::default();
        let mut rest = raw.trim();

        // Extract quoted phrases first.
        let mut unquoted = String::new();
        while let Some(start) = rest.find('"') {
            unquoted.push_str(&rest[..start]);
            unquoted.push(' ');
            let after_start = &rest[start + 1..];
            if let Some(end) = after_start.find('"') {
                let phrase_tokens = Analyzer::tokenize_terms(&after_start[..end]);
                if !phrase_tokens.is_empty() {
                    for t in &phrase_tokens {
                        if !q.terms.contains(t) {
                            q.terms.push(t.clone());
                        }
                    }
                    q.phrases.push(phrase_tokens);
                }
                rest = &after_start[end + 1..];
            } else {
                unquoted.push_str(after_start);
                rest = "";
                break;
            }
        }
        unquoted.push_str(rest);

        let parts: Vec<&str> = unquoted.split_whitespace().collect();
        let mut i = 0;
        while i < parts.len() {
            let token = parts[i];

            if let Some(domain) = token.strip_prefix("site:") {
                if !domain.is_empty() {
                    q.site = Some(domain.to_lowercase());
                }
                i += 1;
                continue;
            }
            if let Some(ft) = token.strip_prefix("filetype:") {
                if !ft.is_empty() {
                    q.filetype = Some(ft.to_lowercase());
                }
                i += 1;
                continue;
            }
            if let Some(date_str) = token.strip_prefix("after:") {
                if let Some(ts) = parse_date_or_unix(date_str) {
                    q.after_unix = Some(ts);
                }
                i += 1;
                continue;
            }
            if let Some(date_str) = token.strip_prefix("before:") {
                if let Some(ts) = parse_date_or_unix(date_str) {
                    q.before_unix = Some(ts);
                }
                i += 1;
                continue;
            }
            if let Some(neg) = token.strip_prefix('-') {
                for t in Analyzer::tokenize_terms(neg) {
                    q.excluded.push(t);
                }
                i += 1;
                continue;
            }

            // Handle `A OR B`
            if i + 2 < parts.len() && parts[i + 1] == "OR" {
                let mut group = Vec::new();
                group.extend(Analyzer::tokenize_terms(parts[i]));
                group.extend(Analyzer::tokenize_terms(parts[i + 2]));
                if !group.is_empty() {
                    q.or_groups.push(group);
                }
                i += 3;
                continue;
            }

            for t in Analyzer::tokenize_terms(token) {
                if !q.terms.contains(&t) {
                    q.terms.push(t);
                }
            }
            i += 1;
        }

        q
    }
}

fn parse_date_or_unix(s: &str) -> Option<u64> {
    if let Ok(ts) = s.parse::<u64>() {
        return Some(ts);
    }
    // Simple YYYY-MM-DD to approximate Unix timestamp (days since 1970-01-01 * 86400)
    let parts: Vec<&str> = s.split('-').collect();
    if parts.len() == 3 {
        let y: i64 = parts[0].parse().ok()?;
        let m: i64 = parts[1].parse().ok()?;
        let d: i64 = parts[2].parse().ok()?;
        if !(1..=12).contains(&m) || !(1..=31).contains(&d) || y < 1970 {
            return None;
        }
        let days = days_from_civil(y, m, d);
        return u64::try_from(days * 86400).ok();
    }
    None
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = y - if m <= 2 { 1 } else { 0 };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}
