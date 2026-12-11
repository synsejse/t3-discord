//! Tiny `{placeholder}` template renderer for presence lines.
//!
//! Unknown placeholders render as empty strings; `{{` / `}}` escape braces.
//! After rendering, whitespace is collapsed and dangling separators left by
//! empty values (e.g. `"Working in "` or `" · "`) are trimmed.

/// Discord limits details/state/text fields to 128 characters.
pub const MAX_FIELD: usize = 128;

pub fn render(template: &str, lookup: impl Fn(&str) -> Option<String>) -> String {
    render_inner(template, lookup).0
}

/// Like [`render`], but `None` when any placeholder in the template has no
/// (or an empty) value. Used for optional frames that only make sense complete.
pub fn render_complete(template: &str, lookup: impl Fn(&str) -> Option<String>) -> Option<String> {
    let (out, complete) = render_inner(template, lookup);
    complete.then_some(out)
}

fn render_inner(template: &str, lookup: impl Fn(&str) -> Option<String>) -> (String, bool) {
    let mut complete = true;
    let mut out = String::with_capacity(template.len() + 16);
    let mut chars = template.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' if chars.peek() == Some(&'{') => {
                chars.next();
                out.push('{');
            }
            '}' if chars.peek() == Some(&'}') => {
                chars.next();
                out.push('}');
            }
            '{' => {
                let mut key = String::new();
                let mut closed = false;
                for k in chars.by_ref() {
                    if k == '}' {
                        closed = true;
                        break;
                    }
                    key.push(k);
                }
                if closed {
                    let value = lookup(key.trim()).unwrap_or_default();
                    complete &= !value.trim().is_empty();
                    out.push_str(&value);
                } else {
                    out.push('{');
                    out.push_str(&key);
                }
            }
            c => out.push(c),
        }
    }
    (tidy(&out), complete)
}

fn tidy(s: &str) -> String {
    let collapsed = s.split_whitespace().collect::<Vec<_>>().join(" ");
    const SEPS: &[char] = &['·', '•', '|', '-', '—', ':', ','];
    collapsed
        .trim_matches(|c: char| c.is_whitespace() || SEPS.contains(&c))
        .trim_end_matches(" in")
        .trim_end_matches(" on")
        .trim()
        .to_string()
}

/// Truncate to `max` characters, adding an ellipsis when cut.
pub fn clamp_len(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut t: String = s.chars().take(max.saturating_sub(1)).collect();
    t.push('…');
    t
}

/// Clamp to Discord's field rules: 2..=128 characters.
pub fn clamp_field(s: &str) -> String {
    let mut t = clamp_len(s, MAX_FIELD);
    while t.chars().count() < 2 {
        t.push(' ');
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(k: &str) -> Option<String> {
        match k {
            "project" => Some("t3-discord".into()),
            "status" => Some("Working".into()),
            "empty" => Some(String::new()),
            _ => None,
        }
    }

    #[test]
    fn renders() {
        assert_eq!(render("{status} in {project}", vars), "Working in t3-discord");
        assert_eq!(render("{status} in {empty}", vars), "Working");
        assert_eq!(render("{status} · {empty}", vars), "Working");
        assert_eq!(render("{{literal}} {project}", vars), "{literal} t3-discord");
        assert_eq!(render("{unknown}", vars), "");
        assert_eq!(render("open {brace", vars), "open {brace");
        assert_eq!(render_complete("{status} · {project}", vars).as_deref(), Some("Working · t3-discord"));
        assert_eq!(render_complete("{status} · {empty}", vars), None);
        assert_eq!(render_complete("{status} · {unknown}", vars), None);
    }

    #[test]
    fn clamps() {
        assert_eq!(clamp_field("a"), "a ");
        let long = "x".repeat(200);
        assert_eq!(clamp_field(&long).chars().count(), 128);
    }
}
