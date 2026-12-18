//! Price arithmetic from the negotiation conventions (#14). Offers are rounded down to a
//! normal-looking number and never go below 75% of the asking price.

const FLOOR_SHARE: f64 = 0.75;
const NEGOTIATE_SHARE: f64 = 0.85;
const MARKET_SHARE: f64 = 0.9;
const GOOD_PRICE_SHARE: f64 = 0.8;
const SETTLE_SHARE: f64 = 0.9;
const SETTLE_MIN_SHARE: f64 = 0.8;
const STEP_BELOW_100: f64 = 5.0;
const STEP_BELOW_1000: f64 = 10.0;
const STEP_FROM_1000: f64 = 50.0;
const TIER_100: f64 = 100.0;
const TIER_1000: f64 = 1000.0;
const ROUNDING_TOLERANCE: f64 = 1e-6;
const NEGOTIATE_FORMULA: &str = "0.85·P";
const NEGOTIATE_MARKET_FORMULA: &str = "min(0.85·P, 0.9·M)";
const FLOOR_FORMULA: &str = "0.75·P floor";
const CEILING_FORMULA: &str = "C";
const SETTLE_FORMULA: &str = "min(C, 0.9·P)";

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Negotiation {
    AlreadyGood,
    Offer(f64),
    GapTooBig,
}

pub fn negotiate(asking: f64, market: Option<f64>, ceiling: Option<f64>) -> Negotiation {
    if market.is_some_and(|m| asking <= GOOD_PRICE_SHARE.mul_add(m, ROUNDING_TOLERANCE)) {
        return Negotiation::AlreadyGood;
    }
    let floor = FLOOR_SHARE * asking;
    let mut target = NEGOTIATE_SHARE * asking;
    if let Some(market) = market {
        target = target.min(MARKET_SHARE * market);
    }
    target = target.max(floor);
    if let Some(ceiling) = ceiling {
        if ceiling < floor {
            return Negotiation::GapTooBig;
        }
        target = target.min(ceiling);
    }
    let mut offer = round_down(target);
    if offer < floor {
        offer = round_up(floor);
    }
    if ceiling.is_some_and(|ceiling| offer > ceiling + ROUNDING_TOLERANCE) {
        return Negotiation::GapTooBig;
    }
    Negotiation::Offer(offer)
}

pub fn settle_offer(asking: f64, ceiling: f64) -> Option<f64> {
    if ceiling >= asking {
        return Some(asking);
    }
    let offer = round_down(ceiling.min(SETTLE_SHARE * asking));
    (offer >= SETTLE_MIN_SHARE * asking).then_some(offer)
}

/// The "why" of a `negotiate` offer: which rule set it, and the inputs
pub fn explain_negotiate(
    asking: f64,
    market: Option<f64>,
    ceiling: Option<f64>,
    offer: f64,
) -> String {
    let share = NEGOTIATE_SHARE * asking;
    let target = market.map_or(share, |market| share.min(MARKET_SHARE * market));
    let floor = FLOOR_SHARE * asking;
    let basis = if ceiling.is_some_and(|ceiling| ceiling < target.max(floor)) {
        CEILING_FORMULA
    } else if target < floor {
        FLOOR_FORMULA
    } else if market.is_some() {
        NEGOTIATE_MARKET_FORMULA
    } else {
        NEGOTIATE_FORMULA
    };
    format!("offer {} = {basis} ({})", euros(offer), inputs(asking, market, ceiling))
}

/// The "why" of a `settle_offer`
pub fn explain_settle(asking: f64, ceiling: f64, offer: f64) -> String {
    let inputs = inputs(asking, None, Some(ceiling));
    if offer >= asking {
        format!("offer {} = P, as C ≥ P ({inputs})", euros(offer))
    } else {
        format!("offer {} = {SETTLE_FORMULA} ({inputs})", euros(offer))
    }
}

/// The "why" of `Negotiation::AlreadyGood`
pub fn explain_already_good(asking: f64, market: Option<f64>) -> String {
    format!("no offer: already a deal, P ≤ 0.8·M ({})", inputs(asking, market, None))
}

pub fn euros(price: f64) -> String {
    format!("{price:.0}€")
}

fn inputs(asking: f64, market: Option<f64>, ceiling: Option<f64>) -> String {
    let mut parts = vec![format!("P {}", euros(asking))];
    parts.extend(market.map(|market| format!("M {}", euros(market))));
    parts.extend(ceiling.map(|ceiling| format!("C {}", euros(ceiling))));
    parts.join(", ")
}

pub fn round_down(price: f64) -> f64 {
    let step = rounding_step(price);
    ((price + ROUNDING_TOLERANCE) / step).floor() * step
}

pub fn round_up(price: f64) -> f64 {
    let step = rounding_step(price);
    ((price - ROUNDING_TOLERANCE) / step).ceil() * step
}

fn rounding_step(price: f64) -> f64 {
    if price < TIER_100 {
        STEP_BELOW_100
    } else if price < TIER_1000 {
        STEP_BELOW_1000
    } else {
        STEP_FROM_1000
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_negotiate_offers() {
        let cases = [
            (825.0, Some(700.0), Some(720.0), Negotiation::Offer(630.0)),
            (825.0, None, None, Negotiation::Offer(700.0)),
            (100.0, None, None, Negotiation::Offer(85.0)),
            (1000.0, None, Some(800.0), Negotiation::Offer(800.0)),
            (1500.0, None, Some(1200.0), Negotiation::Offer(1200.0)),
            (900.0, Some(400.0), None, Negotiation::Offer(680.0)),
            (900.0, Some(400.0), Some(680.0), Negotiation::Offer(680.0)),
            (825.0, Some(700.0), Some(620.0), Negotiation::Offer(620.0)),
        ];
        for (asking, market, ceiling, expected) in cases {
            assert_eq!(
                negotiate(asking, market, ceiling),
                expected,
                "{asking} {market:?} {ceiling:?}"
            );
        }
    }

    #[test]
    fn test_negotiate_stops_when_no_offer_is_allowed() {
        let cases = [
            (800.0, Some(1000.0), None, Negotiation::AlreadyGood),
            (825.0, Some(700.0), Some(600.0), Negotiation::GapTooBig),
            (100.0, None, Some(74.0), Negotiation::GapTooBig),
            (900.0, Some(400.0), Some(679.0), Negotiation::GapTooBig),
        ];
        for (asking, market, ceiling, expected) in cases {
            assert_eq!(
                negotiate(asking, market, ceiling),
                expected,
                "{asking} {market:?} {ceiling:?}"
            );
        }
    }

    #[test]
    fn test_settle_offers() {
        let cases = [
            (825.0, 720.0, Some(720.0)),
            (825.0, 900.0, Some(825.0)),
            (825.0, 600.0, None),
            (1000.0, 950.0, Some(900.0)),
        ];
        for (asking, ceiling, expected) in cases {
            assert_eq!(settle_offer(asking, ceiling), expected, "{asking} {ceiling}");
        }
    }

    #[test]
    fn test_worked_example_from_negotiation_conventions() {
        let negotiate_offer = negotiate(825.0, Some(700.0), Some(720.0));
        let settle = settle_offer(825.0, 720.0);

        assert_eq!((negotiate_offer, settle), (Negotiation::Offer(630.0), Some(720.0)));
    }

    #[test]
    fn test_rounding_steps_by_price_tier() {
        let cases = [(94.9, 90.0), (99.0, 95.0), (995.0, 990.0), (1234.0, 1200.0)];
        for (price, expected) in cases {
            assert_eq!(round_down(price), expected, "{price}");
        }
    }

    #[test]
    fn test_explanations_name_the_rule_that_set_the_offer() {
        let cases = [
            (
                explain_negotiate(825.0, Some(700.0), Some(720.0), 630.0),
                "offer 630€ = min(0.85·P, 0.9·M) (P 825€, M 700€, C 720€)",
            ),
            (explain_negotiate(825.0, None, None, 700.0), "offer 700€ = 0.85·P (P 825€)"),
            (
                explain_negotiate(900.0, Some(400.0), None, 680.0),
                "offer 680€ = 0.75·P floor (P 900€, M 400€)",
            ),
            (
                explain_negotiate(825.0, Some(700.0), Some(620.0), 620.0),
                "offer 620€ = C (P 825€, M 700€, C 620€)",
            ),
            (explain_settle(825.0, 720.0, 720.0), "offer 720€ = min(C, 0.9·P) (P 825€, C 720€)"),
            (explain_settle(825.0, 900.0, 825.0), "offer 825€ = P, as C ≥ P (P 825€, C 900€)"),
            (
                explain_already_good(200.0, Some(270.0)),
                "no offer: already a deal, P ≤ 0.8·M (P 200€, M 270€)",
            ),
        ];
        for (explanation, expected) in cases {
            assert_eq!(explanation, expected);
        }
    }

    #[test]
    fn test_round_up_uses_the_same_steps() {
        assert_eq!(round_up(676.0), 680.0);
    }
}
