use anyhow::Result;

use olx_tracker::api::RetryPolicy;
use olx_tracker::llm::client::OPENROUTER_BASE_URL;
use olx_tracker::llm::setup;

use super::set::Stores;

/// What `get llm.model` prints: the pinned model, the auto choice, or nothing when unset
pub async fn describe_model(
    stores: &Stores,
    retry: RetryPolicy,
    base_url: &str,
) -> Result<Option<String>> {
    setup::describe_model(&stores.credentials, &stores.settings, retry, base_url).await
}

pub async fn cmd_llm_test(stores: &Stores, retry: RetryPolicy) -> Result<()> {
    let message =
        setup::test_connection(&stores.credentials, &stores.settings, retry, OPENROUTER_BASE_URL)
            .await?;
    println!("{message}");
    Ok(())
}
