# Agent rules: secrets

These rules apply to every AI agent working in this repository, and to humans too. Real
credentials in this project are the OLX bearer token, Discord and generic webhook URLs (the URL
*is* the credential), the `serve` API key, and proxy usernames and passwords. `credentials.toml`
holds the stored OLX token, and `.olx-browser-profile/` holds the OLX session cookies of the
`login` window.

## Never read them

- Do not open, `cat`, grep or paste `config.toml`, `.env*`, `credentials*`, `secrets.*`, `*.pem`,
  `*.key` or anything in `.olx-browser-profile/`. Use `config.example.toml` to learn the structure.
  `.claude/settings.json` denies these reads for Claude Code. That is a seatbelt, not a
  guarantee, so follow the rule even where no setting enforces it.
- Do not dump the environment (`env`, `printenv`, `set`) to look for a value.

## Never write them anywhere

- No real secret in code, tests, fixtures, docs, commit messages, PR or issue bodies, review
  comments, logs or tool output. Use obvious placeholders: `test_token`, `test_key`,
  `https://example.com/hook`.
- If a user pastes a secret into the conversation, do not repeat it back, write it to a file,
  save it to memory or send it to another tool. Refer to it by kind ("the bearer token").
- Redact when showing command output that might contain one.

## In code

- Hold every credential in `olx_tracker::Secret`. Its `Debug` prints `Secret([REDACTED])`, and
  it has no `Display` or `Serialize`. Call `.expose()` only where the value goes to the service
  it belongs to.
- A reqwest error prints its request URL. When the URL carries a credential (webhooks), strip it
  with `.map_err(reqwest::Error::without_url)` before adding context.
- Mark auth headers sensitive (`HeaderValue::set_sensitive(true)`).
- Mask URL userinfo with `mask_proxy_credentials` before logging a proxy URL.
- Error messages name the setting (`auth.bearer_token`), never the value.
- Compare API keys with `Secret::matches`, not `==`.
- Never log cookie values or tokens read from the browser in `auth::login`; count them at most.
- Every new credential path gets a test asserting that the value does not appear in
  `format!("{x:?}")` or in the error chain (`format!("{err:?}")`).

## Before committing

- Check `git diff --cached` for anything that looks like a token, key or webhook URL.
- `pre-commit install` once, so gitleaks scans every commit (`.pre-commit-config.yaml`).
- If a secret was committed, **rotate it first**. A later commit that deletes it does not remove
  it from history, and a pushed secret should be treated as public.
