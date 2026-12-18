---
name: olx-settle
description: Write the first message to an OLX seller making one firm offer to close the deal quickly (for example, pick up today, pay on the spot), in short, polite, formal Portuguese of Portugal. Use when the user wants to settle on a price, make a final or firm offer, or buy an OLX item fast at a set price. Only opens the conversation; never replies to a seller.
argument-hint: <ad-url> <max-price>
allowed-tools: Bash(./target/*), Bash(olx-tracker *)
---

# Settle on a price on OLX

Write **one first message** that makes the seller a firm offer they can accept straight away,
with something concrete in return: pickup soon, or payment on the spot. Follow
[docs/negotiation.md](../../../docs/negotiation.md). Never write replies to the seller: after
the first message, the user takes over the chat.

## 1. Gather the numbers and the facts

- **Ad URL**, **item** and **asking price P**: from the user or from tracker output (see the
  `olx-negotiate` skill).
- **Ceiling C**: required, the most the user will pay. Ask for it if it wasn't given.
- **What the user can actually offer:** when they can pick it up (`{quando}`: "hoje",
  "amanhã", "sábado") and how they pay (MB Way, cash). Ask; don't assume. Leave out anything they
  don't confirm.
- **Address**: `olx-tracker get olx.my_address`, used only by the shipping template (S4). If it
  prints nothing, or the command doesn't exist yet, write the message without it.

## 2. Pick the offer

From [docs/negotiation.md](../../../docs/negotiation.md#olx-settle):

1. C ≥ P → no haggling: template S3, at the asking price.
2. Otherwise offer = min(C, 0.9 × P), rounded down (multiples of 5 below 100€, of 10 below
   1000€, of 50 above).
3. If the offer is below 0.8 × P, it is not a settling offer: **stop**, and suggest the
   `olx-negotiate` skill instead.

Show the arithmetic in one line, e.g.
`P 825€, C 720€ → min(720, 742) = 720 ≥ 660 → 720€`.

## 3. Write it

Pick a template from [templates.md](templates.md): S1 with a pickup time, S2 with payment on the
spot, S3 at the asking price, S4 with shipping. Fill every placeholder; `{artigo}` includes its
article ("a PS5 Slim").

Check before showing it:

- [ ] At most 160 characters before the sign-off, one or two sentences
- [ ] Formal: third person, no tu or você; "Bom dia", "Boa tarde" or "Boa noite" by the time
- [ ] Ends with the sign-off on a new line: `Cumprimentos, Gonçalo Gouveia`
- [ ] No PT-BR words (see the table in docs/negotiation.md)
- [ ] The address appears only in a shipping template, and only if `olx.my_address` is set
- [ ] Price written as `720€`
- [ ] Every promise (pickup time, payment) is one the user confirmed
- [ ] No pressure: no "última oportunidade", no deadlines, no competing offers

## 4. Send only with the user's OK

Show the message and the price reasoning, and ask whether to send it. Then:

- If `olx-tracker message` exists (`olx-tracker --help` lists it), run
  `olx-tracker message "<ad-url>" "<message>"`. It asks once more, then opens the ad and
  sends it. It sends at most one message every 2 minutes, so it may wait with a countdown.
- Otherwise, give the message for the user to paste into the OLX chat.

One message per ad. If the seller counters, the reply is the user's to write.

After the seller replies, see
[When to stop](../../../docs/negotiation.md#when-to-stop). If the user pastes the reply and asks
what to do, say whether to stop, settle or continue, and show the matching closing draft (F1–F3)
if there is one. The user sends it by hand: never send it.
