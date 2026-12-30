use nova_ai_usage_api::AiProvider;
use serde::Deserialize;

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct AiUsageConfig {
    #[serde(default)]
    pub providers: Providers,
    #[serde(default)]
    pub claude_usage_endpoint: bool,
    #[serde(default)]
    pub codex_usage_endpoint: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "Vec<AiProvider>")]
pub struct Providers(Vec<AiProvider>);

impl Providers {
    pub fn has(&self, provider: AiProvider) -> bool {
        self.0.contains(&provider)
    }

    pub fn iter(&self) -> impl Iterator<Item = AiProvider> {
        self.0.iter().copied()
    }
}

impl Default for Providers {
    fn default() -> Self {
        Self(vec![AiProvider::Claude, AiProvider::Codex])
    }
}

impl TryFrom<Vec<AiProvider>> for Providers {
    type Error = String;

    fn try_from(providers: Vec<AiProvider>) -> Result<Self, String> {
        if providers.is_empty() {
            return Err("providers is empty; to hide the pill, turn the ai-usage feature off".into());
        }
        for (index, provider) in providers.iter().enumerate() {
            if providers[..index].contains(provider) {
                return Err(format!("providers lists {provider:?} twice"));
            }
        }
        Ok(Self(providers))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn listed(providers: serde_json::Value) -> Result<Vec<AiProvider>, String> {
        let config: AiUsageConfig =
            serde_json::from_value(json!({ "providers": providers })).map_err(|e| e.to_string())?;
        Ok(config.providers.iter().collect())
    }

    #[test]
    fn providers_keep_the_order_they_are_listed_in() {
        assert_eq!(listed(json!(["openrouter", "claude"])), Ok(vec![AiProvider::OpenRouter, AiProvider::Claude]));
    }

    #[test]
    fn claude_and_codex_show_when_none_are_listed() {
        let config: AiUsageConfig = serde_json::from_value(json!({})).unwrap();
        assert_eq!(config.providers.iter().collect::<Vec<_>>(), [AiProvider::Claude, AiProvider::Codex]);
    }

    #[test]
    fn an_empty_list_or_a_provider_twice_is_refused() {
        assert!(listed(json!([])).unwrap_err().contains("providers is empty"));
        assert!(listed(json!(["codex", "codex"])).unwrap_err().contains("Codex twice"));
        assert!(listed(json!(["gemini"])).is_err());
    }
}
