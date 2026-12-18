//! `OpenRouter`'s model list: parsing, a 24-hour cache, and picking a provider's cheapest model.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

pub const MODELS_CACHE_FILE: &str = "llm_models.json";
pub const CACHE_TTL_SECS: i64 = 24 * 60 * 60;

/// Used when the model list cannot be fetched. Taken from `OpenRouter`'s list on 2026-12-16 as
/// each provider's cheapest current small tier; a release updates them.
pub const FALLBACK_MODELS: &[(&str, &str)] =
    &[("anthropic", "anthropic/claude-haiku-5.5"), ("openai", "openai/gpt-5-nano")];

const TEXT: &str = "text";
const UNSTABLE_MARKERS: &[&str] = &["preview", "beta", "experimental", "-exp"];

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct ModelInfo {
    pub id: String,
    #[serde(default)]
    pub created: i64,
    #[serde(default)]
    pub pricing: Pricing,
    #[serde(default)]
    pub architecture: Architecture,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct Pricing {
    /// USD per prompt token, as `OpenRouter` sends it (a decimal string)
    pub prompt: Option<String>,
    /// USD per completion token
    pub completion: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct Architecture {
    pub input_modalities: Option<Vec<String>>,
    pub output_modalities: Option<Vec<String>>,
    /// Older form, e.g. `text+image->text`
    pub modality: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct ModelsResponse {
    pub data: Vec<ModelInfo>,
}

impl ModelInfo {
    /// Prompt and completion prices in USD per token; `None` when either is missing or invalid
    pub fn prices(&self) -> Option<(f64, f64)> {
        let parse = |p: &Option<String>| {
            p.as_deref()?.trim().parse::<f64>().ok().filter(|price| *price >= 0.0)
        };
        Some((parse(&self.pricing.prompt)?, parse(&self.pricing.completion)?))
    }

    /// Prompt plus completion price per token
    fn price(&self) -> Option<f64> {
        self.prices().map(|(prompt, completion)| prompt + completion)
    }

    /// The provider prefix of the id, e.g. `anthropic` for `anthropic/claude-haiku`
    pub fn provider(&self) -> Option<&str> {
        self.id.split_once('/').map(|(provider, _)| provider)
    }

    /// Takes text in and gives only text out
    fn is_text_chat(&self) -> bool {
        let arch = &self.architecture;
        if let (Some(input), Some(output)) = (&arch.input_modalities, &arch.output_modalities) {
            return input.iter().any(|m| m == TEXT) && output.iter().all(|m| m == TEXT);
        }
        arch.modality
            .as_deref()
            .and_then(|m| m.split_once("->"))
            .is_some_and(|(input, output)| input.split('+').any(|m| m == TEXT) && output == TEXT)
    }

    /// Variants such as `:free` or `:batch` have tight limits or are not interactive
    fn is_stable(&self) -> bool {
        let id = self.id.to_ascii_lowercase();
        !id.contains(':') && !UNSTABLE_MARKERS.iter().any(|marker| id.contains(marker))
    }
}

/// The provider's cheapest text chat model, newest first on a price tie
pub fn cheapest_model<'a>(models: &'a [ModelInfo], provider: &str) -> Option<&'a ModelInfo> {
    let prefix = format!("{provider}/");
    models
        .iter()
        .filter(|m| m.id.starts_with(&prefix) && m.is_stable() && m.is_text_chat())
        .filter_map(|m| m.price().map(|price| (price, m)))
        .min_by(|(a_price, a), (b_price, b)| {
            a_price.total_cmp(b_price).then_with(|| b.created.cmp(&a.created))
        })
        .map(|(_, m)| m)
}

/// Every provider that has a text chat model in `models` or a fallback constant, sorted
pub fn providers(models: &[ModelInfo]) -> Vec<String> {
    let listed =
        models.iter().filter(|m| m.is_stable() && m.is_text_chat()).filter_map(ModelInfo::provider);
    let mut names: Vec<String> =
        listed.chain(FALLBACK_MODELS.iter().map(|(name, _)| *name)).map(str::to_owned).collect();
    names.sort_unstable();
    names.dedup();
    names
}

pub fn fallback_model(provider: &str) -> Option<&'static str> {
    FALLBACK_MODELS.iter().find(|(name, _)| *name == provider).map(|(_, id)| *id)
}

#[derive(Deserialize, Serialize)]
struct CacheFile {
    fetched_at: i64,
    models: Vec<ModelInfo>,
}

/// The model list saved in the data directory, valid for [`CACHE_TTL_SECS`]
#[derive(Debug, Clone)]
pub struct ModelCache {
    path: PathBuf,
}

impl ModelCache {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// The cache kept in `dir`, next to `settings.toml`
    pub fn in_dir(dir: &Path) -> Self {
        Self::new(dir.join(MODELS_CACHE_FILE))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The cached list when it is younger than the TTL at `now` (unix seconds)
    pub fn load_fresh(&self, now: i64) -> Option<Vec<ModelInfo>> {
        let file = self.read()?;
        let age = now - file.fetched_at;
        (0..CACHE_TTL_SECS).contains(&age).then_some(file.models)
    }

    /// The cached list whatever its age, e.g. for prices and the provider picker
    pub fn load_any(&self) -> Option<Vec<ModelInfo>> {
        self.read().map(|file| file.models)
    }

    fn read(&self) -> Option<CacheFile> {
        let content = std::fs::read_to_string(&self.path).ok()?;
        serde_json::from_str(&content).ok()
    }

    pub fn save(&self, models: &[ModelInfo], now: i64) -> Result<()> {
        let file = CacheFile { fetched_at: now, models: models.to_vec() };
        let body = serde_json::to_vec(&file)?;
        std::fs::write(&self.path, body)
            .with_context(|| format!("Failed to write {}", self.path.display()))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn model(id: &str, prompt: &str, completion: &str, created: i64) -> ModelInfo {
        ModelInfo {
            id: id.to_owned(),
            created,
            pricing: Pricing {
                prompt: Some(prompt.to_owned()),
                completion: Some(completion.to_owned()),
            },
            architecture: Architecture {
                input_modalities: Some(vec!["text".into(), "image".into()]),
                output_modalities: Some(vec!["text".into()]),
                modality: None,
            },
        }
    }

    pub fn sample_models() -> Vec<ModelInfo> {
        let mut image_out = model("openai/gpt-image-mini", "0.00000001", "0.00000001", 5);
        image_out.architecture.output_modalities = Some(vec!["image".into(), "text".into()]);
        vec![
            model("anthropic/claude-sonnet", "0.000003", "0.000015", 1),
            model("anthropic/claude-haiku", "0.0000001", "0.0000005", 2),
            model("anthropic/claude-haiku:free", "0", "0", 3),
            model("openai/gpt-big", "0.000002", "0.000008", 4),
            model("openai/gpt-nano", "0.00000005", "0.0000004", 4),
            model("openai/gpt-nano-preview", "0.00000001", "0.0000001", 6),
            image_out,
        ]
    }

    #[test]
    fn test_parses_models_list_and_tolerates_missing_fields() {
        let raw = r#"{"data": [
            {"id": "anthropic/claude-haiku-5.5", "created": 1791397883,
             "pricing": {"prompt": "0.0000001", "completion": "0.0000005", "request": "0"},
             "architecture": {"modality": "text+image->text",
                              "input_modalities": ["text", "image"],
                              "output_modalities": ["text"], "tokenizer": "Claude"},
             "context_length": 200000},
            {"id": "x/bare"},
            {"id": "y/old", "architecture": {"modality": "text->text"}}
        ]}"#;

        let parsed: ModelsResponse = serde_json::from_str(raw).unwrap();

        let mut expected =
            model("anthropic/claude-haiku-5.5", "0.0000001", "0.0000005", 1_791_397_883);
        expected.architecture.modality = Some("text+image->text".into());
        assert_eq!(parsed.data[0], expected);
        assert_eq!(parsed.data[1].price(), None);
        assert!(parsed.data[2].is_text_chat());
    }

    #[test]
    fn test_cheapest_per_provider_skips_free_preview_and_image_output() {
        let models = sample_models();
        assert_eq!(cheapest_model(&models, "anthropic").unwrap().id, "anthropic/claude-haiku");
        assert_eq!(cheapest_model(&models, "openai").unwrap().id, "openai/gpt-nano");
        assert!(cheapest_model(&models, "google").is_none());
    }

    #[test]
    fn test_price_tie_prefers_newest() {
        let models = vec![model("a/old", "1", "1", 1), model("a/new", "1", "1", 9)];
        assert_eq!(cheapest_model(&models, "a").unwrap().id, "a/new");
    }

    #[test]
    fn test_prefix_must_match_whole_provider() {
        let models = vec![model("openai-like/m", "0", "0", 1)];
        assert!(cheapest_model(&models, "openai").is_none());
    }

    #[test]
    fn test_fallbacks_cover_anthropic_and_openai() {
        assert_eq!(fallback_model("anthropic"), Some("anthropic/claude-haiku-5.5"));
        assert_eq!(fallback_model("openai"), Some("openai/gpt-5-nano"));
        assert_eq!(fallback_model("google"), None);
    }

    #[test]
    fn test_providers_come_from_the_list_and_the_fallbacks() {
        let mut models = sample_models();
        models.push(model("google/gemini-flash", "0.1", "0.1", 1));
        assert_eq!(providers(&models), ["anthropic", "google", "openai"]);
        assert_eq!(providers(&[]), ["anthropic", "openai"]);
    }

    #[test]
    fn test_prices_reject_missing_or_negative() {
        let priced = model("a/m", "0.1", "0.2", 1);
        let negative = model("a/r", "-1", "0", 1);
        assert_eq!(priced.prices(), Some((0.1, 0.2)));
        assert_eq!(negative.prices(), None);
    }

    #[test]
    fn test_cache_fresh_then_stale() {
        let dir = tempfile::tempdir().unwrap();
        let cache = ModelCache::in_dir(dir.path());
        assert!(cache.load_fresh(100).is_none());

        cache.save(&sample_models(), 100).unwrap();

        assert_eq!(cache.load_fresh(100 + CACHE_TTL_SECS - 1), Some(sample_models()));
        assert!(cache.load_fresh(100 + CACHE_TTL_SECS).is_none());
        assert_eq!(cache.load_any(), Some(sample_models()));
    }
}
