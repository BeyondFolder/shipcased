//! The model that writes the text: assertrust-judge's client ([`ModelJudge`]), asked through
//! its `Ask` trait, the seam tests fill with a canned answer.

use std::env;

use assertrust_judge::ModelJudge;

/// The model used when none is named: assertrust's default judge model.
pub const DEFAULT_MODEL: &str = "claude-sonnet-5-5";

/// The model `spec` names (`provider/model`), with its key from the environment. Fails when
/// the key isn't there, before anything is read: the guide and release note are the model's
/// job, and `--no-model` is the way to go without one.
pub fn connect(spec: &str) -> Result<ModelJudge, String> {
    if let Some(name) = key_variable(spec) {
        let key = env::var(name).unwrap_or_default();
        if key.trim().is_empty() {
            return Err(format!(
                "{name} isn't set. shipcased has a model write the guide and the release note \
                 from the recording and the code changes, with your key: set {name}, or pass \
                 --no-model for the plain text built from the trace alone."
            ));
        }
        if key.trim() != key {
            return Err(format!(
                "{name} has a space or a line break around the key: remove it."
            ));
        }
    }
    ModelJudge::connect(spec, None)
}

/// The variable holding the key for `spec`'s provider. `None` for Ollama, which needs none,
/// and for a provider assertrust doesn't know, which it then names.
pub(crate) fn key_variable(spec: &str) -> Option<&'static str> {
    let provider = match spec.split_once('/') {
        Some((provider, _)) => provider,
        None if spec.starts_with("claude-") => "anthropic",
        None => return None,
    };
    match provider {
        "anthropic" => Some("ANTHROPIC_API_KEY"),
        "openai" => Some("OPENAI_API_KEY"),
        "gemini" => Some("GEMINI_API_KEY"),
        _ => None,
    }
}
