# 🕵️ olx-tracker

[![CI](https://github.com/gongouveia/olx-tracker/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/gongouveia/olx-tracker/actions/workflows/ci.yml)
![License](https://img.shields.io/badge/license-MIT-blue.svg)

**Fast Rust CLI to track OLX.pt listings and get alerts on deals.**

Search products, track price drops, filter by location, and receive notifications via Discord or webhooks when good deals appear.

This is a fork of [nikuscs/olx-tracker](https://github.com/nikuscs/olx-tracker), maintained at
[gongouveia/olx-tracker](https://github.com/gongouveia/olx-tracker). Credit for the original tool
goes to its author; the changes below are this fork's.

## What This Fork Adds

- **Retries** with exponential backoff for transient OLX failures ([#5](https://github.com/gongouveia/olx-tracker/pull/5))
- **Listing flags** `URGENT`, `NEW` ([#6](https://github.com/gongouveia/olx-tracker/pull/6)), `GREAT` ([#23](https://github.com/gongouveia/olx-tracker/pull/23)) and `FIXED` ([#24](https://github.com/gongouveia/olx-tracker/pull/24))
- **Clickable listing IDs** in the terminal ([#8](https://github.com/gongouveia/olx-tracker/pull/8))
- **Price vs average** per listing ([#15](https://github.com/gongouveia/olx-tracker/pull/15))
- **The price range is sent to OLX** instead of filtered locally ([#25](https://github.com/gongouveia/olx-tracker/pull/25))
- **Secrets kept out of logs, errors and git** ([#10](https://github.com/gongouveia/olx-tracker/pull/10))
- **HTTP/1.1 with an honest user agent**, which OLX's CDN serves where it refused the old client, and **paging that follows OLX's links**, so promoted ads no longer skip or repeat listings ([#35](https://github.com/gongouveia/olx-tracker/pull/35))
- **`set` / `get` settings**, including your address and a Google Chat webhook URL ([#17](https://github.com/gongouveia/olx-tracker/pull/17), [#36](https://github.com/gongouveia/olx-tracker/pull/36))

## Why?

- **Fast** — Native Rust. Searches complete in milliseconds.
- **Location-aware** — Filter by city/region with radius. Auto-resolves city names to OLX location IDs.
- **Deal Detection** — Track searches over time and get notified when prices drop or new listings match your criteria.
- **Notifications** — Discord webhooks, generic webhooks, or run your own alerting.
- **Daemon Mode** — Run in background, checks periodically, alerts automatically.
- **HTTP API** — `serve` exposes the same actions over HTTP, optionally behind an API key.

> **Disclaimer:** This project is for **educational purposes and AI automation research only**.
> The authors are not responsible for any misuse or for any damages resulting from the use of this tool.
> Users are solely responsible for ensuring compliance with applicable laws and the terms of service
> of any websites accessed. This software is provided "as-is" without warranty of any kind.
>
> If you are a rights holder and wish to have this project removed, please [contact the fork's maintainer](https://github.com/gongouveia).

> **Note:** This project was partially developed with AI assistance and may contain bugs or unexpected behavior. Use at your own risk.

## Install

```bash
# From source (requires Rust)
cargo install --git https://github.com/gongouveia/olx-tracker

# Or clone and build
git clone https://github.com/gongouveia/olx-tracker
cd olx-tracker
cargo build --release
```

This fork has not published a release yet, so build from source, or run it with Docker (see
[Run with Docker](#run-with-docker)).

## Run with Docker

`docker compose up -d` builds the image and starts two services that share one volume:

- **`daemon`** runs `olx-tracker daemon`, checking your tracked searches every 30 minutes.
- **`web`** runs `olx-tracker serve`, the HTTP API and campaign UI, at <http://127.0.0.1:8080/>.

```bash
git clone https://github.com/gongouveia/olx-tracker
cd olx-tracker
docker compose up -d                                  # build and start both services
docker compose run --rm daemon search "ps5"           # one-off commands go through the daemon service
docker compose run --rm daemon add --name "PS5" --keyword "ps5" --max-price 350
docker compose logs -f daemon                         # follow the daemon's log
docker compose down                                   # stop (the data volume stays)
```

The image is a multi-stage build: a Rust build stage and a `debian:trixie-slim` runtime holding
only the binary and CA certificates. It runs as the unprivileged `olx` user, and its healthcheck
probes `serve`'s `/health`. Settings that compose reads from the shell or a `.env` file:

| Variable | Default | What it sets |
|----------|---------|--------------|
| `OLX_TRACKER_CONFIG` | `./config.docker.toml` | Config file mounted read-only as `/data/config.toml` |
| `OLX_TRACKER_INTERVAL` | `30` | Daemon check interval, in minutes |
| `OLX_TRACKER_PORT` | `8080` | Host port of the web UI (always on `127.0.0.1`) |
| `RUST_LOG` | `info` | Log level, e.g. `debug` or `olx_tracker=debug` |

### Where the data lives

Everything is in the `olx-data` volume, mounted at `/data` in both containers:

```
/data/
├── config.toml        # your config, mounted read-only from the host
├── olx-tracker.db     # SQLite in WAL mode, so the daemon writes while the UI reads
├── settings.toml      # plain settings written by `set`
└── credentials.toml   # secrets written by `set`
```

The tracker keeps `settings.toml` and `credentials.toml` beside its config file, which is why the
config is mounted into the volume. Start from [`config.docker.toml`](config.docker.toml): copy it
to `config.toml`, edit it, and set `OLX_TRACKER_CONFIG=./config.toml`.

Back up the volume (the volume's full name has your project folder as a prefix, see
`docker volume ls`):

```bash
docker run --rm -v olx-tracker_olx-data:/data -v "$PWD":/backup debian:trixie-slim \
  tar czf /backup/olx-data.tgz -C /data .
```

To update, pull the new code and rebuild: `git pull && docker compose up -d --build`.

### Secrets

Secrets never go in the image, the compose file or `config.toml`. Two ways in:

1. **`set`, into the volume.** Each is prompted, so it stays out of shell history:

   ```bash
   docker compose run --rm daemon set olx.access_token
   docker compose run --rm daemon set olx.google_chat
   docker compose run --rm daemon set llm.api_key
   ```

2. **Docker secrets, or any file, through `_FILE` variables.** `OLX_DISCORD_WEBHOOK_FILE`,
   `OLX_WEBHOOK_FILE` and `API_KEY_FILE` name a file holding the value; the plain variable or
   flag wins when both are set. In a `docker-compose.override.yml`:

   ```yaml
   services:
     daemon:
       environment:
         OLX_DISCORD_WEBHOOK_FILE: /run/secrets/discord_webhook
       secrets: [discord_webhook]
   secrets:
     discord_webhook:
       file: ./discord_webhook.txt   # keep it out of git
   ```

### OLX login in a container

`olx-tracker login` opens a browser window, which a container does not have. Get the token on
the host instead, then store it in the volume:

1. Run `olx-tracker login` on the host (a local build), or sign in at olx.pt and copy the bearer
   token from your browser's developer tools.
2. `docker compose run --rm daemon set olx.access_token` and paste it at the prompt.

Tokens last about 20 minutes, so repeat this when you need account features. The UI's **Send**
button also drives a browser, so it does not work in the container: copy the draft into OLX
yourself.

### Exposing the UI

Compose publishes the UI on `127.0.0.1` only, because it holds your OLX token and can message
sellers. Inside the container `serve` listens on `0.0.0.0` (the image sets `OLX_TRACKER_HOST`),
which the port mapping needs. For remote access, put a reverse proxy with authentication (and
TLS) in front, and also set an API key with `API_KEY_FILE`. Keep the proxy passing the original
`Host` header, or the UI refuses form posts as cross-site.

**OLX may block datacenter IPs.** The container does not change how OLX's CDN treats the client
(see [Known Limitations](#known-limitations)); searches from a VPS can be refused more often than
from a home connection.

## Usage

### Search Listings

```bash
olx-tracker search "iphone 14"
olx-tracker search "macbook" --max 10 --sort cheapest
olx-tracker search "ps5" --min-price 300 --max-price 500
olx-tracker search "nintendo switch" --city "Braga" --radius 30
olx-tracker search "bicicleta" --city "Lisboa" --radius 50 --sort newest
olx-tracker search "ps5" --keyword "slim" --format json
```

`--city` has known problems, so check the location of the results: see
[Portugal Coverage](#portugal-coverage).

**Output** (a real search; in a terminal that supports links, each ID opens the ad):
```
Found 4 result(s) for 'iphone 14' (sorted by relevance):
Average price: 398.50 €

ID         Title                                         Price        vs avg   Location             Flags
--------------------------------------------------------------------------------------------------------------
676093380  Iphone 14 pro 512 GB                          450.00 €     +13%     Algueirão-Mem M...
675758063  iPhone 12 Pro Max 256Gb, Bateria 100% (6...   295.00 €     -26%     Santo António d...   GREAT FIXED
672884135  IPHONE 14 PLUS 128GB  ( usado )               399.00 €     0%       Rebordosa, Porto     GREAT
675761613  iPhone 14 pro max                             450.00 €     +13%     Parque das Naçõ...

URLs:
  676093380 - https://www.olx.pt/d/anuncio/iphone-14-pro-512-gb-IDJKOLV.html
  ...
```

### Track Searches

Save searches to monitor over time:

```bash
# Add a tracked search
olx-tracker add --name "PS5 Deals" --keyword "ps5" --max-price 400

# Add with auto-expire (temporary tracking)
olx-tracker add --name "iPhone temp" --keyword "iphone 15" --days 7

# List all tracked searches
olx-tracker list

# Fetch new listings for every active tracked search (or one, with --search-id)
olx-tracker run

# Show deals: listings below the average price or at the target price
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
# Start daemon (checks every 30 minutes by default)
olx-tracker daemon

# Custom interval
olx-tracker daemon --interval 15  # Check every 15 minutes

# With Discord notifications (a global option, so it goes before the command)
olx-tracker --discord "https://discord.com/api/webhooks/..." daemon
```

### HTTP Server

```bash
olx-tracker serve --port 8080 --api-key "$OLX_API_KEY"
```

It binds to `127.0.0.1` by default (`--host` / `OLX_TRACKER_HOST`, `--port` /
`OLX_TRACKER_PORT`). Without `--api-key` (or `API_KEY`, or `API_KEY_FILE` naming a file that holds
it) no authentication is required, so do not expose it beyond your machine without one.

#### Campaign UI (first version)

Open `http://127.0.0.1:8080/` in a browser while `serve` runs. The UI is server-rendered (askama
templates and htmx, vendored and embedded in the binary; no JavaScript build step). It is
unofficial and not affiliated with OLX.

- **New campaign** asks, step by step, for the product, price range, place, intent (discount or
  deal) and ceiling, shows how many listings OLX has right now, and saves a running campaign or a
  draft. The tracked search runs one check when a campaign is launched.
- **Opportunities** on a campaign page are filterable with chips (URGENT, NEW, GREAT, below
  average, hide FIXED), a price range and a sort. The list refreshes every 30 seconds.
- **Draft message** writes a PT-PT first message with the price rules from the negotiation
  conventions. Nothing is sent: copy the text and paste it into OLX yourself.
- **Settings** hold your town or area, radius, pickup and shipping, tone, sign-off and ranked
  payment methods in `settings.toml`, next to `olx.my_address`.

With `--api-key` set, the UI asks for the key once and keeps it in an HttpOnly, SameSite=Strict
cookie. The UI refuses cross-site form posts.

### Notifications

Configure alerts for new listings matching your tracked searches. Webhooks are global options
(or environment variables), so they go before the command:

```bash
# Discord webhook
olx-tracker --discord "https://discord.com/api/webhooks/xxx/yyy" daemon

# Generic webhook (POST JSON)
olx-tracker --webhook "https://your-server.com/olx-alerts" daemon

# Choose what to be told about
olx-tracker --discord "https://discord.com/api/webhooks/xxx/yyy" --notify-new --notify-deals daemon
```

`OLX_DISCORD_WEBHOOK` and `OLX_WEBHOOK` set the same values without putting the URL on the
command line. `OLX_DISCORD_WEBHOOK_FILE` and `OLX_WEBHOOK_FILE` read it from a file instead, such
as a Docker secret.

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
| `--keyword` | Additional keyword that must appear in the title (filtered locally) |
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
| `--interval` | Check interval in minutes (default: 30, or `OLX_TRACKER_INTERVAL`) |
| `--max-results` | Maximum results per search (default: 100) |

### Global Options

These go before the command (`olx-tracker --discord URL daemon`), and most can be set by
environment variable instead:

| Flag | Environment | Description |
|------|-------------|-------------|
| `-c`, `--config` | | Config file (default: `config.toml`) |
| `-d`, `--db` | `OLX_TRACKER_DB` | SQLite database file |
| `--country` | `OLX_COUNTRY` | OLX country: pt, pl, ua, ro, bg, kz, uz |
| `--discord` | `OLX_DISCORD_WEBHOOK` | Discord webhook URL |
| `--webhook` | `OLX_WEBHOOK` | Generic webhook URL |
| `--deal-threshold` | `OLX_DEAL_THRESHOLD` | Percentage below the average that counts as a deal |
| `--target-price` | `OLX_TARGET_PRICE` | Any listing at or below this price is a deal |
| | `OLX_DISCORD_WEBHOOK_FILE`, `OLX_WEBHOOK_FILE` | File holding the webhook URL (Docker secrets) |
| `--notify-new`, `--notify-drops`, `--notify-deals` | | What to notify about |
| `--proxy` | | `socks5://host:port` or `http://host:port` |
| `--user-agent` | | Custom user agent, sent as given |

## Negotiating

Two Claude Code skills write the **first message** to a seller, in short, polite, formal
Portuguese of Portugal, with a price worked out from the asking price, the search's average (`stats`) and your
ceiling:

- `/olx-negotiate <ad-url> [max-price]` asks if it's available and proposes a lower price.
- `/olx-settle <ad-url> <max-price>` makes one firm offer to close quickly.

They only open the conversation: replies are yours. Rules and templates are in
[docs/negotiation.md](docs/negotiation.md).

## Configuration

Everything lives in the directory you run the tool from, unless you point elsewhere:

```
./
├── config.toml        # settings (-c/--config); optional, see config.example.toml
├── olx_tracker.db     # SQLite: tracked searches, seen listings, price history
├── settings.toml      # plain settings written by `set` (gitignored)
└── credentials.toml   # secret settings written by `set`, owner-only (gitignored)
```

Copy [`config.example.toml`](config.example.toml) to `config.toml` to start. Its sections are
`[api]` (country, base URL, user agent, request delay, retries), `[proxy]`, `[notifications]`,
`[deals]` and `[database]` (the database path). Command-line options override the file.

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

### AI model (optional, OpenRouter)

Connect one [OpenRouter](https://openrouter.ai) API key to reach Claude, OpenAI and other
providers through a single API (nothing uses it yet; the chat UI and message drafts will):

```bash
olx-tracker set llm.api_key               # prompts, so the key stays out of shell history
olx-tracker set llm.provider anthropic    # or openai, google, mistral, … (an OpenRouter prefix)
olx-tracker get llm.model                 # e.g. "anthropic/claude-haiku-5.5 (auto, cheapest)"
olx-tracker set llm.model openai/gpt-5-nano   # optional pin; "" goes back to auto
olx-tracker llm test                      # one tiny request: prints "Connected: <model>"
olx-tracker set llm.api_key ""            # disconnects
```

The key must start with `sk-or-`. It is saved to `credentials.toml` (owner-only, gitignored)
and `get` refuses to print it; the provider and pinned model go to `settings.toml`.
Without a pin, the provider's cheapest text chat model is picked from OpenRouter's model
list (by prompt + completion price, newest on a tie; `:free`, `:batch`, preview, beta and
experimental variants are skipped). The list is cached for 24 hours in `llm_models.json`
next to `settings.toml`; if it can't be fetched, a built-in default per provider is used
(`anthropic/claude-haiku-5.5`, `openai/gpt-5-nano`).

The same setup is in the web UI (`olx-tracker serve`) under **Settings → Connections → AI
model**: save a key (only `sk-or-…abcd` is shown afterwards, never the key), pick a provider,
see the auto-selected model or change it, press **Test** for one tiny request, or
**Disconnect** to delete the key. There you can also set an optional **monthly cap** in € or
requests. Usage is counted in `llm_usage.json` next to `settings.toml`, with the cost estimated
from the token counts OpenRouter returns and the cached model prices (converted from US dollars
at a fixed rough rate). At the cap every LLM request is refused until the next month (UTC) or a
higher cap, and the chat keeps using its guided steps. OpenRouter's own credit limit on the key
works as a hard stop too.

### OLX Access Token

Search is public, so no token is needed to track listings. For features tied to your account,
give the tracker a token one of two ways:

```bash
# 1. Sign in by hand in a browser window the tracker opens; it picks up the token itself
olx-tracker login

# 2. Paste a token copied from your browser's developer tools (prompted, so it stays
#    out of shell history)
olx-tracker set olx.access_token
```

`login` opens Chrome, Edge or Chromium (or the one given with `--browser` / `OLX_BROWSER`)
on the OLX login page, using its own profile in `.olx-browser-profile/`. You type your username
and password there yourself; the tracker never sees them. Once OLX issues a token, the tracker
saves it and closes the window. The profile keeps you signed in, so running `login` again later
usually fetches a fresh token without asking for your password.

The token is saved to `credentials.toml` beside the config file. OLX tokens last about 20
minutes; once one expires the tracker stops sending it and keeps searching without it, so run
`login` again when you need account features. A running `daemon` or `serve` picks up a new
token without a restart. `[auth] bearer_token` in `config.toml` takes precedence over the saved
token.

Both `credentials.toml` and `.olx-browser-profile/` hold credentials and are gitignored: never
commit or share them.

### Message a Seller

```bash
olx-tracker login     # once, so the browser window is signed in
olx-tracker message "https://www.olx.pt/d/anuncio/..." "Olá! Ainda está disponível?"

# Several ads: pairs of link and message, or a file of `url<TAB>text` lines
olx-tracker message "<url1>" "<text1>" "<url2>" "<text2>"
olx-tracker message --file messages.tsv
```

`message` first shows each message and asks `Send it to the seller? [y/N]`; only messages you
answer `y` to are queued. It then sends them in order, in the foreground: for each it opens the
ad in the same browser window as `login`, clicks the chat button, types your text, sends it,
checks that OLX took it and closes the window.

At most one message goes every 2 minutes, across every `olx-tracker` process and the web UI: the
time of the last message is kept in the database, so a message started too soon waits with a
countdown (`Next message in 1:23…`). Each ad gets one message: a second one for the same ad, in
the same command or later, is skipped with a warning. A failed send doesn't stop the rest. Press
Ctrl+C, or close the browser window, and nothing else is sent; the summary lists what went and
what didn't. The daemon never messages sellers.

In the web UI, pressing **Send to seller** while another message went less than 2 minutes ago
queues that draft instead. The draft and a **Waiting to send** list on the campaign page show a
countdown and a **Cancel** button. Queued messages are kept in memory: if `serve` stops, they are
not sent.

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

### Find cheap PS5 near Braga

```bash
olx-tracker search "ps5" --max-price 400 --city "Braga" --radius 50 --sort cheapest
```

### Track iPhone deals for a week

```bash
olx-tracker add --name "iPhone deals" --keyword "iphone 15" --max-price 700 --days 7
olx-tracker --discord "https://discord.com/..." daemon
```

### Export to JSON for processing

```bash
olx-tracker search "macbook" --format json | jq '.items[] | select(.price < 800)'
```

### Multiple cities

```bash
olx-tracker search "bicicleta" --city "Braga" --radius 100  # Braga + surrounding
olx-tracker search "bicicleta" --city "Lisboa"              # Lisboa area
```

## How It Works

1. **Search** — Queries the OLX.pt API. OLX applies the query, the price range, the sort and the
   location (a city ID, plus `distance` with `--radius`). The tool follows OLX's paging links,
   drops repeated and promoted duplicates, and retries transient failures.
2. **Filter** — `--keyword` is checked locally against each title. Tracked searches with a city
   also apply a local location check (see below).
3. **Describe** — Each listing gets its flags (`URGENT`, `NEW`, `GREAT`, `FIXED`) and its price
   against the average of the results.
4. **Track** — `run` and `daemon` save listings and prices to the database, so they can tell new
   listings, price drops and deals.
5. **Notify** — Sends webhooks when new matching listings, drops or deals appear.

## Portugal Coverage

The tool searches all of OLX.pt, but `--city` does not yet do what its name says
([#12](https://github.com/gongouveia/olx-tracker/issues/12)):

- **A district name picks one place inside it.** OLX has no city called "Porto", so `--city Porto`
  takes the first place in the Porto district (Rio Tinto, a parish of Gondomar) and searches only
  there: 92 `ps5` listings instead of 2,046. "Coimbra" resolves to the city-centre parish.
- **Tracked searches with a city keep only listings whose location name equals it.** OLX names
  listing locations by parish, so a tracked search for "Porto" can find nothing.
- **An unknown name silently picks the first suggestion** instead of failing.

Until #12 lands, check the location column of the results, and prefer a search without
`--city` when the area is a district.

## Known Limitations

- **OLX may block the client again.** OLX's CDN refused the tool's former HTTP/2 client with a
  `403` while `curl` got through; #35 switched to HTTP/1.1 with an honest user agent, which is
  served. If searches start failing with `403` again, point `[api] base_url` at a saved
  response to keep working offline:

  ```bash
  # serve saved API JSON from a folder
  python -m http.server 8000
  ```

  ```toml
  [api]
  base_url = "http://127.0.0.1:8000/offers.json"
  ```

- **At most 1,000 results per search.** OLX stops paging at 1,000 (`total_elements`), even when
  it reports more matches. Narrow the query, the price range or the place to see the rest.
- **Pages are bigger than `limit`.** OLX adds about 15 promoted ads to each page of 50. The tool
  counts only unique listings toward `--max`, so a promoted ad that also appears in its normal
  position is shown once.
- **Location filtering** is unreliable until #12 is fixed (see above).
- **Notifications go to Discord and generic webhooks.** The Google Chat URL can be stored, but
  nothing sends to it yet.

## Upstream Author's Related Projects

- [⚖️ kante-kusta](https://github.com/nikuscs/kante-kusta) - KuantoKusta.pt price comparison CLI
- [🦎 amz-crawler](https://github.com/nikuscs/amz-crawler) - Search Amazon with TLS fingerprinting, compare EU prices

## Contributing

Work happens on a branch and reaches `main` through a pull request. `main` is protected and needs
the code owner's approval (see [CODEOWNERS](.github/CODEOWNERS)).

CI runs `cargo check`, `cargo fmt --check`, `cargo clippy --all-targets` and `cargo test` with
`RUSTFLAGS=-Dwarnings`, but only after a merge to `main`, not on pull requests or on demand. Run
the same checks, and the tests, locally before asking for review:

```bash
export RUSTFLAGS=-Dwarnings
cargo fmt --all -- --check
cargo clippy --all-targets
cargo test
```

If a run on `main` fails, fix it before the next merge.

## License

MIT
