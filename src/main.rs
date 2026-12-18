use std::path::{Path, PathBuf};

use anyhow::Result;
use clap::{Parser, Subcommand};
use tracing_subscriber::EnvFilter;

use olx_tracker::Config;
use olx_tracker::Database;
use olx_tracker::Secret;
use olx_tracker::api::RetryPolicy;
use olx_tracker::auth::CredentialStore;
use olx_tracker::secret::secret_from_env_file;
use olx_tracker::server;
use olx_tracker::settings::SettingsStore;

mod commands;

const DISCORD_ENV: &str = "OLX_DISCORD_WEBHOOK";
const WEBHOOK_ENV: &str = "OLX_WEBHOOK";
const API_KEY_ENV: &str = "API_KEY";

#[derive(Parser)]
#[command(name = "olx-tracker")]
#[command(about = "Track OLX listings, monitor prices, and alert on good deals")]
#[command(version)]
struct Cli {
    /// Path to config file (optional if using CLI flags)
    #[arg(short, long, default_value = "config.toml")]
    config: String,

    /// Path to database file
    #[arg(short, long, env = "OLX_TRACKER_DB")]
    db: Option<String>,

    /// OLX country (pt, pl, ua, ro, bg, kz, uz)
    #[arg(long, env = "OLX_COUNTRY")]
    country: Option<String>,

    /// Discord webhook URL for notifications
    #[arg(long, env = DISCORD_ENV)]
    discord: Option<String>,

    /// Generic webhook URL for notifications
    #[arg(long, env = WEBHOOK_ENV)]
    webhook: Option<String>,

    /// Deal threshold percentage below average (e.g., 30 = 30% below avg)
    #[arg(long, env = "OLX_DEAL_THRESHOLD")]
    deal_threshold: Option<f64>,

    /// Target price - any listing at or below this is a deal
    #[arg(long, env = "OLX_TARGET_PRICE")]
    target_price: Option<f64>,

    /// Notify on new listings
    #[arg(long)]
    notify_new: bool,

    /// Notify on price drops
    #[arg(long)]
    notify_drops: bool,

    /// Notify on deals
    #[arg(long)]
    notify_deals: bool,

    /// Proxy URL (socks5://host:port or http://host:port)
    #[arg(long)]
    proxy: Option<String>,

    /// Custom user agent string
    #[arg(long)]
    user_agent: Option<String>,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Add a new search to track
    Add {
        /// Name for this search (e.g., "PS2 cheap")
        #[arg(long)]
        name: String,

        /// Search keyword (e.g., "playstation 2")
        #[arg(long)]
        keyword: String,

        /// Minimum price filter (ignore cheaper junk results)
        #[arg(long)]
        min_price: Option<f64>,

        /// Maximum price threshold for deals (per-search)
        #[arg(long)]
        max_price: Option<f64>,

        /// City to search in
        #[arg(long)]
        city: Option<String>,

        /// Search radius in km (requires city)
        #[arg(long)]
        radius: Option<i32>,

        /// OLX category ID
        #[arg(long)]
        category: Option<i64>,

        /// Sort order: newest, cheapest, expensive, relevance
        #[arg(long, default_value = "newest")]
        sort: String,

        /// Expire search after N days (stops scanning, keeps data)
        #[arg(long)]
        days: Option<i64>,
    },

    /// List all saved searches
    List {
        /// Show all searches including inactive ones
        #[arg(short, long)]
        all: bool,
    },

    /// Run a check on searches
    Run {
        /// Run only a specific search by ID
        #[arg(long)]
        search_id: Option<i64>,

        /// Maximum results per search
        #[arg(long, default_value = "100")]
        max_results: i32,
    },

    /// Start daemon mode (checks periodically)
    Daemon {
        /// Check interval in minutes
        #[arg(long, default_value = "30", env = "OLX_TRACKER_INTERVAL")]
        interval: u64,

        /// Maximum results per search
        #[arg(long, default_value = "100")]
        max_results: i32,
    },

    /// Show deals (listings below average price or target price)
    Deals {
        /// Filter by search ID
        #[arg(long)]
        search_id: Option<i64>,
    },

    /// Show price statistics for a search
    Stats {
        /// Search ID to show stats for
        #[arg(long)]
        search_id: i64,
    },

    /// Remove a search
    Remove {
        /// Search ID to remove
        #[arg(long)]
        search_id: i64,
    },

    /// Toggle search active status
    Toggle {
        /// Search ID to toggle
        #[arg(long)]
        search_id: i64,
    },

    /// Quick search OLX (no database, just display results)
    Search {
        /// Search query (e.g., "playstation 2")
        query: String,

        /// Maximum results to show
        #[arg(long, default_value = "20")]
        max: i32,

        /// Sort order: newest, cheapest, expensive, relevance
        #[arg(long, default_value = "relevance")]
        sort: String,

        /// Minimum price filter (ignore cheaper junk)
        #[arg(long)]
        min_price: Option<f64>,

        /// Maximum price filter
        #[arg(long)]
        max_price: Option<f64>,

        /// City to search in
        #[arg(long)]
        city: Option<String>,

        /// Search radius in km (requires city)
        #[arg(long)]
        radius: Option<i32>,

        /// Additional keyword filter (must appear in title)
        #[arg(long)]
        keyword: Option<String>,

        /// OLX category ID (filter by category)
        #[arg(long)]
        category: Option<i64>,

        /// Output format: table, json, markdown (or md/llm)
        #[arg(long, default_value = "table")]
        format: String,
    },

    /// Store a setting. Settable: `olx.access_token` (OLX token, kept secret), `olx.my_address`
    /// (town or area for shipping messages), `olx.google_chat` (Google Chat webhook URL, kept
    /// secret), `llm.api_key` (`OpenRouter` API key starting with `sk-or-`, kept secret),
    /// `llm.provider` (`OpenRouter` prefix such as `anthropic` or `openai`), `llm.model` (pin an
    /// `OpenRouter` model id). An empty value clears any of them except `olx.access_token`; an
    /// empty `llm.model` goes back to the provider's cheapest model
    Set {
        /// Setting name, e.g. `olx.my_address`
        key: String,

        /// New value; leave out to be prompted, which keeps it out of shell history
        value: Option<String>,
    },

    /// Print a setting, or nothing when it is unset. Readable: `olx.my_address`, `llm.provider`,
    /// `llm.model` (the pinned model, or the automatic choice marked "(auto, cheapest)").
    /// Secrets such as `olx.google_chat` and `llm.api_key` are never printed.
    Get {
        /// Setting name, e.g. `olx.my_address`
        key: String,
    },

    /// Optional AI model through `OpenRouter`
    Llm {
        #[command(subcommand)]
        action: LlmAction,
    },

    /// Open an OLX login window, sign in by hand, and store the token OLX issues
    Login {
        /// Chrome, Edge or Chromium executable (found automatically if omitted)
        #[arg(long, env = "OLX_BROWSER")]
        browser: Option<PathBuf>,

        /// Minutes to wait for the sign-in to finish
        #[arg(long, default_value = "10")]
        timeout: u64,
    },

    /// Send chat messages to sellers: each is shown and confirmed first, then they go at most one
    /// every 2 minutes (needs `login` first)
    Message {
        /// Ad links, each followed by its message: <URL> <TEXT> [<URL> <TEXT> ...]
        #[arg(value_name = "URL TEXT")]
        pairs: Vec<String>,

        /// A file of `url<TAB>text` lines, one message per line
        #[arg(long)]
        file: Option<PathBuf>,

        /// Chrome, Edge or Chromium executable (found automatically if omitted)
        #[arg(long, env = "OLX_BROWSER")]
        browser: Option<PathBuf>,
    },

    /// Start HTTP server exposing the CLI actions
    Serve {
        /// Bind address (e.g., 127.0.0.1; the Docker image sets 0.0.0.0)
        #[arg(long, default_value = "127.0.0.1", env = "OLX_TRACKER_HOST")]
        host: String,

        /// Port to listen on
        #[arg(long, default_value = "8080", env = "OLX_TRACKER_PORT")]
        port: u16,

        /// API key required for requests (optional). If not provided, no auth is required.
        /// `API_KEY_FILE` may name a file holding it instead, e.g. a Docker secret.
        #[arg(long, env = API_KEY_ENV, value_name = "API_KEY")]
        api_key: Option<String>,

        /// Request timeout in seconds for long-running operations
        #[arg(long, default_value = "60")]
        timeout: u64,
    },
}

#[derive(Subcommand)]
enum LlmAction {
    /// Send one tiny request with the stored key and print the model that answered
    Test,
}

#[tokio::main]
#[allow(clippy::too_many_lines)]
async fn main() -> Result<()> {
    // Initialize logging
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let cli = Cli::parse();

    // Load config from file if it exists, otherwise use defaults
    let mut config = if Path::new(&cli.config).exists() {
        Config::load(&cli.config)?
    } else {
        Config::minimal()
    };

    // Override config with CLI flags
    if let Some(country_str) = &cli.country {
        config.api.country = country_str.parse().map_err(|e: String| anyhow::anyhow!("{e}"))?;
    }

    if let Some(discord_url) = secret_or_file(cli.discord.as_deref(), DISCORD_ENV)? {
        config.notifications.discord_webhook_url = Some(discord_url);
    }

    if let Some(webhook_url) = secret_or_file(cli.webhook.as_deref(), WEBHOOK_ENV)? {
        config.notifications.webhook_url = Some(webhook_url);
    }

    if let Some(threshold) = cli.deal_threshold {
        config.deals.threshold_pct = threshold;
    }

    if let Some(target) = cli.target_price {
        config.deals.target_price = Some(target);
    }

    // CLI flags override config for notifications
    if cli.notify_new {
        config.notifications.notify_on_new_listing = true;
    }
    if cli.notify_drops {
        config.notifications.notify_on_price_drop = true;
    }
    if cli.notify_deals {
        config.notifications.notify_on_deal = true;
    }

    // Proxy and user-agent
    if let Some(proxy_url) = &cli.proxy {
        config.proxy.enabled = true;
        config.proxy.url = Some(proxy_url.clone());
    }
    if let Some(ua) = &cli.user_agent {
        config.api.user_agent = ua.clone();
    }

    let store = CredentialStore::beside(Path::new(&cli.config));
    config.auth.credentials_path = Some(store.path().to_path_buf());

    // Use CLI db path if provided, otherwise use config
    let db_path = cli.db.as_deref().unwrap_or(&config.database.path);
    let db = Database::open(db_path)?;

    match cli.command {
        Commands::Add {
            name,
            keyword,
            min_price,
            max_price,
            city,
            radius,
            category,
            sort,
            days,
        } => {
            commands::cmd_add(
                &db, &name, &keyword, min_price, max_price, city, radius, category, &sort, days,
            )?;
        }
        Commands::List { all } => {
            commands::cmd_list(&db, all)?;
        }
        Commands::Run { search_id, max_results } => {
            commands::cmd_run(&db, &config, search_id, max_results).await?;
        }
        Commands::Daemon { interval, max_results } => {
            commands::cmd_daemon(&db, &config, interval, max_results).await?;
        }
        Commands::Deals { search_id } => {
            commands::cmd_deals(&db, search_id)?;
        }
        Commands::Stats { search_id } => {
            commands::cmd_stats(&db, search_id)?;
        }
        Commands::Remove { search_id } => {
            commands::cmd_remove(&db, search_id)?;
        }
        Commands::Toggle { search_id } => {
            commands::cmd_toggle(&db, search_id)?;
        }
        Commands::Search {
            query,
            max,
            sort,
            min_price,
            max_price,
            city,
            radius,
            keyword,
            category,
            format,
        } => {
            commands::cmd_search(
                &config, &query, max, &sort, min_price, max_price, city, radius, keyword, category,
                &format,
            )
            .await?;
        }
        Commands::Set { key, value } => {
            commands::cmd_set(&stores(&cli.config), &config, &key, value)?;
        }
        Commands::Get { key } => {
            commands::cmd_get(&stores(&cli.config), &key, RetryPolicy::from_config(&config.api))
                .await?;
        }
        Commands::Llm { action: LlmAction::Test } => {
            commands::cmd_llm_test(&stores(&cli.config), RetryPolicy::from_config(&config.api))
                .await?;
        }
        Commands::Message { pairs, file, browser } => {
            commands::cmd_message(&store, db_path, &pairs, file.as_deref(), browser).await?;
        }
        Commands::Login { browser, timeout } => {
            commands::cmd_login(&store, &config, browser, timeout).await?;
        }
        Commands::Serve { host, port, api_key, timeout } => {
            let api_key =
                secret_or_file(api_key.as_deref(), API_KEY_ENV)?.map(|key| key.expose().to_owned());
            server::serve(
                db_path.to_string(),
                &config,
                host,
                port,
                api_key,
                timeout,
                PathBuf::from(&cli.config),
            )
            .await?;
        }
    }

    Ok(())
}

/// A secret given as a flag or variable, else read from the file named by `<var>_FILE`
fn secret_or_file(given: Option<&str>, var: &str) -> Result<Option<Secret>> {
    given.map_or_else(|| secret_from_env_file(var), |value| Ok(Some(Secret::from(value))))
}

fn stores(config_path: &str) -> commands::Stores {
    let config_path = Path::new(config_path);
    commands::Stores {
        credentials: CredentialStore::beside(config_path),
        settings: SettingsStore::beside(config_path),
    }
}
