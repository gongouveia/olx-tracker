# Negotiation conventions

How olx-tracker opens a conversation with a seller to get a lower price. The two Claude skills
[`olx-negotiate`](../.claude/skills/olx-negotiate/SKILL.md) and
[`olx-settle`](../.claude/skills/olx-settle/SKILL.md) follow these rules, and so should anyone
writing such a message by hand.

## Scope: first message only

The tools write **the first message** to a seller, and nothing else. Replies, counter-offers and
arranging the pickup are up to you, in the chat. No tool, skill or daemon answers a seller for
you. Send one first message per ad, and never follow up on an unanswered message.

## Two ways to open

| Skill | Use when | The message |
|---|---|---|
| `olx-negotiate` | You want it cheaper and can wait | Asks if it's available and proposes a lower price |
| `olx-settle` | You want to close fast, at a price you'd pay right now | Makes one firm offer, with something concrete for the seller (pickup today, payment on the spot) |

## Prices

Inputs:

- **P**: asking price.
- **M**: market reference, the `Average price` from `olx-tracker stats --search-id <id>`. Use it
  only when the search has at least 5 listings; otherwise there is no M.
- **C**: your ceiling, the most you would pay. Optional for `olx-negotiate`, required for
  `olx-settle`.

**Rounding:** round offers *down* to a normal-looking number: a multiple of 5 below 100€, of 10
below 1000€, of 50 from 1000€.

**Floor:** never offer below **75% of P**. A lower offer reads as a lowball and gets ignored or
blocked. If C is below that floor, don't send anything: tell the user the gap is too big.

### `olx-negotiate`

1. If M exists and **P ≤ 0.8 × M**, it's already a deal: don't haggle. Ask only whether it's
   available, or offer about 95% of P.
2. Otherwise, target = **0.85 × P**, or **0.9 × M** if that is lower.
3. Offer = the target, raised to the floor if below it, lowered to C if above it, then rounded.

### `olx-settle`

1. If **C ≥ P**, don't haggle: offer the asking price and close ("fico já pelo preço").
2. Otherwise, offer = **C**, or **0.9 × P** if that is lower, then rounded. If that is below
   **80% of P**, it is not a settling offer: use `olx-negotiate` instead.

### Worked example

> P = 825€, M = 700€ (from `stats`), C = 720€
>
> - negotiate: 0.85 × 825 = 701 and 0.9 × 700 = 630 → target 630; floor 619 → **630€**
> - settle: 0.9 × 825 = 742 → min(720, 742) = 720 ≥ 0.8 × 825 = 660 → **720€**

## Writing the message

- **Portuguese of Portugal, polite and formal.** Use the third person with no pronoun
  ("Ainda tem…?", "Pode fazer…?", "o seu anúncio"). Never **tu**, and avoid **você**, which
  sounds abrupt in Portugal. Greet with "Bom dia", "Boa tarde" or "Boa noite" by the time of
  day.
- **Sign off** on a new line with `Cumprimentos, Gonçalo Gouveia`.
- **Very short:** one or two sentences, **at most 160 characters** before the sign-off. No
  emojis, no "Prezado", no life story.
- **Name the item** the way the ad does, short ("a PS5 Slim", not the whole title).
- **Prices as `630€`**, no cents.
- **Start from a template** in each skill's `templates.md`, and fill every `{placeholder}`.
- **Your address** (`olx-tracker set olx.my_address "Lisboa"`) goes only into the shipping
  templates, as "para {morada}". When it isn't set, they leave that part out. It is sent to
  strangers, so a town or area is enough: no street or door number.

### PT-PT, not PT-BR

| Write (PT-PT) | Not (PT-BR) |
|---|---|
| Bom dia / Boa tarde | Oi |
| Ainda tem? Pode fazer? | Você tem? Você pode? |
| estou a ver | estou vendo |
| telemóvel | celular |
| ir buscar | pegar |
| portes | frete |
| fixe | legal |
| sapatilhas | tênis |

## Honesty

Only state what is true and what you confirmed:

- No invented competing offers ("vi mais barato"), defects or urgency.
- Don't promise pickup times or payment methods you won't keep.
- No pressure, no repeated messages, and no second account.
- If the seller says no, that's the end of it.

## Sending

A skill shows the draft and waits for your OK. It then sends it with
`olx-tracker message <ad-url> "<text>"`, which asks once more before clicking send. Where that
command isn't available yet, the skill gives you the text to paste into OLX yourself.
