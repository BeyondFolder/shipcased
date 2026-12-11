//! Asking a model for text. [`Writer`] is the seam: [`Anthropic`] asks Claude through rig
//! (the same client assertrust-judge uses), and tests use a canned stand-in.

use std::time::Duration;

use rig_core::DynModel;
use rig_core::completion::CompletionRequest;
use rig_core::operation::Completion;
use rig_core::providers::anthropic;
use rig_core::schemars::Schema;
use serde_json::Value;

/// The model used when none is named: assertrust's default judge model.
pub const DEFAULT_MODEL: &str = "claude-sonnet-5-5";

/// Room for the answer (a guide's worth of sentences and a release note) and any thinking.
const MAX_TOKENS: u64 = 16_000;

/// How long an answer may take before it counts as failed.
const TIMEOUT: Duration = Duration::from_secs(180);

/// Something that answers one prompt with JSON matching a schema.
pub trait Writer {
    /// Who answers, as `provider/model`.
    fn model(&self) -> &str;

    /// The answer's text: JSON, maybe wrapped in a code fence.
    fn write(&self, system: &str, user: &str, schema: &Value) -> Result<String, String>;
}

/// A Claude model, at the address in `ANTHROPIC_BASE_URL` when it is set.
pub struct Anthropic {
    spec: String,
    model: DynModel<Completion>,
    runtime: tokio::runtime::Runtime,
}

impl Anthropic {
    /// `claude-sonnet-5-5` or `anthropic/claude-sonnet-5-5`, asked with `key`.
    pub fn connect(name: &str, key: &str) -> Result<Self, String> {
        let name = match name.split_once('/') {
            None => name,
            Some(("anthropic", name)) if !name.is_empty() => name,
            Some(_) => {
                return Err(format!(
                    "the model `{name}` isn't an Anthropic model: shipcased asks Claude, as in {DEFAULT_MODEL}"
                ));
            }
        };
        let config = anthropic::AnthropicConfig::from_env()
            .map_err(|err| format!("couldn't read the model's settings: {err}"))?;
        let config = anthropic::AnthropicConfig {
            api_key: key.to_owned().into(),
            ..config
        };
        let model = config.client().completion(name).erase();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|err| format!("couldn't start the model client: {err}"))?;
        Ok(Self {
            spec: format!("anthropic/{name}"),
            model,
            runtime,
        })
    }
}

impl Writer for Anthropic {
    fn model(&self) -> &str {
        &self.spec
    }

    fn write(&self, system: &str, user: &str, schema: &Value) -> Result<String, String> {
        let schema: Schema = schema
            .clone()
            .try_into()
            .map_err(|_| "the answer's schema isn't a JSON object".to_owned())?;
        let request = CompletionRequest::new(user.to_owned())
            .preamble(system)
            .output_schema(schema)
            .max_tokens(MAX_TOKENS);
        let response = self.runtime.block_on(async {
            tokio::time::timeout(TIMEOUT, self.model.call(request))
                .await
                .map_err(|_| format!("no answer within {}s", TIMEOUT.as_secs()))?
                .map_err(|err| err.to_string())
        })?;
        if let Some(error) = response.error {
            return Err(error);
        }
        Ok(response.text())
    }
}
