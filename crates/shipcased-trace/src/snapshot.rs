//! The DOM snapshots a trace records around each call (`frame-snapshot` events), read for
//! one thing: the element a call acted on, which Playwright marks with a
//! `__playwright_target__` attribute in the call's `before` (or `input`, `action`) snapshot.
//! Its tag, role, label and text name the element when the locator doesn't (a test id, a CSS
//! selector, a regex), so the guide can say "the **Skip anyway** button" for
//! `getByTestId('onboarding-skip-dialog-skip-anyway')`.
//!
//! A snapshot is a tree of nodes: a string is a text node, `["TAG", {attributes}, ...children]`
//! an element, and `[[n, i]]` a reference to node `i` (in post-order) of the snapshot `n`
//! places earlier in the same frame: a subtree that didn't change. The value of a field
//! (`__playwright_value_`) is never read: it may be a password.

use std::cell::OnceCell;
use std::collections::HashMap;

use serde_json::{Map, Value};

/// What a call's DOM snapshot says about the element it acted on. Never its value.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Element {
    /// The tag, lowercase: `button`, `input`, `div`, …
    pub tag: String,
    /// The `role` attribute.
    pub role: Option<String>,
    /// An `input`'s `type`.
    pub input_type: Option<String>,
    /// `aria-label`, the text of the element `aria-labelledby` names, or the `<label>` around
    /// the element or pointing at it.
    pub label: Option<String>,
    /// The element's text, whitespace collapsed, when it is at most 60 characters.
    pub text: Option<String>,
    pub placeholder: Option<String>,
    pub title: Option<String>,
    pub alt: Option<String>,
}

/// Longer text doesn't name an element: it is its content.
pub const MAX_TEXT: usize = 60;
/// How deep a tree is walked and how many references are followed in a row: a crafted trace
/// can't make the walk loop or overflow the stack.
const MAX_DEPTH: usize = 400;

/// The snapshots of one context's event file, by frame, in the order recorded.
#[derive(Default)]
pub(crate) struct Snapshots {
    frames: HashMap<String, Vec<Value>>,
    /// For each call, its snapshots: the frame and the index in it.
    by_call: HashMap<String, Vec<(String, usize)>>,
}

impl Snapshots {
    /// Keeps a `frame-snapshot` event's tree.
    pub(crate) fn add(&mut self, event: &mut Value) {
        let snapshot = &mut event["snapshot"];
        let (Some(frame), Some(call)) = (
            snapshot["frameId"].as_str().map(str::to_owned),
            snapshot["callId"].as_str().map(str::to_owned),
        ) else {
            return;
        };
        let trees = self.frames.entry(frame.clone()).or_default();
        trees.push(snapshot["html"].take());
        self.by_call
            .entry(call)
            .or_default()
            .push((frame, trees.len() - 1));
    }

    /// The element `call` acted on, from the first of its snapshots that marks it.
    pub(crate) fn target(&self, call: &str) -> Option<Element> {
        let mut trees: HashMap<&str, Trees> = HashMap::new();
        for (frame, at) in self.by_call.get(call)? {
            let trees = trees
                .entry(frame)
                .or_insert_with(|| Trees::new(&self.frames[frame]));
            if let Some(element) = trees.target(*at) {
                return Some(element);
            }
        }
        None
    }
}

/// A frame's snapshots, with each one's nodes in post-order listed on first use (what a
/// reference counts in).
struct Trees<'a> {
    trees: &'a [Value],
    nodes: Vec<OnceCell<Vec<&'a Value>>>,
}

/// A node with the snapshot it belongs to, so that the references inside it resolve.
type Node<'a> = (&'a Value, usize);

impl<'a> Trees<'a> {
    fn new(trees: &'a [Value]) -> Self {
        Self {
            trees,
            nodes: trees.iter().map(|_| OnceCell::new()).collect(),
        }
    }

    fn nodes(&self, at: usize) -> &[&'a Value] {
        self.nodes[at].get_or_init(|| {
            let mut out = Vec::new();
            post_order(&self.trees[at], 0, &mut out);
            out
        })
    }

    /// Follows references until a text or element node.
    fn resolve(&self, mut node: Node<'a>) -> Option<Node<'a>> {
        for _ in 0..MAX_DEPTH {
            let Some((back, index)) = reference(node.0) else {
                return Some(node);
            };
            let at = node.1.checked_sub(back)?;
            node = (*self.nodes(at).get(index)?, at);
        }
        None
    }

    /// The marked element of snapshot `at`.
    fn target(&self, at: usize) -> Option<Element> {
        let root = (&self.trees[at], at);
        let (node, label) = self.find(root, &|attrs| attrs.contains_key(TARGET))?;
        let attrs = attributes(node.0)?;
        let text_of = |node: Node<'a>| clean(&self.text(node), MAX_TEXT);
        let attr = |name: &str| {
            attrs
                .get(name)
                .and_then(Value::as_str)
                .and_then(|value| clean(value, MAX_TEXT))
        };
        let by_id = |id: &str| {
            self.find(root, &|attrs| {
                attrs.get("id").and_then(Value::as_str) == Some(id)
            })
            .and_then(|(node, _)| text_of(node))
        };
        let id = attrs.get("id").and_then(Value::as_str);
        let label = attr("aria-label")
            .or_else(|| {
                let ids = attrs.get("aria-labelledby")?.as_str()?;
                let text: Vec<String> = ids.split_whitespace().filter_map(by_id).collect();
                clean(&text.join(" "), MAX_TEXT)
            })
            .or_else(|| label.and_then(text_of))
            .or_else(|| {
                let id = id.filter(|id| !id.is_empty())?;
                let (node, _) = self.find(root, &|attrs| {
                    attrs.get("for").and_then(Value::as_str) == Some(id)
                })?;
                text_of(node)
            });
        Some(Element {
            tag: tag(node.0)?.to_ascii_lowercase(),
            role: attr("role"),
            input_type: attr("type").map(|kind| kind.to_ascii_lowercase()),
            label,
            text: text_of(node),
            placeholder: attr("placeholder"),
            title: attr("title"),
            alt: attr("alt"),
        })
    }

    /// The first element, in document order, whose attributes match, with the `<label>`
    /// around it if any.
    fn find(
        &self,
        root: Node<'a>,
        matches: &dyn Fn(&Map<String, Value>) -> bool,
    ) -> Option<(Node<'a>, Option<Node<'a>>)> {
        // (node, depth, the closest <label> around it)
        let mut stack: Vec<(Node<'a>, usize, Option<Node<'a>>)> = vec![(root, 0, None)];
        while let Some((node, depth, label)) = stack.pop() {
            let Some(node) = self.resolve(node) else {
                continue;
            };
            let Some(name) = tag(node.0) else { continue };
            let attrs = attributes(node.0);
            if attrs.is_some_and(matches) {
                return Some((node, label));
            }
            if depth >= MAX_DEPTH {
                continue;
            }
            let label = if name.eq_ignore_ascii_case("label") {
                Some(node)
            } else {
                label
            };
            for child in children(node.0).iter().rev() {
                stack.push(((child, node.1), depth + 1, label));
            }
        }
        None
    }

    /// A node's text: its text nodes, with a space between elements (a block's text runs into
    /// the next block's otherwise). Stops once there is more than enough.
    fn text(&self, node: Node<'a>) -> String {
        let mut out = String::new();
        let mut stack: Vec<(Node<'a>, usize)> = vec![(node, 0)];
        while let Some((node, depth)) = stack.pop() {
            if out.len() > 4 * MAX_TEXT {
                break;
            }
            let Some(node) = self.resolve(node) else {
                continue;
            };
            match node.0 {
                Value::String(text) => out.push_str(text),
                _ => {
                    let Some(name) = tag(node.0) else { continue };
                    if depth >= MAX_DEPTH
                        || ["STYLE", "SCRIPT", "NOSCRIPT", "TEMPLATE"]
                            .iter()
                            .any(|skip| name.eq_ignore_ascii_case(skip))
                    {
                        continue;
                    }
                    out.push(' ');
                    for child in children(node.0).iter().rev() {
                        stack.push(((child, node.1), depth + 1));
                    }
                }
            }
        }
        out
    }
}

const TARGET: &str = "__playwright_target__";

fn post_order<'a>(node: &'a Value, depth: usize, out: &mut Vec<&'a Value>) {
    match node {
        Value::String(_) => out.push(node),
        _ if tag(node).is_some() => {
            if depth < MAX_DEPTH {
                for child in children(node) {
                    post_order(child, depth + 1, out);
                }
            }
            out.push(node);
        }
        _ => {}
    }
}

/// `[[back, index]]`: node `index` of the snapshot `back` places earlier.
fn reference(node: &Value) -> Option<(usize, usize)> {
    let pair = node.as_array()?.first()?.as_array()?;
    Some((
        usize::try_from(pair.first()?.as_u64()?).ok()?,
        usize::try_from(pair.get(1)?.as_u64()?).ok()?,
    ))
}

fn tag(node: &Value) -> Option<&str> {
    node.as_array()?.first()?.as_str()
}

fn attributes(node: &Value) -> Option<&Map<String, Value>> {
    node.as_array()?.get(1)?.as_object()
}

fn children(node: &Value) -> &[Value] {
    let Some(items) = node.as_array() else {
        return &[];
    };
    let skip = if items.get(1).is_some_and(Value::is_object) {
        2
    } else {
        1
    };
    items.get(skip..).unwrap_or(&[])
}

/// Whitespace collapsed and zero-width characters dropped; `None` when empty or longer than
/// `max` characters.
pub(crate) fn clean(text: &str, max: usize) -> Option<String> {
    let text: String = text
        .chars()
        .filter(|c| !matches!(c, '\u{200b}'..='\u{200d}' | '\u{2060}' | '\u{feff}'))
        .collect();
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    (!text.is_empty() && text.chars().count() <= max).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn snapshots(trees: &[(&str, Value)]) -> Snapshots {
        let mut snapshots = Snapshots::default();
        for (call, html) in trees {
            snapshots.add(&mut json!({
                "type": "frame-snapshot",
                "snapshot": { "callId": call, "frameId": "frame@1", "html": html }
            }));
        }
        snapshots
    }

    #[test]
    fn the_marked_element_gives_its_tag_label_and_text() {
        let snapshots = snapshots(&[(
            "call@1",
            json!(["HTML", {}, ["BODY", {},
                ["BUTTON", {"type": "button", "data-testid": "skip-anyway", "__playwright_target__": "call@1"},
                    ["SPAN", {}, "Skip"], ["SPAN", {}, "any\u{200b}way"]],
                ["BUTTON", {}, "Other"]]]),
        )]);
        let element = snapshots.target("call@1").unwrap();
        assert_eq!(element.tag, "button");
        assert_eq!(element.text.as_deref(), Some("Skip anyway"));
        assert_eq!(element.input_type.as_deref(), Some("button"));
        assert_eq!(snapshots.target("call@2"), None);
    }

    #[test]
    fn references_to_earlier_snapshots_are_followed() {
        // Post-order nodes of the first tree: 0 "Create", 1 SPAN, 2 BUTTON, 3 BODY.
        let snapshots = snapshots(&[
            (
                "call@1",
                json!(["BODY", {}, ["BUTTON", {}, ["SPAN", {}, "Create"]]]),
            ),
            (
                "call@2",
                json!(["BODY", {}, ["BUTTON", {"__playwright_target__": ""}, [[1, 1]]]]),
            ),
        ]);
        let element = snapshots.target("call@2").unwrap();
        assert_eq!(element.text.as_deref(), Some("Create"));
    }

    #[test]
    fn a_field_is_named_by_its_label_and_never_by_its_value() {
        let snapshots = snapshots(&[(
            "call@1",
            json!(["BODY", {},
                ["LABEL", {"for": "e"}, "Email address"],
                ["INPUT", {"id": "e", "__playwright_value_": "hunter2", "type": "Password", "__playwright_target__": ""}],
                ["SPAN", {"id": "l"}, "Amount"],
                ["LABEL", {}, "Note", ["INPUT", {}]]]),
        )]);
        let element = snapshots.target("call@1").unwrap();
        assert_eq!(element.label.as_deref(), Some("Email address"));
        assert_eq!(element.input_type.as_deref(), Some("password"));
        assert_eq!(element.text, None);
        assert!(!format!("{element:?}").contains("hunter2"));
    }

    #[test]
    fn a_reference_cycle_ends() {
        let snapshots = snapshots(&[(
            "call@1",
            json!(["BODY", {"__playwright_target__": ""}, [[0, 0]]]),
        )]);
        assert_eq!(snapshots.target("call@1").unwrap().text, None);
    }
}
