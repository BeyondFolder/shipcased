//! Turning Playwright's internal selectors into words a reader understands.
//!
//! The library trace records every locator in Playwright's internal selector form, e.g.
//! `internal:role=button[name="+ New invoice"i]` for `getByRole('button', { name: '+ New
//! invoice' })`. Only the last part of a chain (`a >> b >> c`) names what the user acts on.
//! When it doesn't name it (a test id, a CSS selector, a regex), the element recorded in the
//! trace's DOM snapshot does ([`Element`]).

use crate::Element;

/// What an action points at, as far as the selector says.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Target {
    /// The accessible name, label, text or placeholder, e.g. `+ New invoice`, the test id, or
    /// the CSS selector. A regex reads as the text it matches, with `…` for what it leaves
    /// open: `/^Welcome to .+ space$/` → `Welcome to … space`.
    pub name: Option<String>,
    /// The ARIA role from `getByRole`, e.g. `button`.
    pub role: Option<String>,
    /// How the target was found: by its label or placeholder (a form field), its text, a
    /// test id, or a CSS selector.
    pub by: By,
    /// True when `name` comes from a regex that matches more than one text.
    pub pattern: bool,
    /// Text filters on the target (`filter({ hasText })`): `(true, "Paid")` for has-text,
    /// `(false, …)` for has-not-text.
    pub filters: Vec<(bool, String)>,
    /// The closest named part before it in a chain, which says where the target is:
    /// `getByRole('row', { name: 'Ana' }).getByRole('button')` → the **Ana** row.
    pub within: Option<Box<Target>>,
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
        let parts = split_chain(selector);
        let last = parts.iter().rposition(|part| !is_modifier(part));
        let mut target = last.map_or_else(Target::default, |i| parse_part(&parts[i]));
        target.within = last
            .and_then(|last| {
                parts[..last]
                    .iter()
                    .rev()
                    .filter(|part| !is_modifier(part))
                    .map(|part| parse_part(part))
                    .find(|part| part.name.is_some() && !matches!(part.by, By::Css | By::TestId))
            })
            .map(Box::new);
        for part in &parts[last.map_or(0, |i| i + 1)..] {
            for (prefix, has) in [
                ("internal:has-text=", true),
                ("internal:has-not-text=", false),
            ] {
                if let Some((text, _)) = part.strip_prefix(prefix).and_then(unquote) {
                    target.filters.push((has, text));
                }
            }
        }
        target
    }

    /// The noun for this target, e.g. `the **+ New invoice** button`. `fallback_noun` is
    /// used when the selector carries no role: a label found for a `fill` is a "field", the
    /// same label found for a `check` is a "checkbox".
    pub fn describe(&self, fallback_noun: Option<&str>) -> String {
        Naming::of(self, None, fallback_noun, Use::Act).phrase(false)
    }
}

/// What a sentence calls a target: its name (Markdown, escaped) and noun.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Naming {
    pub name: Option<String>,
    pub noun: Option<String>,
    /// Where a target with no name of its own is: `the **Ana** row`.
    pub within: Option<String>,
}

/// What a target is named for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Use {
    /// A step that acts on it.
    Act,
    /// A step that types into it: it is a field, whatever its role.
    Type,
    /// A check of its text or value: its text is what is checked, not its name.
    CheckText,
}

impl Naming {
    /// Names a target from its selector, and from the element the trace's DOM snapshot
    /// recorded when the selector doesn't name it (a test id, a CSS selector, a regex, a role
    /// without a name). `action_noun` is the action's word for a field it finds by label:
    /// "field", "checkbox", "dropdown".
    pub(crate) fn of(
        target: &Target,
        element: Option<&Element>,
        action_noun: Option<&str>,
        purpose: Use,
    ) -> Self {
        let test_id = (target.by == By::TestId)
            .then(|| target.name.as_deref().map(test_id_words))
            .flatten();
        // The selector's own name, unless it is a test id, CSS, or a regex left open.
        let selector_name = target
            .name
            .as_deref()
            .filter(|_| !target.pattern && !matches!(target.by, By::TestId | By::Css));
        let name = selector_name
            .map(str::to_owned)
            .or_else(|| element.and_then(|element| element_name(element, purpose)))
            .or_else(|| {
                target
                    .name
                    .clone()
                    .filter(|_| target.pattern && !matches!(target.by, By::TestId | By::Css))
            })
            .or_else(|| test_id.as_ref().and_then(|(words, _)| words.clone()))
            // "Email address *": the asterisk marks a required field; it isn't said.
            .map(|name| crate::url::clean_in_text(name.trim().trim_end_matches('*').trim_end()))
            .filter(|name| !name.is_empty())
            .and_then(|name| crate::url::without_ids(&name));
        let noun = match (purpose, &target.role) {
            (Use::Type, _) => Some("field".to_owned()),
            (_, Some(role)) => Some(role_noun(role).to_owned()),
            _ => match target.by {
                By::Label | By::Placeholder => Some(
                    action_noun
                        .or_else(|| element.and_then(element_noun))
                        .unwrap_or("field")
                        .to_owned(),
                ),
                _ => action_noun
                    .filter(|_| matches!(target.by, By::Css | By::TestId) && element.is_none())
                    .map(str::to_owned)
                    .or_else(|| element.and_then(element_noun).map(str::to_owned))
                    .or_else(|| action_noun.map(str::to_owned))
                    .or_else(|| test_id.and_then(|(_, noun)| noun).map(str::to_owned)),
            },
        };
        let within = target
            .within
            .as_deref()
            .filter(|_| name.is_none())
            .map(|within| Naming::of(within, None, None, Use::Act).phrase(false));
        Naming {
            name: name.map(|name| crate::escape_markdown(&name)),
            noun,
            within,
        }
    }

    /// `the **Save** button`, `**Notes**`, `the button`; `the highlighted button` when the
    /// target has no name and the picture marks it.
    pub(crate) fn phrase(&self, marked: bool) -> String {
        let marked = if marked { "highlighted " } else { "" };
        match (&self.name, &self.noun) {
            (Some(name), Some(noun)) => format!("the **{name}** {noun}"),
            (Some(name), None) => format!("**{name}**"),
            (None, noun) => {
                let noun = noun.as_deref().unwrap_or("element");
                match &self.within {
                    Some(within) => format!("the {noun} in {within}"),
                    None => format!("the {marked}{noun}"),
                }
            }
        }
    }
}

/// The name an element shows: its label, its text when its text names it (a button's, a
/// link's, a tab's; not a row's or a cell's, which is its content), its placeholder, title or
/// alt text.
fn element_name(element: &Element, purpose: Use) -> Option<String> {
    const NAMED_BY_TEXT: [&str; 13] = [
        "button",
        "link",
        "tab",
        "menuitem",
        "menuitemcheckbox",
        "menuitemradio",
        "option",
        "heading",
        "treeitem",
        "checkbox",
        "radio",
        "switch",
        "label",
    ];
    let role = element.role.as_deref().or(match element.tag.as_str() {
        "button" | "summary" => Some("button"),
        "a" => Some("link"),
        "option" => Some("option"),
        "label" => Some("label"),
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => Some("heading"),
        _ => None,
    });
    let by_text =
        purpose != Use::CheckText && role.is_some_and(|role| NAMED_BY_TEXT.contains(&role));
    element
        .label
        .clone()
        .or_else(|| {
            element
                .text
                .as_deref()
                .filter(|_| by_text)
                .and_then(without_key_hint)
        })
        .or_else(|| element.placeholder.clone())
        .or_else(|| element.title.clone().filter(|_| purpose != Use::CheckText))
        .or_else(|| element.alt.clone())
}

/// A button's text without the keyboard shortcut it shows: "Create Ctrl ⏎" → "Create".
fn without_key_hint(text: &str) -> Option<String> {
    const KEYS: [&str; 12] = [
        "ctrl", "cmd", "alt", "shift", "enter", "⏎", "↵", "⌘", "⌥", "⇧", "⌃", "esc",
    ];
    let mut words: Vec<&str> = text.split_whitespace().collect();
    while words.len() > 1
        && words.last().is_some_and(|word| {
            word.split('+')
                .all(|key| KEYS.contains(&key.to_lowercase().as_str()))
        })
    {
        words.pop();
    }
    (!words.is_empty()).then(|| words.join(" "))
}

/// The noun for an element, from its role or tag.
fn element_noun(element: &Element) -> Option<&'static str> {
    if let Some(role) = element.role.as_deref() {
        return KNOWN_ROLES
            .iter()
            .find(|known| **known == role)
            .map(|role| role_noun(role));
    }
    Some(match element.tag.as_str() {
        "button" | "summary" => "button",
        "a" => "link",
        "select" => "dropdown",
        "textarea" => "field",
        "input" => match element.input_type.as_deref() {
            Some("checkbox") => "checkbox",
            Some("radio") => "option",
            Some("file") => "file picker",
            Some("submit" | "button" | "reset" | "image") => "button",
            Some("range") => "slider",
            _ => "field",
        },
        "img" => "image",
        "svg" => "icon",
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => "heading",
        "option" => "option",
        _ => return None,
    })
}

const KNOWN_ROLES: [&str; 32] = [
    "button",
    "link",
    "tab",
    "menuitem",
    "menuitemcheckbox",
    "menuitemradio",
    "option",
    "heading",
    "checkbox",
    "radio",
    "switch",
    "textbox",
    "searchbox",
    "spinbutton",
    "combobox",
    "listbox",
    "row",
    "cell",
    "gridcell",
    "columnheader",
    "dialog",
    "alertdialog",
    "menu",
    "tabpanel",
    "slider",
    "status",
    "alert",
    "img",
    "list",
    "listitem",
    "table",
    "treeitem",
];

/// A test id as words, and the noun it ends with: `photo-upload-dialog-button` →
/// ("photo upload dialog", "button"); `row` → (none, "row"); `account-balance` →
/// ("account balance", none).
fn test_id_words(id: &str) -> (Option<String>, Option<&'static str>) {
    let mut words: Vec<String> = Vec::new();
    let mut word = String::new();
    let mut previous_lower = false;
    for c in id.chars() {
        if (!c.is_alphanumeric() || (c.is_uppercase() && previous_lower)) && !word.is_empty() {
            words.push(std::mem::take(&mut word));
        }
        previous_lower = c.is_lowercase();
        if c.is_alphanumeric() {
            word.extend(c.to_lowercase());
        }
    }
    if !word.is_empty() {
        words.push(word);
    }
    const NOUNS: [(&str, &str); 16] = [
        ("button", "button"),
        ("btn", "button"),
        ("link", "link"),
        ("tab", "tab"),
        ("input", "field"),
        ("field", "field"),
        ("select", "dropdown"),
        ("dropdown", "dropdown"),
        ("checkbox", "checkbox"),
        ("row", "row"),
        ("cell", "cell"),
        ("table", "table"),
        ("dialog", "dialog"),
        ("modal", "dialog"),
        ("menu", "menu"),
        ("option", "option"),
    ];
    let noun = words.last().and_then(|last| {
        NOUNS
            .iter()
            .find(|(word, _)| word == last)
            .map(|(_, noun)| *noun)
    });
    if noun.is_some() {
        words.pop();
    }
    ((!words.is_empty()).then(|| words.join(" ")), noun)
}

/// The word a reader uses for an ARIA role.
pub(crate) fn role_noun(role: &str) -> &str {
    match role {
        "textbox" | "searchbox" | "spinbutton" => "field",
        "combobox" | "listbox" => "dropdown",
        "menuitem" | "menuitemcheckbox" | "menuitemradio" => "menu item",
        "gridcell" | "cell" => "cell",
        "columnheader" => "column header",
        "tabpanel" => "panel",
        "alertdialog" => "dialog",
        "status" => "status message",
        "img" => "image",
        "listitem" => "item",
        "treeitem" => "item",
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
            let (name, pattern) = attribute(attrs, "name").unzip();
            Target {
                name,
                role: Some(role.trim().to_owned()),
                by: By::Role,
                pattern: pattern.unwrap_or(false),
                ..Target::default()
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
                if let Some((value, pattern)) = attribute(attrs, name) {
                    return Target {
                        name: Some(value),
                        by: kind,
                        pattern,
                        ..Target::default()
                    };
                }
            }
            css(part)
        }
        "internal:testid" => Target {
            name: body
                .split_once('=')
                .and_then(|(_, value)| unquote(value.trim_end_matches(']')))
                .map(|(name, _)| name),
            by: By::TestId,
            ..Target::default()
        },
        _ => css(part),
    }
}

fn by(kind: By, body: &str) -> Target {
    let (name, pattern) = unquote(body).unzip();
    Target {
        name,
        by: kind,
        pattern: pattern.unwrap_or(false),
        ..Target::default()
    }
}

fn css(selector: &str) -> Target {
    let selector = selector.strip_prefix("css=").unwrap_or(selector);
    Target {
        name: (!selector.is_empty()).then(|| selector.to_owned()),
        by: By::Css,
        ..Target::default()
    }
}

/// `name="Save"i` inside `[...]` → `Save`, and whether it was a regex left open.
fn attribute(attrs: &str, key: &str) -> Option<(String, bool)> {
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

/// `"Save"i` → `Save`, `/Orbit Labs/i` → `Orbit Labs`, with whether the value is a regex
/// that matches more than one text: `/^Welcome to .+ space$/` → (`Welcome to … space`, true).
fn unquote(value: &str) -> Option<(String, bool)> {
    let value = value.trim();
    let value = value.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    let mut chars = value.chars();
    let open = chars.next()?;
    if !matches!(open, '"' | '\'' | '/') || !value.ends_with(open) || value.len() < 2 {
        return (!value.is_empty()).then(|| (value.to_owned(), false));
    }
    let inner = &value[1..value.len() - 1];
    if open == '/' {
        return regex_text(inner);
    }
    let mut out = String::with_capacity(inner.len());
    let mut escaped = false;
    for c in inner.chars() {
        if escaped {
            out.push(c);
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else {
            out.push(c);
        }
    }
    let out = out.trim().to_owned();
    (!out.is_empty()).then_some((out, false))
}

/// A regex as the text it matches: escapes and anchors dropped, and `…` for each part that
/// matches more than one text (`.+`, a group with alternatives, a character class, an
/// optional character). `None` when nothing literal is left.
fn regex_text(pattern: &str) -> Option<(String, bool)> {
    let mut out = String::with_capacity(pattern.len());
    let mut open = false;
    let mut chars = pattern.chars().peekable();
    let mut gap = |out: &mut String| {
        open = true;
        if !out.ends_with('…') {
            out.push('…');
        }
    };
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some(next) if next.is_ascii_alphanumeric() => gap(&mut out),
                Some(next) => out.push(next),
                None => {}
            },
            '^' | '$' => {}
            '(' | '[' => {
                let close = if c == '(' { ')' } else { ']' };
                let mut depth = 1;
                let mut escaped = false;
                for inner in chars.by_ref() {
                    if escaped {
                        escaped = false;
                    } else if inner == '\\' {
                        escaped = true;
                    } else if inner == c {
                        depth += 1;
                    } else if inner == close {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                }
                gap(&mut out);
            }
            '.' | '|' => gap(&mut out),
            '*' | '+' | '?' => {
                // `s?` or `x*`: the character before may be missing.
                if c != '+' && !out.ends_with('…') {
                    out.pop();
                }
                gap(&mut out);
            }
            '{' => {
                for inner in chars.by_ref() {
                    if inner == '}' {
                        break;
                    }
                }
                gap(&mut out);
            }
            _ => out.push(c),
        }
    }
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let out = out.trim_matches('…').trim().to_owned();
    (!out.is_empty() && out != "…").then(|| {
        let leading = pattern.starts_with(".*") || pattern.starts_with(".+");
        (if leading { format!("…{out}") } else { out }, open)
    })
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
        // A CSS selector is code, never shown: the element recorded names it, or the
        // picture does.
        assert_eq!(describe("#save", None), "the element");
        assert_eq!(
            describe(
                r#"internal:testid=[data-testid="photo-upload-dialog-button"s]"#,
                None
            ),
            "the **photo upload dialog** button"
        );
    }

    #[test]
    fn regexes_read_as_the_text_they_match() {
        for (pattern, text, open) in [
            ("/^Save(,|$)/", "Save", true),
            ("/Welcome to .+ space/i", "Welcome to … space", true),
            (r"/Juniper Design Co\./", "Juniper Design Co.", false),
            ("/colou?r/", "colo…r", true),
            ("/.*/", "", true),
        ] {
            let found = unquote(pattern);
            if text.is_empty() {
                assert_eq!(found, None, "{pattern}");
            } else {
                assert_eq!(found, Some((text.to_owned(), open)), "{pattern}");
            }
        }
        assert_eq!(
            describe(r#"internal:role=heading[name=/Welcome to .+ space/]"#, None),
            "the **Welcome to … space** heading"
        );
    }

    #[test]
    fn a_required_marker_is_not_part_of_the_name() {
        assert_eq!(
            describe(r#"internal:role=textbox[name="Email address *"i]"#, None),
            "the **Email address** field"
        );
    }

    #[test]
    fn has_text_filters_are_kept() {
        let target = Target::parse(
            r#"internal:testid=[data-testid="row"s] >> internal:has-text="Paid"i >> internal:has-not-text="Draft"i"#,
        );
        assert_eq!(
            target.filters,
            [(true, "Paid".to_owned()), (false, "Draft".to_owned())]
        );
    }
}
