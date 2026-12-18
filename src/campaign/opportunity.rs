//! Opportunities: a campaign's listings with flags, the comparison with the average, filters and
//! order.
//!
//! Flags and the seller's delivery terms are read from titles only, because the listings table
//! does not keep descriptions.

use std::cmp::Ordering;

use crate::db::Listing;
use crate::flags::{ListingFlag, detect_flags};
use crate::negotiation::{
    ListingFacts, Negotiation, Pitch, Proposal, explain_already_good, explain_negotiate,
    explain_settle, negotiate, settle_offer,
};

use super::Intent;

pub const NO_PRICE: &str = "This listing has no price, so there is nothing to offer on.";
pub const NEEDS_CEILING: &str = "A deal needs a ceiling: set one on the campaign.";
pub const GAP_TOO_BIG: &str = "The ceiling is below the offer floor (75% of the asking price), so no message is sent. Raise the ceiling or skip this one.";
const PERCENT: f64 = 100.0;
const FIXED_NOTE: &str = "The price is fixed: ask only whether it is still available.";
const NO_AVERAGE_NOTE: &str = "No average yet";
const FIXED_ARITHMETIC: &str = "no offer: FIXED, availability only";

#[derive(Debug, Clone, PartialEq)]
pub struct Opportunity {
    pub listing: Listing,
    pub flags: Vec<ListingFlag>,
    pub versus_average: Option<f64>,
}

impl Opportunity {
    pub fn is_fixed(&self) -> bool {
        self.flags.contains(&ListingFlag::NonNegotiable)
    }

    /// What a draft may use from the listing: no description, as the database keeps none
    pub fn facts(&self) -> ListingFacts {
        ListingFacts {
            title: self.listing.title.clone(),
            description: None,
            city: self.listing.city.clone(),
            asking: self.listing.price,
            flags: self.flags.clone(),
        }
    }

    pub fn reason(&self) -> String {
        if self.is_fixed() {
            return FIXED_NOTE.to_string();
        }
        let comparison = self.versus_average.map_or_else(
            || NO_AVERAGE_NOTE.to_string(),
            |percent| format!("{} vs average", signed_percent(percent)),
        );
        let mut parts = vec![comparison];
        parts.extend(
            self.flags
                .iter()
                .filter(|flag| **flag != ListingFlag::NonNegotiable)
                .map(|flag| flag.label().to_string()),
        );
        parts.join(", ")
    }
}

pub fn assess(listing: Listing, average: Option<f64>) -> Opportunity {
    let flags = detect_flags(&listing.title, None);
    let versus_average = match (listing.price, average) {
        (Some(price), Some(average)) if average > 0.0 => {
            Some((price - average) / average * PERCENT)
        }
        _ => None,
    };
    Opportunity { listing, flags, versus_average }
}

pub fn signed_percent(percent: f64) -> String {
    let rounded = percent.round();
    if rounded == 0.0 { "0%".to_string() } else { format!("{rounded:+.0}%") }
}

pub fn pitch(
    opportunity: &Opportunity,
    intent: Intent,
    market: Option<f64>,
    ceiling: Option<f64>,
) -> Result<Proposal, &'static str> {
    let asking = opportunity.listing.price.ok_or(NO_PRICE)?;
    if opportunity.is_fixed() {
        return Ok(proposal(Pitch::AskAvailability, FIXED_ARITHMETIC.to_string()));
    }
    if intent == Intent::Deal {
        let ceiling = ceiling.ok_or(NEEDS_CEILING)?;
        if let Some(offer) = settle_offer(asking, ceiling) {
            let arithmetic = explain_settle(asking, ceiling, offer);
            return Ok(proposal(Pitch::SettleOffer(offer), arithmetic));
        }
    }
    match negotiate(asking, market, ceiling) {
        Negotiation::AlreadyGood => {
            Ok(proposal(Pitch::AskAvailability, explain_already_good(asking, market)))
        }
        Negotiation::Offer(offer) => {
            Ok(proposal(Pitch::Offer(offer), explain_negotiate(asking, market, ceiling, offer)))
        }
        Negotiation::GapTooBig => Err(GAP_TOO_BIG),
    }
}

const fn proposal(pitch: Pitch, arithmetic: String) -> Proposal {
    Proposal { pitch, arithmetic }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SortOrder {
    #[default]
    Newest,
    PriceAsc,
    PriceDesc,
    BelowAverageFirst,
}

impl SortOrder {
    pub const ALL: [Self; 4] =
        [Self::Newest, Self::PriceAsc, Self::PriceDesc, Self::BelowAverageFirst];

    pub const fn key(self) -> &'static str {
        match self {
            Self::Newest => "newest",
            Self::PriceAsc => "price_asc",
            Self::PriceDesc => "price_desc",
            Self::BelowAverageFirst => "below_average_first",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Newest => "Newest",
            Self::PriceAsc => "Cheapest first",
            Self::PriceDesc => "Most expensive first",
            Self::BelowAverageFirst => "Furthest below average",
        }
    }

    pub fn parse(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|sort| sort.key() == key)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chip {
    Urgent,
    New,
    Great,
    BelowAverage,
    HideFixed,
}

impl Chip {
    pub const ALL: [Self; 5] =
        [Self::Urgent, Self::New, Self::Great, Self::BelowAverage, Self::HideFixed];

    pub const fn key(self) -> &'static str {
        match self {
            Self::Urgent => "urgent",
            Self::New => "new",
            Self::Great => "great",
            Self::BelowAverage => "below_average",
            Self::HideFixed => "hide_fixed",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Urgent => "URGENT",
            Self::New => "NEW",
            Self::Great => "GREAT",
            Self::BelowAverage => "Below average",
            Self::HideFixed => "Hide FIXED",
        }
    }
}

/// Chips combine with AND: each active chip must hold for a listing to be shown.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Filter {
    pub chips: Vec<Chip>,
    pub min_price: Option<f64>,
    pub max_price: Option<f64>,
    pub sort: SortOrder,
}

impl Filter {
    pub fn is_on(&self, chip: Chip) -> bool {
        self.chips.contains(&chip)
    }

    pub fn toggled(&self, chip: Chip) -> Self {
        let mut next = self.clone();
        if next.is_on(chip) {
            next.chips.retain(|active| *active != chip);
        } else {
            next.chips.push(chip);
        }
        next
    }

    pub fn matches(&self, opportunity: &Opportunity) -> bool {
        let price_ok = match (opportunity.listing.price, self.min_price, self.max_price) {
            (None, None, None) => true,
            (None, _, _) => false,
            (Some(price), min, max) => {
                min.is_none_or(|min| price >= min) && max.is_none_or(|max| price <= max)
            }
        };
        price_ok && self.chips.iter().all(|chip| chip_holds(*chip, opportunity))
    }

    pub fn apply(&self, opportunities: Vec<Opportunity>) -> Vec<Opportunity> {
        let mut kept: Vec<Opportunity> =
            opportunities.into_iter().filter(|opportunity| self.matches(opportunity)).collect();
        match self.sort {
            SortOrder::Newest => {}
            SortOrder::PriceAsc => kept.sort_by(by_price),
            SortOrder::PriceDesc => kept.sort_by(|a, b| by_price(b, a)),
            SortOrder::BelowAverageFirst => kept.sort_by(by_average),
        }
        kept
    }

    pub fn query_pairs(&self) -> Vec<(String, String)> {
        let mut pairs: Vec<(String, String)> = Chip::ALL
            .into_iter()
            .filter(|chip| self.is_on(*chip))
            .map(|chip| (chip.key().to_string(), "1".to_string()))
            .collect();
        if let Some(min) = self.min_price {
            pairs.push(("min_price".to_string(), format!("{min:.0}")));
        }
        if let Some(max) = self.max_price {
            pairs.push(("max_price".to_string(), format!("{max:.0}")));
        }
        pairs.push(("sort".to_string(), self.sort.key().to_string()));
        pairs
    }
}

fn chip_holds(chip: Chip, opportunity: &Opportunity) -> bool {
    let has = |flag: ListingFlag| opportunity.flags.contains(&flag);
    match chip {
        Chip::Urgent => has(ListingFlag::Urgent),
        Chip::New => has(ListingFlag::New),
        Chip::Great => has(ListingFlag::GreatCondition),
        Chip::BelowAverage => opportunity.versus_average.is_some_and(|percent| percent < 0.0),
        Chip::HideFixed => !has(ListingFlag::NonNegotiable),
    }
}

fn by_price(a: &Opportunity, b: &Opportunity) -> Ordering {
    match (a.listing.price, b.listing.price) {
        (Some(x), Some(y)) => x.total_cmp(&y),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

fn by_average(a: &Opportunity, b: &Opportunity) -> Ordering {
    match (a.versus_average, b.versus_average) {
        (Some(x), Some(y)) => x.total_cmp(&y),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listing(id: i64, title: &str, price: Option<f64>) -> Listing {
        Listing {
            id,
            search_id: 1,
            title: title.to_string(),
            price,
            currency: "EUR".to_string(),
            url: format!("https://olx.pt/{id}"),
            city: Some("Coimbra".to_string()),
            region: None,
            seller_name: None,
            first_seen_at: "2026-12-16T10:00:00+00:00".to_string(),
            last_seen_at: None,
            is_deal: false,
        }
    }

    fn opportunity(id: i64, title: &str, price: Option<f64>, average: Option<f64>) -> Opportunity {
        assess(listing(id, title, price), average)
    }

    #[test]
    fn test_assess_compares_with_the_average() {
        let item = opportunity(1, "Xiaomi TV urgente", Some(210.0), Some(270.0));
        assert_eq!(item.versus_average.map(f64::round), Some(-22.0));
    }

    #[test]
    fn test_no_average_means_no_comparison() {
        let item = opportunity(1, "Xiaomi TV", Some(210.0), None);
        assert_eq!(item.versus_average, None);
    }

    #[test]
    fn test_reason_lists_comparison_and_flags() {
        let item = opportunity(1, "TV Xiaomi urgente, nunca usada", Some(210.0), Some(270.0));
        assert_eq!(item.reason(), "-22% vs average, URGENT, NEW");
    }

    #[test]
    fn test_fixed_price_reason_asks_only_availability() {
        let item = opportunity(1, "TV preço fixo", Some(245.0), Some(240.0));
        assert_eq!(item.reason(), FIXED_NOTE);
    }

    #[test]
    fn test_signed_percent_has_no_minus_zero() {
        assert_eq!(signed_percent(-0.2), "0%");
        assert_eq!(signed_percent(3.4), "+3%");
    }

    #[test]
    fn test_filter_chips_combine_with_and() {
        let urgent = opportunity(1, "urgente", Some(200.0), Some(250.0));
        let plain = opportunity(2, "TV", Some(200.0), Some(250.0));
        let filter = Filter::default().toggled(Chip::Urgent).toggled(Chip::BelowAverage);

        assert_eq!(filter.apply(vec![urgent.clone(), plain]), vec![urgent]);
    }

    #[test]
    fn test_hide_fixed_removes_fixed_listings() {
        let fixed = opportunity(1, "preço fixo", Some(200.0), None);
        let open = opportunity(2, "TV", Some(200.0), None);
        let filter = Filter::default().toggled(Chip::HideFixed);

        assert_eq!(filter.apply(vec![fixed, open.clone()]), vec![open]);
    }

    #[test]
    fn test_price_range_drops_listings_without_a_price_when_bounded() {
        let priceless = opportunity(1, "TV", None, None);
        let filter = Filter { max_price: Some(250.0), ..Filter::default() };
        assert_eq!(filter.apply(vec![priceless]), Vec::new());
    }

    #[test]
    fn test_sort_by_price_puts_missing_prices_last() {
        let items = vec![
            opportunity(1, "a", None, None),
            opportunity(2, "b", Some(300.0), None),
            opportunity(3, "c", Some(100.0), None),
        ];
        let filter = Filter { sort: SortOrder::PriceAsc, ..Filter::default() };
        let ids: Vec<i64> = filter.apply(items).iter().map(|o| o.listing.id).collect();
        assert_eq!(ids, vec![3, 2, 1]);
    }

    #[test]
    fn test_below_average_first_sorts_the_deepest_discount_first() {
        let items = vec![
            opportunity(1, "a", Some(260.0), Some(300.0)),
            opportunity(2, "b", Some(200.0), Some(300.0)),
        ];
        let filter = Filter { sort: SortOrder::BelowAverageFirst, ..Filter::default() };
        let ids: Vec<i64> = filter.apply(items).iter().map(|o| o.listing.id).collect();
        assert_eq!(ids, vec![2, 1]);
    }

    #[test]
    fn test_query_pairs_round_trip_the_state() {
        let filter = Filter {
            chips: vec![Chip::Urgent, Chip::HideFixed],
            min_price: Some(100.0),
            max_price: Some(250.0),
            sort: SortOrder::PriceAsc,
        };
        let pairs = filter.query_pairs();
        assert_eq!(
            pairs,
            vec![
                ("urgent".to_string(), "1".to_string()),
                ("hide_fixed".to_string(), "1".to_string()),
                ("min_price".to_string(), "100".to_string()),
                ("max_price".to_string(), "250".to_string()),
                ("sort".to_string(), "price_asc".to_string()),
            ]
        );
    }

    #[test]
    fn test_toggling_a_chip_twice_clears_it() {
        let filter = Filter::default().toggled(Chip::New).toggled(Chip::New);
        assert!(!filter.is_on(Chip::New));
    }

    #[test]
    fn test_pitch_for_discount_uses_negotiation() {
        let item = opportunity(1, "TV", Some(825.0), Some(700.0));
        assert_eq!(
            pitch(&item, Intent::Discount, Some(700.0), Some(720.0)),
            Ok(proposal(
                Pitch::Offer(630.0),
                "offer 630€ = min(0.85·P, 0.9·M) (P 825€, M 700€, C 720€)".to_string()
            ))
        );
    }

    #[test]
    fn test_pitch_for_deal_settles_within_the_ceiling() {
        let item = opportunity(1, "TV", Some(825.0), Some(700.0));
        assert_eq!(
            pitch(&item, Intent::Deal, Some(700.0), Some(720.0)),
            Ok(proposal(
                Pitch::SettleOffer(720.0),
                "offer 720€ = min(C, 0.9·P) (P 825€, C 720€)".to_string()
            ))
        );
    }

    #[test]
    fn test_pitch_for_deal_falls_back_to_negotiation_below_the_settle_floor() {
        let item = opportunity(1, "TV", Some(825.0), Some(700.0));
        assert_eq!(pitch(&item, Intent::Deal, Some(700.0), Some(600.0)), Err(GAP_TOO_BIG));
    }

    #[test]
    fn test_pitch_for_fixed_price_asks_availability() {
        let item = opportunity(1, "preço fixo", Some(245.0), None);
        assert_eq!(
            pitch(&item, Intent::Discount, None, Some(300.0)),
            Ok(proposal(Pitch::AskAvailability, FIXED_ARITHMETIC.to_string()))
        );
    }

    #[test]
    fn test_pitch_below_the_average_asks_availability_only() {
        let item = opportunity(1, "TV", Some(200.0), Some(270.0));
        assert_eq!(
            pitch(&item, Intent::Discount, Some(270.0), Some(300.0)),
            Ok(proposal(
                Pitch::AskAvailability,
                "no offer: already a deal, P ≤ 0.8·M (P 200€, M 270€)".to_string()
            ))
        );
    }

    #[test]
    fn test_facts_carry_title_town_price_and_flags() {
        let item = opportunity(1, "TV urgente", Some(200.0), None);
        assert_eq!(
            item.facts(),
            ListingFacts {
                title: "TV urgente".to_string(),
                description: None,
                city: Some("Coimbra".to_string()),
                asking: Some(200.0),
                flags: vec![ListingFlag::Urgent],
            }
        );
    }

    #[test]
    fn test_pitch_needs_a_price_and_a_deal_needs_a_ceiling() {
        let without_price = opportunity(1, "TV", None, None);
        let with_price = opportunity(2, "TV", Some(200.0), None);
        assert_eq!(
            (
                pitch(&without_price, Intent::Discount, None, None),
                pitch(&with_price, Intent::Deal, None, None),
            ),
            (Err(NO_PRICE), Err(NEEDS_CEILING))
        );
    }
}
