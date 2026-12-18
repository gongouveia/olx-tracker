//! Optional LLM access through `OpenRouter`: one key, many providers, cheapest model by default.

pub mod client;
pub mod models;
pub mod setup;
pub mod usage;

pub use client::{ChatMessage, OpenRouterClient, ResolvedModel};
pub use models::{ModelCache, ModelInfo, cheapest_model, fallback_model};
pub use usage::{CapReached, UsageCap, UsageGuard};

/// Prefix every `OpenRouter` API key starts with
pub const API_KEY_PREFIX: &str = "sk-or-";
