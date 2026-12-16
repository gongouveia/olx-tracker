# Templates: settle on a price (PT-PT, formal)

Placeholders:

- `{Saudação}`: "Bom dia" before 13h, "Boa tarde" from 13h to 20h, "Boa noite" after 20h.
- `{artigo}` includes its article: "a PS5 Slim", "o iPhone 13". "n{artigo}" then gives "na",
  "no" or "nas".
- `{oferta}`: a whole number of euros.
- `{quando}`: a pickup time the user confirmed: "hoje", "amanhã", "sábado de manhã".
- `{morada}`: from `olx-tracker get olx.my_address`. Only S4 uses it; without an address, drop
  " para {morada}".

| # | When | Message |
|---|---|---|
| S1 | You can pick it up soon | {Saudação}, ainda tem {artigo}? Se aceitar {oferta}€, fico com o artigo e vou buscar {quando}. |
| S2 | You pay on the spot | {Saudação}, tenho interesse n{artigo}. Ofereço {oferta}€, com pagamento na hora por MB Way. |
| S3 | Asking price is within your ceiling | {Saudação}, ainda tem {artigo}? Fico com o artigo pelo preço do anúncio e posso ir buscar {quando}. |
| S4 | Needs shipping | {Saudação}, ainda tem {artigo}? Ofereço {oferta}€ com portes incluídos para {morada}, com pagamento por MB Way. |

In S2 and S4, swap "por MB Way" for "em dinheiro" if that is how the user pays. Drop it if they
haven't said.

Every message ends with the sign-off on a new line:

```text
Cumprimentos, Gonçalo Gouveia
```

## Filled in

Address set to "Lisboa".

| Ad | Ceiling | Offer | Message (before the sign-off) |
|---|---|---|---|
| a PS5 Slim, 825€ | 720€ | 720€ | Boa tarde, ainda tem a PS5 Slim? Se aceitar 720€, fico com o artigo e vou buscar amanhã. |
| o iPhone 13, 420€ | 400€ | 370€ | Boa tarde, tenho interesse no iPhone 13. Ofereço 370€, com pagamento na hora por MB Way. |
| a bicicleta, 150€ | 150€ | 150€ | Bom dia, ainda tem a bicicleta? Fico com o artigo pelo preço do anúncio e posso ir buscar hoje. |
| as sapatilhas, 60€ | 55€ | 50€ | Boa noite, ainda tem as sapatilhas? Ofereço 50€ com portes incluídos para Lisboa, com pagamento por MB Way. |

The iPhone offer is 370€, not the 400€ ceiling: 0.9 × 420 = 378 caps it, rounded down. Don't
offer more than you need to.

The whole first message, as sent:

```text
Boa tarde, ainda tem a PS5 Slim? Se aceitar 720€, fico com o artigo e vou buscar amanhã.
Cumprimentos, Gonçalo Gouveia
```
