---
name: olx-negotiate
description: Write the first message to an OLX seller asking if the item is still available and proposing a lower price, in short, polite, formal Portuguese of Portugal. Use when the user wants to start a conversation with a seller, ask for a discount, haggle, or negotiate a lower price on an OLX ad. Only opens the conversation; never replies to a seller.
argument-hint: <ad-url> [max-price]
allowed-tools: Bash(./target/*), Bash(olx-tracker *)
---

# Open a negotiation on OLX

Write **one first message** to the seller of one ad: is it still available, and would they take
a lower price. Follow [docs/negotiation.md](../../../docs/negotiation.md); this skill is the
step-by-step for it. Never write replies to the seller: after the first message, the user takes
over the chat.

## 1. Gather the numbers

- **Ad URL**, **item** and **asking price P**: from the user, or from tracker output
  (`olx-tracker deals`, or `olx-tracker search "<query>" --format json` for `title`, `price` and
  `url`).
- **Market reference M**: if the ad belongs to a tracked search, run
  `olx-tracker stats --search-id <id>` and take `Average price`, but only if `Total listings` is
  at least 5.
- **Ceiling C**: the second argument, if given. Don't invent one.
- **Address**: `olx-tracker get olx.my_address`, used only by the shipping template. If it
  prints nothing, or the command doesn't exist yet, write the message without it.

## 2. Pick the offer

From [docs/negotiation.md](../../../docs/negotiation.md#olx-negotiate):

1. M exists and P ≤ 0.8 × M → already a deal: use template N5 (availability only), or offer
   about 95% of P.
2. Otherwise target = min(0.85 × P, 0.9 × M).
3. Raise it to the floor 0.75 × P if below; lower it to C if above.
4. If C is below the floor, **stop**: tell the user the gap is too big and send nothing.
5. Round down: multiples of 5 below 100€, of 10 below 1000€, of 50 above.

Show the arithmetic in one line, e.g. `P 825€, M 700€ → min(701, 630) = 630 ≥ floor 619 → 630€`.

## 3. Write it

Pick a template from [templates.md](templates.md) and fill every placeholder:

- N3 if the user can pick it up, N4 for shipping, N1 or N2 otherwise.
- `{artigo}` includes its article ("a PS5 Slim", "o iPhone 13", "as sapatilhas"), so
  "d{artigo}" gives "da", "do" or "das" correctly.

Check before showing it:

- [ ] At most 160 characters before the sign-off, one or two sentences
- [ ] Formal: third person, no tu or você; "Bom dia", "Boa tarde" or "Boa noite" by the time
- [ ] Ends with the sign-off on a new line: `Cumprimentos, Gonçalo Gouveia`
- [ ] No PT-BR words (see the table in docs/negotiation.md)
- [ ] The address appears only in a shipping template, and only if `olx.my_address` is set
- [ ] Price written as `630€`
- [ ] Says nothing untrue: no competing offers, defects or urgency the user didn't confirm

## 4. Send only with the user's OK

Show the message and the price reasoning, and ask whether to send it. Then:

- If `olx-tracker message` exists (`olx-tracker --help` lists it), run
  `olx-tracker message "<ad-url>" "<message>"`. It asks once more, then opens the ad and
  sends it. It sends at most one message every 2 minutes, so it may wait with a countdown.
- Otherwise, give the message for the user to paste into the OLX chat.

One message per ad. If the user wants to follow up on an unanswered message, or to answer the
seller, say that's outside this skill and theirs to write.

After the seller replies, see
[When to stop](../../../docs/negotiation.md#when-to-stop). If the user pastes the reply and asks
what to do, say whether to stop, settle or continue, and show the matching closing draft (F1–F3)
if there is one. The user sends it by hand: never send it.
