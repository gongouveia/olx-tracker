use anyhow::Result;
use tracing::info;

use olx_tracker::api::SearchParams;
use olx_tracker::{
    Config, FormatParams, OlxClient, OutputFormat, SortOrder, format_results,
    matches_keyword_filter, matches_price_range, stdout_supports_hyperlinks,
};

#[allow(clippy::too_many_arguments)]
pub async fn cmd_search(
    config: &Config,
    query: &str,
    max_results: i32,
    sort: &str,
    min_price: Option<f64>,
    max_price: Option<f64>,
    city: Option<String>,
    radius: Option<i32>,
    keyword: Option<String>,
    category: Option<i64>,
    format: &str,
) -> Result<()> {
    let sort_order: SortOrder = sort.parse().map_err(|e: String| anyhow::anyhow!("{e}"))?;
    let output_format: OutputFormat = format.parse().map_err(|e: String| anyhow::anyhow!("{e}"))?;

    let client = OlxClient::new(config)?;

    // Lookup city ID if city name provided
    let city_id = if let Some(ref city_name) = city {
        let location = client.lookup_city(city_name).await?;
        match location {
            Some(loc) => {
                info!("Found city: {} (ID: {})", loc.city.name, loc.city.id.unwrap_or(0));
                loc.city.id
            }
            None => {
                anyhow::bail!("City not found: {city_name}");
            }
        }
    } else {
        None
    };

    let params = SearchParams {
        query: query.to_string(),
        city_id,
        radius_km: radius,
        category_id: category,
        min_price,
        max_price,
        sort: sort_order,
        offset: 0,
        limit: 50,
    };

    // OLX applies the price range; only the local keyword filter needs headroom
    let fetch_count = if keyword.is_some() { max_results * 3 } else { max_results };
    let all_offers = client.search_all(&params, fetch_count).await?;

    // Apply price and keyword filters
    let offers: Vec<_> = all_offers
        .into_iter()
        .filter(|o| {
            let price_ok = matches_price_range(o.get_price(), min_price, max_price);
            let keyword_ok = matches_keyword_filter(&o.title, keyword.as_deref());
            price_ok && keyword_ok
        })
        .take(max_results as usize)
        .collect();

    if offers.is_empty() {
        println!("No results found for '{query}'");
        if min_price.is_some() || max_price.is_some() {
            println!(
                "(price filter: {} - {})",
                min_price.map_or_else(|| "any".to_string(), |p| format!("{p:.0}€")),
                max_price.map_or_else(|| "any".to_string(), |p| format!("{p:.0}€"))
            );
        }
        if let Some(ref kw) = keyword {
            println!("(keyword filter: \"{kw}\")");
        }
        return Ok(());
    }

    let output = format_results(FormatParams {
        format: output_format,
        query,
        sort,
        offers: &offers,
        min_price,
        max_price,
        city,
        radius,
        hyperlinks: stdout_supports_hyperlinks(),
    });

    print!("{output}");

    Ok(())
}
