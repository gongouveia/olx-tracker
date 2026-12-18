# Negotiation conventions

How olx-tracker opens a conversation with a seller to get a lower price. The two Claude skills
[`olx-negotiate`](../.claude/skills/olx-negotiate/SKILL.md) and
[`olx-settle`](../.claude/skills/olx-settle/SKILL.md) follow these rules, and so should anyone
writing such a message by hand.

## Scope: first message only

The tools write **the first message** to a seller, and nothing else. Replies, counter-offers and
arranging the pickup are up to you, in the chat. No tool, skill or daemon answers a seller for
you. Send one first message per ad, and never follow up on an unanswered message.

The closing drafts F1–F3 in [When to stop](#when-to-stop) are no exception: you send them by
hand. A skill may show the matching draft when you paste a seller's reply and ask what to do,
but it never sends it.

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
`olx-tracker message <ad-url> "<text>"`, which asks once more before sending and sends at most
one message every 2 minutes. Where that command isn't available yet, the skill gives you the text
to paste into OLX yourself.

## Drafts in the web UI

The **Draft message** button in `serve` builds the first message from the rules above, your
**Settings** and the listing. **Send** rebuilds it the same way, so what you see is what goes out.

1. **Price**: FIXED listings and listings already at or below 0.8 × M only ask whether the item
   is available. A Deal campaign settles within C; otherwise the offer follows `olx-negotiate`.
2. **Pickup** is offered only when pickup is on in Settings, the listing's town is your town
   (case and accents ignored, and only the part of your town before a comma), and the seller
   doesn't say they ship only ("só envio", "não entrego em mão"). Listings don't carry a
   distance yet (#12), so your radius isn't used: a listing in another town, or with no town,
   gets no pickup offer.
3. **Shipping** is offered when pickup isn't, shipping is on, and the seller doesn't say pickup
   only ("só levantamento", "não envio", "não faço envios", "entrega apenas em mão"). Your town
   goes in as "para {morada}". Otherwise the draft offers neither.
4. **One benefit at most**: "hoje" for an URGENT listing you can pick up; otherwise your
   best-ranked payment that fits: cash or MB WAY with pickup, a transfer or OLX Pay with
   shipping.
5. **160 characters**: the draft names the item by the ad's title up to its first comma or
   dash, without a leading "Vendo" and without the seller's terms ("urgente", "preço fixo", "só
   levantamento"). If it's too long, it drops, in this order: the payment, the pickup detail
   (town, "hoje" or the shipping address), the item name down to its model (its first three
   words), then the item name.
6. **Why**: one line under the draft lists the template, what was used or left out and why, the
   price arithmetic, and anything dropped to fit.

The seller's own words are read from the **title only**: the database doesn't keep
descriptions yet.

## When to stop

Once the seller replies, sort the reply into one of three outcomes: **stop**, **settle** or
**continue**.

### Stop: end the conversation

| Seller's reply | Typical wording | Why stop | What to do |
|---|---|---|---|
| Firm refusal or fixed price | "preço fixo", "não negociável", "preço firme", "não baixo", "é o preço" | The seller said no ([Honesty](#honesty)) | Optional close F1, or buy at the asking price if it is ≤ C |
| Sold or reserved | "já vendi", "está reservado", "já não tenho" | Nothing left to buy | Close F2, or say nothing |
| Counter-offer above C | "faço por 780€" with C = 720€ | Going on means paying more than C, or pushing | Close F3, which states your price once. No second offer |
| Second counter still above C | The seller repeats or barely moves | Two rounds without a deal | Stop without a message |
| Rude reply, or a request to stop | insults, "não me chateie", "não insista" | Clear signal | Stop without a message. Don't reply |
| No reply | No answer within 48 h | No follow-ups ([Scope](#scope-first-message-only)) | Nothing. Don't send a second message |
| **Scam signals** | Payment through a link, "MB Way para confirmar", a deposit before you see the item, a courier or "OLX Entregas" link sent in the chat, asking for your phone, email, NIF or card details, moving to WhatsApp before any deal | Fraud risk, not a negotiation | Stop **without a message**, and report the ad in OLX |

### Settle: close the deal

| Seller's reply | Typical wording | What to do |
|---|---|---|
| Accepts your offer | "pode ser", "aceito", "combinado" | Arrange pickup or shipping. Don't haggle further |
| Counter-offer ≤ C | "faço por 700€" with C = 720€ | Accept it. Don't try to squeeze out a few euros more |

### Continue

| Seller's reply | Typical wording | What to do |
|---|---|---|
| Open to an offer, but names no price | "faça uma proposta", "quanto oferece?" | One offer, worked out as in [Prices](#prices) |
| A question about pickup, shipping or the item | "é para levantar onde?" | Answer it truthfully |

### Limits

- **At most two rounds of offers** per ad: the opening offer and one more. After that, stop or
  settle.
- **Never go above C**, and never make a new offer after the seller has refused.
- **Never restart a conversation you stopped**, even if the price drops later. Only a new ad
  opens a new conversation, and a relisting is the same ad.

### Closing drafts

You send these by hand, after reading the reply. No tool or skill sends them. They follow
[Writing the message](#writing-the-message): `{Saudação}` by the time of day, at most 160
characters before the sign-off, and the sign-off on a new line.

| # | When | Message |
|---|---|---|
| F1 | Firm refusal | {Saudação}, compreendo. Obrigado pela resposta e boa sorte com a venda. |
| F2 | Sold or reserved | {Saudação}, obrigado pelo aviso. Boa continuação. |
| F3 | Counter-offer above C | {Saudação}, agradeço, mas o máximo que consigo é {oferta}€. Se mudar de ideias, avise. Obrigado. |

F3 is the only close that names a price, and `{oferta}` is at most C. It is stated **once**:
after it, the next step is the seller's, and you don't send another message.

```text
Boa tarde, agradeço, mas o máximo que consigo é 720€. Se mudar de ideias, avise. Obrigado.
Cumprimentos, Gonçalo Gouveia
```
