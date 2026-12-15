use serde::Serialize;
use std::str::FromStr;

use crate::api::OfferData;
use crate::flags::ListingFlag;

/// Output format for search results
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum OutputFormat {
    /// ASCII table format (default)
    #[default]
    Table,
    /// JSON format for APIs/programmers
    Json,
    /// Markdown format for LLMs/documentation
    Markdown,
}

impl FromStr for OutputFormat {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_lowercase().as_str() {
            "table" | "t" => Ok(Self::Table),
            "json" | "j" => Ok(Self::Json),
            "markdown" | "md" | "llm" => Ok(Self::Markdown),
            _ => Err(format!("Unknown format: {s}. Valid: table, json, markdown")),
        }
    }
}

/// Simplified offer for JSON output
#[derive(Debug, Serialize)]
pub struct SearchResultItem {
    pub id: i64,
    pub title: String,
    pub price: Option<f64>,
    pub currency: String,
    pub city: Option<String>,
    pub region: Option<String>,
    pub seller: Option<String>,
    pub url: String,
    pub image: Option<String>,
    pub images: Vec<String>,
    pub created_at: Option<String>,
    pub flags: Vec<ListingFlag>,
}

impl From<&OfferData> for SearchResultItem {
    fn from(offer: &OfferData) -> Self {
        Self {
            id: offer.id,
            title: offer.title.clone(),
            price: offer.get_price(),
            currency: "EUR".to_string(),
            city: offer.get_city(),
            region: offer.get_region(),
            seller: offer.get_seller_name(),
            url: offer.url.clone(),
            image: offer.get_thumbnail(),
            images: offer.get_all_thumbnails(),
            created_at: offer.created_time.clone(),
            flags: offer.flags(),
        }
    }
}

/// Flag labels for display, e.g. "URGENT NEW"; `empty` when there are none
fn flag_labels(flags: &[ListingFlag], separator: &str, empty: &str) -> String {
    if flags.is_empty() {
        return empty.to_string();
    }
    flags.iter().map(|f| f.label()).collect::<Vec<_>>().join(separator)
}

#[derive(Debug, Serialize)]
pub struct SearchResult {
    pub query: String,
    pub sort: String,
    pub total: usize,
    pub filters: SearchFilters,
    pub items: Vec<SearchResultItem>,
}

#[derive(Debug, Serialize)]
pub struct SearchFilters {
    pub min_price: Option<f64>,
    pub max_price: Option<f64>,
    pub city: Option<String>,
    pub radius_km: Option<i32>,
}

/// Parameters for formatting search results
#[derive(Debug)]
pub struct FormatParams<'a> {
    pub format: OutputFormat,
    pub query: &'a str,
    pub sort: &'a str,
    pub offers: &'a [OfferData],
    pub min_price: Option<f64>,
    pub max_price: Option<f64>,
    pub city: Option<String>,
    pub radius: Option<i32>,
    /// Make listing IDs in table output clickable terminal hyperlinks
    pub hyperlinks: bool,
}

/// Format search results based on output format
pub fn format_results(params: FormatParams<'_>) -> String {
    let FormatParams {
        format,
        query,
        sort,
        offers,
        min_price,
        max_price,
        city,
        radius,
        hyperlinks,
    } = params;
    match format {
        OutputFormat::Table => format_table(query, sort, offers, min_price, max_price, hyperlinks),
        OutputFormat::Json => format_json(query, sort, offers, min_price, max_price, city, radius),
        OutputFormat::Markdown => format_markdown(query, sort, offers, min_price, max_price),
    }
}

fn format_table(
    query: &str,
    sort: &str,
    offers: &[OfferData],
    min_price: Option<f64>,
    max_price: Option<f64>,
    hyperlinks: bool,
) -> String {
    let mut out = String::new();

    let filter_info = match (min_price, max_price) {
        (Some(min), Some(max)) => format!(" [price: {min:.0}€ - {max:.0}€]"),
        (Some(min), None) => format!(" [min: {min:.0}€]"),
        (None, Some(max)) => format!(" [max: {max:.0}€]"),
        (None, None) => String::new(),
    };

    out.push_str(&format!(
        "Found {} result(s) for '{}' (sorted by {}{}):\n\n",
        offers.len(),
        query,
        sort,
        filter_info
    ));

    out.push_str(&format!(
        "{:<10} {:<45} {:<12} {:<20} {}\n",
        "ID", "Title", "Price", "Location", "Flags"
    ));
    out.push_str(&format!("{}\n", "-".repeat(101)));

    for offer in offers {
        let price = offer.get_price().map_or_else(|| "-".to_string(), |p| format!("{p:.2} €"));
        let city = offer.get_city().unwrap_or_else(|| "-".to_string());
        let region = offer.get_region();
        let location = match region {
            Some(r) => format!("{city}, {r}"),
            None => city,
        };

        out.push_str(&format!(
            "{} {:<45} {:<12} {:<20} {}\n",
            link_cell(&offer.id.to_string(), &offer.url, 10, hyperlinks),
            truncate(&offer.title, 43),
            price,
            truncate(&location, 18),
            flag_labels(&offer.flags(), " ", "")
        ));
    }

    out.push_str("\nURLs:\n");
    for offer in offers {
        out.push_str(&format!("  {} - {}\n", offer.id, offer.url));
    }

    out
}

fn format_json(
    query: &str,
    sort: &str,
    offers: &[OfferData],
    min_price: Option<f64>,
    max_price: Option<f64>,
    city: Option<String>,
    radius: Option<i32>,
) -> String {
    let result = SearchResult {
        query: query.to_string(),
        sort: sort.to_string(),
        total: offers.len(),
        filters: SearchFilters { min_price, max_price, city, radius_km: radius },
        items: offers.iter().map(SearchResultItem::from).collect(),
    };

    serde_json::to_string_pretty(&result).unwrap_or_else(|_| "{}".to_string())
}

fn format_markdown(
    query: &str,
    sort: &str,
    offers: &[OfferData],
    min_price: Option<f64>,
    max_price: Option<f64>,
) -> String {
    let mut out = String::new();

    // Header
    out.push_str(&format!("# Search Results: \"{query}\"\n\n"));

    // Metadata
    out.push_str(&format!("**Found:** {} listings\n", offers.len()));
    out.push_str(&format!("**Sorted by:** {sort}\n"));

    if let Some(filter) = match (min_price, max_price) {
        (Some(min), Some(max)) => Some(format!("{min:.0}€ - {max:.0}€")),
        (Some(min), None) => Some(format!("≥ {min:.0}€")),
        (None, Some(max)) => Some(format!("≤ {max:.0}€")),
        (None, None) => None,
    } {
        out.push_str(&format!("**Price filter:** {filter}\n"));
    }

    out.push_str("\n---\n\n");

    // Listings
    for (i, offer) in offers.iter().enumerate() {
        let price = offer
            .get_price()
            .map_or_else(|| "Price not listed".to_string(), |p| format!("{p:.2}€"));

        let location = match (offer.get_city(), offer.get_region()) {
            (Some(city), Some(region)) => format!("{city}, {region}"),
            (Some(city), None) => city,
            (None, Some(region)) => region,
            (None, None) => "Unknown location".to_string(),
        };

        out.push_str(&format!("## {}. {}\n\n", i + 1, offer.title));

        // Add main image if available
        if let Some(image_url) = offer.get_thumbnail() {
            out.push_str(&format!("![{}]({})\n\n", offer.title, image_url));
        }

        out.push_str(&format!("- **Price:** {price}\n"));
        let flags = offer.flags();
        if !flags.is_empty() {
            out.push_str(&format!("- **Flags:** {}\n", flag_labels(&flags, ", ", "")));
        }
        out.push_str(&format!("- **Location:** {location}\n"));

        if let Some(seller) = offer.get_seller_name() {
            out.push_str(&format!("- **Seller:** {seller}\n"));
        }

        out.push_str(&format!("- **ID:** {}\n", offer.id));
        out.push_str(&format!("- **Link:** [View listing]({})\n", offer.url));
        out.push('\n');
    }

    // Summary table for quick reference
    out.push_str("---\n\n## Quick Reference\n\n");
    out.push_str("| # | Title | Price | Location | Flags |\n");
    out.push_str("|---|-------|-------|----------|-------|\n");

    for (i, offer) in offers.iter().enumerate() {
        let price = offer.get_price().map_or_else(|| "-".to_string(), |p| format!("{p:.0}€"));
        let city = offer.get_city().unwrap_or_else(|| "-".to_string());
        let title = truncate(&offer.title, 40);

        let flags = flag_labels(&offer.flags(), " ", "-");

        out.push_str(&format!("| {} | {} | {} | {} | {} |\n", i + 1, title, price, city, flags));
    }

    out
}

/// Wraps `text` in an OSC 8 hyperlink to `url`; terminals that support it open the URL on click
pub fn hyperlink(text: &str, url: &str) -> String {
    format!("\x1b]8;;{url}\x1b\\{text}\x1b]8;;\x1b\\")
}

/// `text` left-aligned in `width` columns, as a hyperlink to `url` when `hyperlinks` is set.
/// Padding counts only the visible text, because the escape codes take no columns.
pub fn link_cell(text: &str, url: &str, width: usize, hyperlinks: bool) -> String {
    let padding = " ".repeat(width.saturating_sub(text.chars().count()));
    if hyperlinks {
        format!("{}{padding}", hyperlink(text, url))
    } else {
        format!("{text}{padding}")
    }
}

/// Whether to print hyperlinks.
///
/// `FORCE_HYPERLINK` decides when set (`0` = off, anything else = on). Otherwise links need an
/// interactive terminal that is not `TERM=dumb`. On Windows the legacy console prints the escape
/// codes literally, so it also needs Windows Terminal (`WT_SESSION`) or a terminal that
/// identifies itself (`TERM_PROGRAM`, e.g. VS Code).
pub fn supports_hyperlinks(
    is_terminal: bool,
    windows: bool,
    env: impl Fn(&str) -> Option<String>,
) -> bool {
    if let Some(forced) = env("FORCE_HYPERLINK") {
        return forced != "0";
    }
    if !is_terminal || env("TERM").as_deref() == Some("dumb") {
        return false;
    }
    !windows || env("WT_SESSION").is_some() || env("TERM_PROGRAM").is_some()
}

pub fn stdout_supports_hyperlinks() -> bool {
    use std::io::IsTerminal;
    supports_hyperlinks(std::io::stdout().is_terminal(), cfg!(windows), |name| {
        std::env::var(name).ok()
    })
}

pub fn truncate(s: &str, max_len: usize) -> String {
    if s.chars().count() <= max_len {
        s.to_string()
    } else {
        let truncated: String = s.chars().take(max_len.saturating_sub(3)).collect();
        format!("{truncated}...")
    }
}

#[cfg(test)]
#[allow(clippy::option_if_let_else, clippy::significant_drop_tightening)]
mod tests {
    use super::*;
    use crate::api::{LocationCity, OfferLocation, OfferParam, OfferPhoto, OfferUser, ParamValue};

    fn create_test_offer(
        id: i64,
        title: &str,
        price: Option<f64>,
        city: Option<&str>,
    ) -> OfferData {
        let params = price.map_or_else(Vec::new, |p| {
            vec![OfferParam {
                key: "price".to_string(),
                name: "Price".to_string(),
                value: Some(ParamValue::Numeric { value: p, label: None }),
            }]
        });

        let location = city.map(|c| OfferLocation {
            city: Some(LocationCity { id: Some(1), name: c.to_string(), normalized_name: None }),
            region: None,
        });

        OfferData {
            id,
            title: title.to_string(),
            url: format!("https://example.com/{id}"),
            params,
            location,
            user: Some(OfferUser { id: Some(100), name: Some("Test Seller".to_string()) }),
            photos: vec![OfferPhoto {
                id: 1,
                filename: "photo.jpg".to_string(),
                link: "https://example.com/photo.jpg".to_string(),
                width: Some(800),
                height: Some(600),
            }],
            created_time: None,
            last_refresh_time: None,
            description: None,
        }
    }

    #[test]
    fn test_output_format_parse() {
        assert_eq!(OutputFormat::from_str("table").unwrap(), OutputFormat::Table);
        assert_eq!(OutputFormat::from_str("json").unwrap(), OutputFormat::Json);
        assert_eq!(OutputFormat::from_str("markdown").unwrap(), OutputFormat::Markdown);
        assert_eq!(OutputFormat::from_str("md").unwrap(), OutputFormat::Markdown);
        assert_eq!(OutputFormat::from_str("llm").unwrap(), OutputFormat::Markdown);
        assert!(OutputFormat::from_str("invalid").is_err());
    }

    #[test]
    fn test_truncate_short_string() {
        assert_eq!(truncate("short", 10), "short");
    }

    #[test]
    fn test_truncate_exact_length() {
        assert_eq!(truncate("exact", 5), "exact");
    }

    #[test]
    fn test_truncate_long_string() {
        assert_eq!(truncate("this is a very long string", 10), "this is...");
    }

    #[test]
    fn test_format_table_with_offers() {
        let offers = vec![
            create_test_offer(1, "iPhone 14", Some(500.0), Some("Lisbon")),
            create_test_offer(2, "MacBook Pro", Some(1200.0), Some("Porto")),
        ];

        let output = format_table("iphone", "newest", &offers, None, None, false);

        assert!(output.contains("iPhone 14"));
        assert!(output.contains("MacBook Pro"));
        assert!(output.contains("500.00 €"));
        assert!(output.contains("1200.00 €"));
        assert!(output.contains("Lisbon"));
        assert!(output.contains("Porto"));
        assert!(output.contains("for 'iphone'"));
        assert!(output.contains("sorted by newest"));
    }

    #[test]
    fn test_format_table_with_price_filter() {
        let offers = vec![create_test_offer(1, "Test", Some(100.0), Some("City"))];
        let output = format_table("query", "newest", &offers, Some(50.0), Some(200.0), false);

        assert!(output.contains("50€ - 200€"));
    }

    #[test]
    fn test_format_table_no_price() {
        let offers = vec![create_test_offer(1, "Free Item", None, Some("Lisbon"))];
        let output = format_table("query", "newest", &offers, None, None, false);

        assert!(output.contains("Free Item"));
        assert!(output.contains('-')); // No price shown as "-"
    }

    #[test]
    fn test_format_json_structure() {
        let offers = vec![create_test_offer(1, "Test Item", Some(100.0), Some("Lisbon"))];
        let output = format_json(
            "query",
            "newest",
            &offers,
            Some(50.0),
            Some(150.0),
            Some("Lisbon".to_string()),
            Some(10),
        );

        let json: serde_json::Value = serde_json::from_str(&output).expect("Valid JSON");

        assert_eq!(json["query"], "query");
        assert_eq!(json["sort"], "newest");
        assert_eq!(json["total"], 1);
        assert_eq!(json["filters"]["min_price"], 50.0);
        assert_eq!(json["filters"]["max_price"], 150.0);
        assert_eq!(json["filters"]["city"], "Lisbon");
        assert_eq!(json["filters"]["radius_km"], 10);
        assert_eq!(json["items"][0]["title"], "Test Item");
        assert_eq!(json["items"][0]["price"], 100.0);
    }

    #[test]
    fn test_format_json_no_filters() {
        let offers = vec![create_test_offer(1, "Item", Some(100.0), None)];
        let output = format_json("query", "newest", &offers, None, None, None, None);

        let json: serde_json::Value = serde_json::from_str(&output).expect("Valid JSON");

        assert!(json["filters"]["min_price"].is_null());
        assert!(json["filters"]["max_price"].is_null());
        assert!(json["filters"]["city"].is_null());
        assert!(json["filters"]["radius_km"].is_null());
    }

    #[test]
    fn test_format_markdown_structure() {
        let offers = vec![
            create_test_offer(1, "First", Some(100.0), Some("Lisbon")),
            create_test_offer(2, "Second", Some(200.0), Some("Porto")),
        ];

        let output = format_markdown("query", "newest", &offers, Some(50.0), Some(250.0));

        assert!(output.contains("# Search Results: \"query\""));
        assert!(output.contains("**Found:** 2 listings"));
        assert!(output.contains("**Sorted by:** newest"));
        assert!(output.contains("**Price filter:** 50€ - 250€"));
        assert!(output.contains("## 1. First"));
        assert!(output.contains("## 2. Second"));
        assert!(output.contains("- **Price:** 100.00€"));
        assert!(output.contains("- **Price:** 200.00€"));
        assert!(output.contains("- **Location:** Lisbon"));
        assert!(output.contains("- **Seller:** Test Seller"));
        assert!(output.contains("![First](https://example.com/photo.jpg)"));
        assert!(output.contains("Quick Reference"));
    }

    #[test]
    fn test_format_markdown_min_price_only() {
        let offers = vec![create_test_offer(1, "Item", Some(100.0), None)];
        let output = format_markdown("query", "newest", &offers, Some(50.0), None);

        assert!(output.contains("≥ 50€"));
    }

    #[test]
    fn test_format_markdown_max_price_only() {
        let offers = vec![create_test_offer(1, "Item", Some(100.0), None)];
        let output = format_markdown("query", "newest", &offers, None, Some(200.0));

        assert!(output.contains("≤ 200€"));
    }

    #[test]
    fn test_format_results_table() {
        let offers = vec![create_test_offer(1, "Item", Some(100.0), Some("City"))];
        let output = format_results(FormatParams {
            format: OutputFormat::Table,
            query: "test",
            sort: "newest",
            offers: &offers,
            min_price: None,
            max_price: None,
            city: None,
            radius: None,
            hyperlinks: false,
        });

        assert!(output.contains("Item"));
        assert!(output.contains("100.00 €"));
    }

    #[test]
    fn test_format_results_json() {
        let offers = vec![create_test_offer(1, "Item", Some(100.0), Some("City"))];
        let output = format_results(FormatParams {
            format: OutputFormat::Json,
            query: "test",
            sort: "newest",
            offers: &offers,
            min_price: None,
            max_price: None,
            city: None,
            radius: None,
            hyperlinks: false,
        });

        let json: serde_json::Value = serde_json::from_str(&output).expect("Valid JSON");
        assert_eq!(json["query"], "test");
    }

    #[test]
    fn test_format_results_markdown() {
        let offers = vec![create_test_offer(1, "Item", Some(100.0), Some("City"))];
        let output = format_results(FormatParams {
            format: OutputFormat::Markdown,
            query: "test",
            sort: "newest",
            offers: &offers,
            min_price: None,
            max_price: None,
            city: None,
            radius: None,
            hyperlinks: false,
        });

        assert!(output.contains("# Search Results"));
        assert!(output.contains("## 1. Item"));
    }

    #[test]
    fn test_search_result_item_from_offer() {
        let offer = create_test_offer(1, "Test", Some(123.45), Some("Lisbon"));
        let item = SearchResultItem::from(&offer);

        assert_eq!(item.id, 1);
        assert_eq!(item.title, "Test");
        assert_eq!(item.price, Some(123.45));
        assert_eq!(item.city, Some("Lisbon".to_string()));
        assert_eq!(item.url, "https://example.com/1");
        assert_eq!(item.image, Some("https://example.com/photo.jpg".to_string()));
    }

    #[test]
    fn test_format_table_min_price_only() {
        let offers = vec![create_test_offer(1, "Test", Some(100.0), Some("City"))];
        let output = format_table("query", "newest", &offers, Some(50.0), None, false);

        assert!(output.contains("[min: 50€]"));
    }

    #[test]
    fn test_format_table_max_price_only() {
        let offers = vec![create_test_offer(1, "Test", Some(100.0), Some("City"))];
        let output = format_table("query", "newest", &offers, None, Some(200.0), false);

        assert!(output.contains("[max: 200€]"));
    }

    #[test]
    fn test_format_table_with_region() {
        use crate::api::LocationRegion;

        let mut offer = create_test_offer(1, "Test", Some(100.0), Some("Porto"));
        // Add region to the offer
        if let Some(ref mut loc) = offer.location {
            loc.region = Some(LocationRegion { id: Some(1), name: "Norte".to_string() });
        }

        let output = format_table("query", "newest", &[offer], None, None, false);

        assert!(output.contains("Porto, Norte"));
    }

    #[test]
    fn test_format_markdown_no_price_filter() {
        let offers = vec![create_test_offer(1, "Item", Some(100.0), Some("City"))];
        let output = format_markdown("query", "newest", &offers, None, None);

        // Should not contain price filter line when both are None
        assert!(!output.contains("**Price filter:**"));
    }

    #[test]
    fn test_format_markdown_region_only() {
        use crate::api::LocationRegion;

        let mut offer = create_test_offer(1, "Test", Some(100.0), None);
        // Set only region, no city
        offer.location = Some(OfferLocation {
            city: None,
            region: Some(LocationRegion { id: Some(1), name: "Norte".to_string() }),
        });

        let output = format_markdown("query", "newest", &[offer], None, None);

        assert!(output.contains("Norte"));
    }

    #[test]
    fn test_format_markdown_city_and_region() {
        use crate::api::LocationRegion;

        let mut offer = create_test_offer(1, "Test", Some(100.0), Some("Porto"));
        if let Some(ref mut loc) = offer.location {
            loc.region = Some(LocationRegion { id: Some(1), name: "Norte".to_string() });
        }

        let output = format_markdown("query", "newest", &[offer], None, None);

        assert!(output.contains("Porto, Norte"));
    }

    #[test]
    fn test_format_markdown_no_location() {
        let mut offer = create_test_offer(1, "Test", Some(100.0), None);
        offer.location = None;

        let output = format_markdown("query", "newest", &[offer], None, None);

        assert!(output.contains("Unknown location"));
    }

    fn flagged_offers() -> Vec<OfferData> {
        let mut urgent_new = create_test_offer(1, "PS5 URGENTE", Some(350.0), Some("Porto"));
        urgent_new.description = Some("Consola nunca usada<br />".to_string());
        let plain = create_test_offer(2, "PS5 usada", Some(300.0), Some("Lisboa"));
        vec![urgent_new, plain]
    }

    #[test]
    fn test_format_table_shows_flags() {
        let output = format_table("ps5", "newest", &flagged_offers(), None, None, false);

        assert!(output.contains("Flags"));
        let row = output.lines().find(|l| l.starts_with("1 ")).unwrap();
        assert!(row.trim_end().ends_with("URGENT NEW"), "row: {row}");
    }

    #[test]
    fn test_format_json_includes_flags() {
        let output = format_json("ps5", "newest", &flagged_offers(), None, None, None, None);
        let json: serde_json::Value = serde_json::from_str(&output).unwrap();

        assert_eq!(json["items"][0]["flags"], serde_json::json!(["urgent", "new"]));
        assert_eq!(json["items"][1]["flags"], serde_json::json!([]));
    }

    #[test]
    fn test_format_markdown_includes_flags() {
        let output = format_markdown("ps5", "newest", &flagged_offers(), None, None);

        assert_eq!(output.matches("- **Flags:** URGENT, NEW").count(), 1);
        assert!(output.contains("| 1 | PS5 URGENTE | 350€ | Porto | URGENT NEW |"));
        assert!(output.contains("| 2 | PS5 usada | 300€ | Lisboa | - |"));
    }

    const OSC8_START: &str = "\x1b]8;;";

    fn env_from(vars: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let vars: Vec<(String, String)> =
            vars.iter().map(|(k, v)| ((*k).to_string(), (*v).to_string())).collect();
        move |name| vars.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone())
    }

    #[test]
    fn test_hyperlink_wraps_text_in_osc8() {
        assert_eq!(
            hyperlink("123", "https://www.olx.pt/d/x"),
            "\x1b]8;;https://www.olx.pt/d/x\x1b\\123\x1b]8;;\x1b\\"
        );
    }

    #[test]
    fn test_link_cell_pads_by_visible_width() {
        let plain = link_cell("123", "https://example.com", 6, false);
        assert_eq!(plain, "123   ");

        let linked = link_cell("123", "https://example.com", 6, true);
        assert_eq!(linked, format!("{}   ", hyperlink("123", "https://example.com")));
    }

    #[test]
    fn test_link_cell_never_truncates_long_text() {
        assert_eq!(link_cell("123456789", "u", 6, false), "123456789");
    }

    /// (stdout is a terminal, running on Windows, environment, expected)
    type HyperlinkCase = (bool, bool, &'static [(&'static str, &'static str)], bool);

    #[test]
    fn test_supports_hyperlinks() {
        let cases: [HyperlinkCase; 9] = [
            (true, false, &[], true),
            (false, false, &[], false),
            (true, false, &[("TERM", "dumb")], false),
            (true, true, &[], false),
            (true, true, &[("WT_SESSION", "abc")], true),
            (true, true, &[("TERM_PROGRAM", "vscode")], true),
            (false, false, &[("FORCE_HYPERLINK", "1")], true),
            (true, false, &[("FORCE_HYPERLINK", "0")], false),
            (true, true, &[("FORCE_HYPERLINK", "0"), ("WT_SESSION", "abc")], false),
        ];
        let wrong: Vec<_> = cases
            .iter()
            .filter(|(tty, windows, vars, expected)| {
                supports_hyperlinks(*tty, *windows, env_from(vars)) != *expected
            })
            .collect();
        assert!(wrong.is_empty(), "unexpected result for: {wrong:?}");
    }

    #[test]
    fn test_format_table_links_ids_only_when_enabled() {
        let offers = vec![create_test_offer(42, "iPhone 14", Some(500.0), Some("Lisbon"))];

        let plain = format_table("iphone", "newest", &offers, None, None, false);
        assert!(!plain.contains(OSC8_START));

        let linked = format_table("iphone", "newest", &offers, None, None, true);
        let row = linked.lines().find(|l| l.contains("iPhone 14")).unwrap();
        assert!(row.starts_with(&hyperlink("42", "https://example.com/42")), "row: {row:?}");
    }

    #[test]
    fn test_format_table_linked_row_keeps_alignment() {
        let offers = vec![create_test_offer(42, "iPhone 14", Some(500.0), Some("Lisbon"))];

        let plain = format_table("q", "newest", &offers, None, None, false);
        let linked = format_table("q", "newest", &offers, None, None, true);
        let visible = linked.replace(&hyperlink("42", "https://example.com/42"), "42");

        assert_eq!(visible, plain);
    }
}
