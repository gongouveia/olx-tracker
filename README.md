# 🕵️ olx-tracker

[![CI](https://github.com/gongouveia/olx-tracker/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/gongouveia/olx-tracker/actions/workflows/ci.yml)
![Release](https://img.shields.io/github/v/release/nikuscs/olx-tracker)
![License](https://img.shields.io/badge/license-MIT-blue.svg)

**Fast Rust CLI to track OLX.pt listings and get alerts on deals.**

Search products, track price drops, filter by location, and receive notifications via Discord or webhooks when good deals appear.

## Why?

- **Fast** — Native Rust. Searches complete in milliseconds.
- **Location-aware** — Filter by city/region with radius. Auto-resolves city names to OLX location IDs.
- **Deal Detection** — Track searches over time and get notified when prices drop or new listings match your criteria.
- **Notifications** — Discord webhooks, generic webhooks, or run your own alerting.
- **Daemon Mode** — Run in background, checks periodically, alerts automatically.

> **Disclaimer:** This project is for **educational purposes and AI automation research only**.
> The authors are not responsible for any misuse or for any damages resulting from the use of this tool.
> Users are solely responsible for ensuring compliance with applicable laws and the terms of service
> of any websites accessed. This software is provided "as-is" without warranty of any kind.
>
> If you are a rights holder and wish to have this project removed, please [contact me](https://github.com/nikuscs).

> **Note:** This project was partially developed with AI assistance and may contain bugs or unexpected behavior. Use at your own risk.

## Install

```bash
# From source (requires Rust)
cargo install --git https://github.com/nikuscs/olx-tracker

# Or clone and build
git clone https://github.com/nikuscs/olx-tracker
cd olx-tracker
cargo build --release
```

Pre-built binaries available in [Releases](https://github.com/nikuscs/olx-tracker/releases).

## Usage

### Search Listings

```bash
olx-tracker search "iphone 14"
olx-tracker search "macbook" --max 10 --sort cheapest
olx-tracker search "ps5" --min-price 300 --max-price 500
olx-tracker search "nintendo switch" --city "Porto" --radius 30
olx-tracker search "bicicleta" --city "Lisboa" --radius 50 --sort newest
```

**Output:**
```
OLX Search Results: "iphone 14"
================================================================================
  Price    Title                                              Location
--------------------------------------------------------------------------------
  €450     iPhone 14 Pro 128GB como novo                      Porto
  €380     iPhone 14 128GB c/ caixa                           Vila Nova de Gaia
  €520     iPhone 14 Pro Max 256GB                            Lisboa
  
💡 Found 3 listings
```

### Track Searches

Save searches to monitor over time:

```bash
# Add a tracked search
olx-tracker add --name "PS5 Deals" --keyword "ps5" --max-price 400 --city "Porto"

# Add with auto-expire (temporary tracking)
olx-tracker add --name "iPhone temp" --keyword "iphone 15" --days 7

# List all tracked searches
olx-tracker list

# Check for new deals across all tracked searches
olx-tracker deals

# View stats for a specific search
olx-tracker stats --search-id 1

# Toggle search on/off
olx-tracker toggle --search-id 1

# Remove a search
olx-tracker remove --search-id 1
```

### Daemon Mode

Run in background with periodic checks:

```bash
# Start daemon (checks every 15 minutes by default)
olx-tracker daemon

# Custom interval
olx-tracker daemon --interval 30  # Check every 30 minutes

# With Discord notifications
olx-tracker daemon --discord-webhook "https://discord.com/api/webhooks/..."
```

### Notifications

Configure alerts for new listings matching your tracked searches:

```bash
# Discord webhook
olx-tracker daemon --discord-webhook "https://discord.com/api/webhooks/xxx/yyy"

# Generic webhook (POST JSON)
olx-tracker daemon --webhook "https://your-server.com/olx-alerts"
```

**Discord alert example:**
```
🔔 New OLX Listing!
PS5 Console + 2 Controllers
€420 · Porto
https://olx.pt/d/anuncio/...
```

## Options

### Search Filters

| Flag | Description |
|------|-------------|
| `--max` | Max results (default: 20) |
| `--sort` | Sort: newest, cheapest, expensive, relevance |
| `--min-price` | Minimum price (sent to OLX, which excludes listings with no price) |
| `--max-price` | Maximum price (sent to OLX, which excludes listings with no price) |
| `--city` | City/region name (auto-resolved) |
| `--radius` | Radius from city in km |
| `--keyword` | Additional keyword filter |
| `--category` | OLX category ID |

### Output Formats

| Flag | Description |
|------|-------------|
| `--format table` | Human-readable table (default) |
| `--format json` | JSON output for scripts |
| `--format markdown` | Markdown for LLMs/docs |

### Listing Flags

Search results flag listings whose title or description signals:

| Flag | Meaning | Matches (accent-insensitive) |
|------|---------|------------------------------|
| `URGENT` | Seller wants to sell fast | `urgente`, `urgent`, `preciso de vender`, `tem de sair`, `venda rápida`, … |
| `NEW` | Item is unused | `nunca usado`, `selado`, `por estrear`, `sem uso`, `lacrado`, `never used`, `sealed`, … |
| `GREAT` | Item is used but in great condition | `como novo`, `excelente estado`, `ótimo estado`, `muito bom estado`, `impecável`, `semi-novo`, `like new`, … |
| `FIXED` | Price is not negotiable | `não negociável`, `preço fixo`, `sem negociação`, `não aceito propostas`, `não faço desconto`, `fixed price`, … |

Bare `novo` is not matched by `NEW` (`como novo` means used in great condition, so it is `GREAT`),
and plain `bom estado` is not matched by `GREAT`: it is how sellers describe ordinary used items. A
listing that matches both `NEW` and `GREAT` is shown as `NEW` only. An `URGENT`, `NEW` or `GREAT`
phrase preceded by `não`/`not` within two words (`está`/`em` are skipped, so `não está em excelente
estado` counts) is ignored. Bare `negociável` is not matched by `FIXED` (`preço negociável` means
the opposite), nor is `não aceito trocas`, which refuses trades rather than offers; a `não` before a
`FIXED` phrase never cancels it. Flags appear as a column in table output, as `"flags": ["urgent",
"new"]` or `"flags": ["great_condition", "non_negotiable"]` in JSON, and in the details and summary
table of Markdown output.

### Price vs Average

Search results show the average price of the listings shown and, for each listing, how far its
price is from that average: `+12%`, `-8%`, `0%`, or `-` when it has no price. Listings priced at
0 (swaps, giveaways) are left out of the average. Table output adds a `vs avg` column, JSON adds
`avg_price` and a per-item `price_vs_avg_pct`, and Markdown shows both. The average is most
useful when results are similar items: narrow the query or set `--min-price`/`--max-price`
rather than mixing accessories and consoles.

### Clickable IDs

In table output (`search`, `deals`), each listing ID is a terminal hyperlink: Ctrl/Cmd-click it
to open the ad on OLX. This works in terminals that support OSC 8 links, such as Windows
Terminal, the VS Code terminal, iTerm2, GNOME Terminal, Konsole and WezTerm. Links are left out
when output is piped or redirected, and on the legacy Windows console. Set `FORCE_HYPERLINK=1`
to always print them, or `FORCE_HYPERLINK=0` to never print them.

### Daemon Options

| Flag | Description |
|------|-------------|
| `--interval` | Check interval in minutes (default: 15) |
| `--discord-webhook` | Discord webhook URL for alerts |
| `--webhook` | Generic webhook URL |

## Configuration

Tracked searches and history are stored in `~/.config/olx-tracker/`:

```
~/.config/olx-tracker/
├── searches.json     # Tracked searches
├── history.json      # Seen listings (deduplication)
└── config.toml       # Global settings
```

**config.toml:**
```toml
default_city = "Porto"
default_radius = 30
check_interval_minutes = 15
discord_webhook = "https://discord.com/api/webhooks/..."
```

### Your Address

The negotiation messages that offer shipping can say where to send the item. Set it once:

```bash
olx-tracker set olx.my_address "Lisboa"   # an empty value clears it
olx-tracker get olx.my_address            # prints it, or nothing when unset
```

Sellers read this, so a town or area is enough: never your street or door number. It is saved
to `settings.toml` beside the config file, which is gitignored. `get` only reads plain settings.

### Google Chat Webhook

Store the incoming-webhook URL of a Google Chat space (nothing sends to it yet; a later
release wires it into notifications):

```bash
olx-tracker set olx.google_chat      # prompts, so the URL stays out of shell history
olx-tracker set olx.google_chat ""   # clears it
```

The URL must be `https://chat.googleapis.com/v1/spaces/<SPACE>/messages?key=…&token=…`.
Its `key` and `token` let anyone post to the space, so it is saved to `credentials.toml`
beside the config file (owner-only permissions, gitignored), and `get` refuses to print it.

### Retries

Requests to OLX that fail for transient reasons (timeouts, dropped connections,
`408`, `429`, `500`, `502`, `503`, `504`) are retried with exponential backoff and
jitter. Other errors fail immediately. Tune it in the `[api]` section:

```toml
[api]
max_retries = 3            # 0 disables retrying
retry_base_delay_ms = 1000 # doubles on each retry
retry_max_delay_ms = 30000 # cap, also applied to a Retry-After header
```

## Examples

### Find cheap PS5 near Porto

```bash
olx-tracker search "ps5" --max-price 400 --city "Porto" --radius 50 --sort cheapest
```

### Track iPhone deals for a week

```bash
olx-tracker add --name "iPhone deals" --keyword "iphone 15" --max-price 700 --days 7
olx-tracker daemon --discord-webhook "https://discord.com/..."
```

### Export to JSON for processing

```bash
olx-tracker search "macbook" --format json | jq '.[] | select(.price < 800)'
```

### Multiple cities

```bash
olx-tracker search "bicicleta" --city "Porto" --radius 100  # Porto + surrounding
olx-tracker search "bicicleta" --city "Lisboa"              # Lisboa area
```

## How It Works

1. **Search** — Queries OLX.pt API with your filters, retrying transient failures
2. **Parse** — Extracts listings, prices, locations, URLs
3. **Track** — Saves seen listings to avoid duplicate alerts
4. **Notify** — Sends webhooks when new matching listings appear

## Portugal Coverage

Works with all OLX.pt regions:
- Major cities: Lisboa, Porto, Braga, Coimbra, Faro, etc.
- Districts and municipalities
- Radius-based filtering from any location

## Related Projects

- [⚖️ kante-kusta](https://github.com/nikuscs/kante-kusta) - KuantoKusta.pt price comparison CLI
- [🦎 amz-crawler](https://github.com/nikuscs/amz-crawler) - Search Amazon with TLS fingerprinting, compare EU prices

## Before Opening a PR

CI runs only after a merge to `main`, not on pull requests or on demand. Run the same checks locally before asking for review:

```bash
export RUSTFLAGS=-Dwarnings
cargo fmt --all -- --check
cargo clippy --all-targets
cargo test
```

If a run on `main` fails, fix it before the next merge.

## License

MIT
