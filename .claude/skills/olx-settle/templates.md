# Templates: settle on a price (PT-PT, informal)

`{artigo}` includes its article: "a PS5 Slim", "o iPhone 13". `{oferta}` is a whole number of
euros. `{quando}` is a pickup time the user confirmed: "hoje", "amanhã", "sábado de manhã".

| # | When | Message |
|---|---|---|
| S1 | You can pick it up soon | Olá! Ainda tens {artigo}? Por {oferta}€ fico já, vou buscar {quando}. |
| S2 | You pay on the spot | Olá, boa tarde! Interessa-me {artigo}. Dou {oferta}€ e pago na hora por MB Way. |
| S3 | Asking price is within your ceiling | Olá! Ainda tens {artigo}? Fico já pelo preço do anúncio, posso ir buscar {quando}. |
| S4 | Needs shipping | Olá! Ainda tens {artigo}? Fico já por {oferta}€ com portes incluídos, pago por MB Way. |

In S2 and S4, swap "por MB Way" for "em dinheiro" if that is how the user pays. Drop it if they
haven't said.

## Filled in

| Ad | Ceiling | Offer | Message |
|---|---|---|---|
| a PS5 Slim, 825€ | 720€ | 720€ | Olá! Ainda tens a PS5 Slim? Por 720€ fico já, vou buscar amanhã. |
| o iPhone 13, 420€ | 400€ | 370€ | Olá, boa tarde! Interessa-me o iPhone 13. Dou 370€ e pago na hora por MB Way. |
| a bicicleta, 150€ | 150€ | 150€ | Olá! Ainda tens a bicicleta? Fico já pelo preço do anúncio, posso ir buscar hoje. |
| as sapatilhas, 60€ | 55€ | 50€ | Olá! Ainda tens as sapatilhas? Fico já por 50€ com portes incluídos, pago por MB Way. |

The iPhone offer is 370€, not the 400€ ceiling: 0.9 × 420 = 378 caps it, rounded down. Don't
offer more than you need to.
