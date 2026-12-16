# Templates: open a negotiation (PT-PT, formal)

Placeholders:

- `{Saudação}`: "Bom dia" before 13h, "Boa tarde" from 13h to 20h, "Boa noite" after 20h.
- `{artigo}` includes its article: "a PS5 Slim", "o iPhone 13", "as sapatilhas Nike". Keep it
  short, as the ad names it. "d{artigo}" then gives "da", "do" or "das".
- `{oferta}`: a whole number of euros.
- `{morada}`: from `olx-tracker get olx.my_address`. Only N4 uses it; without an address, drop
  " para {morada}".

| # | When | Message |
|---|---|---|
| N1 | Default | {Saudação}, vi o seu anúncio d{artigo}. Ainda está disponível? Pode fazer por {oferta}€? |
| N2 | Shortest | {Saudação}, ainda tem {artigo}? Aceita {oferta}€? |
| N3 | You can pick it up | {Saudação}, ainda tem {artigo}? Pode fazer por {oferta}€? Posso ir buscar a {local}. |
| N4 | Needs shipping | {Saudação}, ainda tem {artigo}? Pode fazer {oferta}€ com portes incluídos para {morada}? |
| N5 | Already a good price | {Saudação}, vi o seu anúncio d{artigo}. Ainda está disponível? |

Every message ends with the sign-off on a new line:

```text
Cumprimentos, Gonçalo Gouveia
```

## Filled in

No market average for these except the PS5 (M = 700€), and no ceiling. Address set to
"Lisboa".

| Ad | Offer | Message (before the sign-off) |
|---|---|---|
| a PS5 Slim, 825€ | 630€ | Boa tarde, vi o seu anúncio da PS5 Slim. Ainda está disponível? Pode fazer por 630€? |
| o iPhone 13, 420€ | 350€ | Boa tarde, ainda tem o iPhone 13? Aceita 350€? |
| a bicicleta, 150€, Porto | 120€ | Bom dia, ainda tem a bicicleta? Pode fazer por 120€? Posso ir buscar ao Porto. |
| as sapatilhas, 60€ | 50€ | Boa noite, ainda tem as sapatilhas? Pode fazer 50€ com portes incluídos para Lisboa? |

"a {local}" becomes "ao Porto", "a Lisboa" or "a Braga": fix the contraction when filling it.

The whole first message, as sent:

```text
Boa tarde, vi o seu anúncio da PS5 Slim. Ainda está disponível? Pode fazer por 630€?
Cumprimentos, Gonçalo Gouveia
```
