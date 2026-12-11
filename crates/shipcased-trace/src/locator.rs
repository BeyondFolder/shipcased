//! Turning Playwright's internal selectors into words a reader understands.
//!
//! The library trace records every locator in Playwright's internal selector form, e.g.
//! `internal:role=button[name="+ New invoice"i]` for `getByRole('button', { name: '+ New
//! invoice' })`. Only the last part of a chain (`a >> b >> c`) names what the user acts on.

/// What an action points at, as far as the selector says.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Target {
    /// The accessible name, label, text or placeholder, e.g. `+ New invoice`, or the CSS
    /// selector.
    pub name: Option<String>,
    /// The ARIA role from `getByRole`, e.g. `button`.
    pub role: Option<String>,
    /// How the target was found: by its label or placeholder (a form field), its text, a
    /// test id, or a CSS selector.
    pub by: By,
}

/// How a target was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum By {
    Role,
    Label,
    Placeholder,
    Text,
    AltText,
    Title,
    TestId,
    #[default]
    Css,
}

impl Target {
    /// Reads an internal selector such as `internal:label="Customer"s`.
    pub fn parse(selector: &str) -> Self {
        let last = split_chain(selector)
            .into_iter()
            .rev()
            .find(|part| !is_modifier(part))
            .unwrap_or_default();
        parse_part(&last)
    }

    /// The noun for this target, e.g. `the **+ New invoice** button`. `fallback_noun` is
    /// used when the selector carries no role: a label found for a `fill` is a "field", the
    /// same label found for a `check` is a "checkbox".
    pub fn describe(&self, fallback_noun: Option<&str>) -> String {
        let noun = self.role.as_deref().map(role_noun).or(match self.by {
            By::Label | By::Placeholder => fallback_noun.or(Some("field")),
            By::Role | By::Text | By::AltText | By::Title | By::TestId | By::Css => fallback_noun,
        });
        // A CSS selector is shown as code, where Markdown reads nothing as markup.
        let name = self.name.as_deref().map(|name| match self.by {
            By::Css if !name.contains('`') => format!("`{name}`"),
            _ => crate::escape_markdown(name),
        });
        match (name, noun) {
            (Some(name), Some(noun)) => format!("the **{name}** {noun}"),
            (Some(name), None) => format!("**{name}**"),
            (None, Some(noun)) => format!("the {noun}"),
            (None, None) => "the element".to_owned(),
        }
    }
}

/// The word a reader uses for an ARIA role.
pub(crate) fn role_noun(role: &str) -> &str {
    match role {
        "textbox" | "searchbox" | "spinbutton" => "field",
        "combobox" | "listbox" => "dropdown",
        "menuitem" => "menu item",
        "gridcell" | "cell" => "cell",
        "columnheader" => "column header",
        "tabpanel" => "panel",
        "alertdialog" => "dialog",
        "status" => "status message",
        other => other,
    }
}

/// Chain parts that narrow a match without naming it: `nth=0`, `visible=true`, …
fn is_modifier(part: &str) -> bool {
    [
        "nth=",
        "visible=",
        "internal:has",
        "internal:and",
        "internal:or",
        "internal:chain",
    ]
    .iter()
    .any(|prefix| part.starts_with(prefix))
}

/// Splits `a >> b` at the top level, leaving `>>` inside quotes or brackets alone.
fn split_chain(selector: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut depth = 0usize;
    let mut chars = selector.chars().peekable();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(_), '\\') => {
                current.push(c);
                if let Some(next) = chars.next() {
                    current.push(next);
                }
                continue;
            }
            (Some(q), _) if c == q => quote = None,
            (None, '"' | '\'') => quote = Some(c),
            (None, '[' | '(') => depth += 1,
            (None, ']' | ')') => depth = depth.saturating_sub(1),
            (None, '>') if depth == 0 && chars.peek() == Some(&'>') => {
                chars.next();
                parts.push(current.trim().to_owned());
                current.clear();
                continue;
            }
            _ => {}
        }
        current.push(c);
    }
    parts.push(current.trim().to_owned());
    parts.retain(|part| !part.is_empty());
    parts
}

fn parse_part(part: &str) -> Target {
    let Some((engine, body)) = part.split_once('=') else {
        return css(part);
    };
    match engine {
        "internal:role" => {
            let (role, attrs) = body.split_once('[').unwrap_or((body, ""));
            Target {
                name: attribute(attrs, "name"),
                role: Some(role.trim().to_owned()),
                by: By::Role,
            }
        }
        "internal:label" => by(By::Label, body),
        "internal:text" | "text" => by(By::Text, body),
        "internal:attr" => {
            let attrs = body.trim_start_matches('[');
            for (name, kind) in [
                ("placeholder", By::Placeholder),
                ("alt", By::AltText),
                ("title", By::Title),
            ] {
                if let Some(value) = attribute(attrs, name) {
                    return Target {
                        name: Some(value),
                        role: None,
                        by: kind,
                    };
                }
            }
            css(part)
        }
        "internal:testid" => Target {
            name: body
                .split_once('=')
                .and_then(|(_, value)| unquote(value.trim_end_matches(']'))),
            role: None,
            by: By::TestId,
        },
        _ => css(part),
    }
}

fn by(kind: By, body: &str) -> Target {
    Target {
        name: unquote(body),
        role: None,
        by: kind,
    }
}

fn css(selector: &str) -> Target {
    let selector = selector.strip_prefix("css=").unwrap_or(selector);
    Target {
        name: (!selector.is_empty()).then(|| selector.to_owned()),
        role: None,
        by: By::Css,
    }
}

/// `name="Save"i` inside `[...]` → `Save`.
fn attribute(attrs: &str, key: &str) -> Option<String> {
    let start = attrs.find(&format!("{key}="))? + key.len() + 1;
    let rest = &attrs[start..];
    let end = value_end(rest);
    unquote(&rest[..end])
}

/// Where a quoted string or a regex starting at `text` ends (just after its flags).
fn value_end(text: &str) -> usize {
    let mut chars = text.char_indices();
    let Some((_, open)) = chars.next() else {
        return 0;
    };
    if !matches!(open, '"' | '\'' | '/') {
        return text.find(']').unwrap_or(text.len());
    }
    let mut escaped = false;
    for (i, c) in chars {
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == open {
            let flags = text[i + 1..]
                .find(|c: char| !c.is_ascii_alphabetic())
                .unwrap_or(text.len() - i - 1);
            return i + 1 + flags;
        }
    }
    text.len()
}

/// `"Save"i` → `Save`, `/Orbit Labs/i` → `Orbit Labs`. Regex escapes are dropped so the
/// pattern reads as the text it matches.
fn unquote(value: &str) -> Option<String> {
    let value = value.trim();
    let value = value.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    let mut chars = value.chars();
    let open = chars.next()?;
    if !matches!(open, '"' | '\'' | '/') || !value.ends_with(open) || value.len() < 2 {
        return (!value.is_empty()).then(|| value.to_owned());
    }
    let inner = &value[1..value.len() - 1];
    let mut out = String::with_capacity(inner.len());
    let mut escaped = false;
    for c in inner.chars() {
        if escaped {
            out.push(c);
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if open == '/' && matches!(c, '^' | '$') {
            // Anchors don't read as text.
        } else {
            out.push(c);
        }
    }
    let out = out.trim().to_owned();
    (!out.is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn describe(selector: &str, fallback: Option<&str>) -> String {
        Target::parse(selector).describe(fallback)
    }

    #[test]
    fn roles_read_as_nouns() {
        assert_eq!(
            describe(r#"internal:role=button[name="+ New invoice"i]"#, None),
            "the **+ New invoice** button"
        );
        assert_eq!(describe("internal:role=dialog", None), "the dialog");
        assert_eq!(
            describe(r"internal:role=row[name=/Juniper Design Co\./]", None),
            "the **Juniper Design Co.** row"
        );
    }

    #[test]
    fn labels_take_the_noun_of_the_action() {
        assert_eq!(
            describe(r#"internal:label="Customer"s"#, None),
            "the **Customer** field"
        );
        assert_eq!(
            describe(r#"internal:label="Email me"i"#, Some("checkbox")),
            "the **Email me** checkbox"
        );
    }

    #[test]
    fn the_last_part_of_a_chain_names_the_target() {
        assert_eq!(
            describe(
                r#"internal:role=row[name="a >> b"i] >> internal:role=button[name="Pay"i] >> nth=0"#,
                None
            ),
            "the **Pay** button"
        );
    }

    #[test]
    fn other_engines() {
        assert_eq!(
            describe(r#"internal:attr=[placeholder="Search"i]"#, None),
            "the **Search** field"
        );
        assert_eq!(
            describe(r#"internal:testid=[data-testid="save"s]"#, None),
            "**save**"
        );
        assert_eq!(describe(r#"internal:text="Orbit"i"#, None), "**Orbit**");
        assert_eq!(describe("#save", None), "**`#save`**");
    }
}
