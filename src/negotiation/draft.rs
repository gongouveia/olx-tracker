//! PT-PT first messages built from the #14 templates and the rules of #29: pick the template from
//! the settings and the listing, mention one benefit at most, and fit 160 characters by dropping
//! optional parts in a fixed order. Nothing here sends anything.

use crate::flags::{ListingFlag, detect_flags, mentions_any, normalize};

use super::pricing::euros;

pub const MESSAGE_LIMIT: usize = 160;
const SIGN_OFF_PREFIX: &str = "Cumprimentos";
const INFORMAL_GREETING: &str = "Olá";
const MORNING_END_HOUR: u32 = 13;
const AFTERNOON_END_HOUR: u32 = 20;
const AVAILABLE: &str = " Ainda está disponível?";
const PICKUP_CASH: &str = " e pagar em mão";
const PICKUP_MB_WAY: &str = " e pagar por MB Way";
const SHIP_TRANSFER: &str = " Posso pagar por transferência.";
const SHIP_OLX_PAY: &str = " Posso pagar pelo OLX.";
const AT_ASKING: &str = "Fico já pelo preço pedido";
const WHY_SEPARATOR: &str = " · ";
const MODEL_WORDS: usize = 3;
const MODEL_SEPARATORS: [char; 6] = [',', '|', '(', '/', ':', ';'];
const MODEL_DASHES: [&str; 2] = [" - ", " – "];
const TITLE_PUNCTUATION: [char; 8] = ['.', '!', '?', ',', ';', ':', '-', '*'];
const SALE_WORDS: [&str; 3] = ["vendo", "vende-se", "vende"];
const TOWN_SEPARATOR: char = ',';

/// The seller will not ship: no shipping offer
const PICKUP_ONLY_PHRASES: &[&str] = &[
    "so levantamento",
    "apenas levantamento",
    "levantamento apenas",
    "so para levantamento",
    "apenas para levantamento",
    "so entrega em mao",
    "apenas entrega em mao",
    "entrega so em mao",
    "entrega apenas em mao",
    "nao envi*",
    "nao enviamos",
    "nao faco envi*",
    "sem envi*",
];

/// The seller will not hand it over in person: no pickup offer
const SHIPPING_ONLY_PHRASES: &[&str] = &[
    "so envi*",
    "apenas envi*",
    "nao entreg* em mao",
    "nao faco entreg* em mao",
    "sem entreg* em mao",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Formal,
    Informal,
}

impl Tone {
    pub const fn key(self) -> &'static str {
        match self {
            Self::Formal => "formal",
            Self::Informal => "informal",
        }
    }

    pub fn parse(key: &str) -> Option<Self> {
        [Self::Formal, Self::Informal].into_iter().find(|tone| tone.key() == key)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Payment {
    Cash,
    MbWay,
    BankTransfer,
    OlxPay,
}

impl Payment {
    pub const ALL: [Self; 4] = [Self::Cash, Self::MbWay, Self::BankTransfer, Self::OlxPay];

    pub const fn key(self) -> &'static str {
        match self {
            Self::Cash => "cash",
            Self::MbWay => "mbway",
            Self::BankTransfer => "bank_transfer",
            Self::OlxPay => "olx_pay",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Cash => "Cash on pickup (pagamento em mão)",
            Self::MbWay => "MB WAY on pickup",
            Self::BankTransfer => "Bank transfer (shipped items)",
            Self::OlxPay => "OLX Pay / Entregas",
        }
    }

    const fn short(self) -> &'static str {
        match self {
            Self::Cash => "cash",
            Self::MbWay => "MB WAY",
            Self::BankTransfer => "bank transfer",
            Self::OlxPay => "OLX Pay",
        }
    }

    /// Cash and MB WAY only with pickup, a transfer or OLX Pay only with shipping
    const fn fits(self, delivery: &Delivery) -> bool {
        match delivery {
            Delivery::Pickup { .. } => matches!(self, Self::Cash | Self::MbWay),
            Delivery::Shipping { .. } => matches!(self, Self::BankTransfer | Self::OlxPay),
            Delivery::None => false,
        }
    }

    pub fn parse(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|payment| payment.key() == key)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftSettings {
    pub tone: Tone,
    pub sign_off: Option<String>,
    pub town: Option<String>,
    pub pickup: bool,
    pub shipping: bool,
    /// Ranked, most preferred first
    pub payment: Vec<Payment>,
}

/// What a draft may use from the listing. `description` is `None` while the database keeps
/// titles only.
#[derive(Debug, Clone, PartialEq)]
pub struct ListingFacts {
    pub title: String,
    pub description: Option<String>,
    pub city: Option<String>,
    pub asking: Option<f64>,
    pub flags: Vec<ListingFlag>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Pitch {
    AskAvailability,
    Offer(f64),
    SettleOffer(f64),
}

/// A pitch with the price arithmetic behind it, shown in the draft's "why" line
#[derive(Debug, Clone, PartialEq)]
pub struct Proposal {
    pub pitch: Pitch,
    pub arithmetic: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Draft {
    pub body: String,
    pub sign_off: String,
    /// One line on what the draft used and why
    pub why: String,
}

impl Draft {
    pub fn count(&self) -> usize {
        self.body.chars().count()
    }

    pub fn full_text(&self) -> String {
        format!("{}\n{}", self.body, self.sign_off)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Delivery {
    None,
    Pickup { place: Option<String>, today: bool },
    Shipping { destination: Option<String> },
}

impl Delivery {
    const fn label(&self) -> &'static str {
        match self {
            Self::None => "",
            Self::Pickup { today: true, .. } => " + pickup today",
            Self::Pickup { today: false, .. } => " + pickup",
            Self::Shipping { .. } => " + shipping",
        }
    }

    const fn without_detail(&self) -> Self {
        match self {
            Self::None => Self::None,
            Self::Pickup { .. } => Self::Pickup { place: None, today: false },
            Self::Shipping { .. } => Self::Shipping { destination: None },
        }
    }
}

/// Whether the listing is in the user's town. A stand-in for "within the radius" until listings
/// carry a distance (#12).
#[derive(Debug, Clone, PartialEq, Eq)]
enum Nearness {
    SameTown(String),
    OtherTown(String),
    Unknown,
}

#[derive(Debug, Clone, PartialEq)]
struct Plan {
    tone: Tone,
    greeting: &'static str,
    pitch_text: PitchText,
    item: Option<String>,
    model: Option<String>,
    delivery: Delivery,
    payment: Option<Payment>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum PitchText {
    Availability,
    Offer(f64),
    Settle(f64),
    SettleAtAsking,
}

/// The optional parts, in the order they are dropped to fit `MESSAGE_LIMIT`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Trim {
    Payment,
    PickupDetail,
    Model,
    Item,
}

impl Trim {
    const ORDER: [Self; 4] = [Self::Payment, Self::PickupDetail, Self::Model, Self::Item];

    const fn label(self) -> &'static str {
        match self {
            Self::Payment => "payment",
            Self::PickupDetail => "pickup detail",
            Self::Model => "item → model",
            Self::Item => "item name",
        }
    }

    /// Drops this part from `plan`, and says whether that changed anything
    fn apply(self, plan: &mut Plan) -> bool {
        let before = plan.clone();
        match self {
            Self::Payment => plan.payment = None,
            Self::PickupDetail => plan.delivery = plan.delivery.without_detail(),
            Self::Model => plan.item.clone_from(&plan.model),
            Self::Item => plan.item = None,
        }
        *plan != before
    }
}

pub fn draft_message(
    proposal: &Proposal,
    listing: &ListingFacts,
    settings: &DraftSettings,
    hour: u32,
) -> Option<Draft> {
    let mut why = Vec::new();
    let (delivery, payment) = match proposal.pitch {
        Pitch::AskAvailability => (Delivery::None, None),
        Pitch::Offer(_) | Pitch::SettleOffer(_) => {
            let delivery = choose_delivery(settings, listing, &mut why);
            let payment = choose_benefit(&settings.payment, &delivery, &mut why);
            (delivery, payment)
        }
    };
    let item = item_name(&listing.title);
    let plan = Plan {
        tone: settings.tone,
        greeting: greeting(settings.tone, hour),
        pitch_text: pitch_text(proposal.pitch, listing.asking),
        model: item.as_deref().and_then(model_name),
        item,
        delivery,
        payment,
    };
    why.insert(0, template_label(&plan));
    why.push(proposal.arithmetic.clone());
    let (body, dropped) = fit(plan)?;
    if !dropped.is_empty() {
        why.push(format!("dropped to fit {MESSAGE_LIMIT}: {}", dropped.join(", ")));
    }
    Some(Draft {
        body,
        sign_off: sign_off(settings.sign_off.as_deref()),
        why: why.join(WHY_SEPARATOR),
    })
}

fn fit(mut plan: Plan) -> Option<(String, Vec<&'static str>)> {
    let mut dropped = Vec::new();
    let mut steps = Trim::ORDER.into_iter();
    loop {
        let body = render(&plan);
        if body.chars().count() <= MESSAGE_LIMIT {
            return Some((body, dropped));
        }
        let step = steps.find(|step| step.apply(&mut plan))?;
        dropped.push(step.label());
    }
}

fn choose_delivery(
    settings: &DraftSettings,
    listing: &ListingFacts,
    why: &mut Vec<String>,
) -> Delivery {
    let seller_text = listing.description.as_ref().map_or_else(
        || listing.title.clone(),
        |description| format!("{} {description}", listing.title),
    );
    let no_shipping = mentions_any(&seller_text, PICKUP_ONLY_PHRASES);
    let no_pickup = mentions_any(&seller_text, SHIPPING_ONLY_PHRASES);
    let nearness = nearness(settings.town.as_deref(), listing.city.as_deref());
    if settings.pickup {
        match (&nearness, no_pickup) {
            (_, true) => why.push("no pickup: the seller ships only".to_string()),
            (Nearness::SameTown(city), false) => {
                why.push(format!("pickup: listing in {city}, your town"));
                let today = listing.flags.contains(&ListingFlag::Urgent);
                return Delivery::Pickup { place: Some(city.clone()), today };
            }
            (Nearness::OtherTown(city), false) => {
                why.push(format!("no pickup: listing in {city}, not your town"));
            }
            (Nearness::Unknown, false) => {
                why.push("no pickup: the listing's town or yours is unknown".to_string());
            }
        }
    }
    if !settings.shipping {
        return Delivery::None;
    }
    if no_shipping {
        why.push("no shipping: the seller says pickup only".to_string());
        return Delivery::None;
    }
    why.push(settings.town.as_ref().map_or_else(
        || "shipping: no town set, so no address".to_string(),
        |town| format!("shipping: to {town}"),
    ));
    Delivery::Shipping { destination: settings.town.clone() }
}

/// One benefit at most: pickup today for an URGENT listing, otherwise the best-ranked payment
/// that fits the delivery
fn choose_benefit(
    ranking: &[Payment],
    delivery: &Delivery,
    why: &mut Vec<String>,
) -> Option<Payment> {
    if matches!(delivery, Delivery::Pickup { today: true, .. }) {
        why.push("benefit: pickup today (URGENT), so no payment".to_string());
        return None;
    }
    let found = ranking.iter().enumerate().find(|(_, payment)| payment.fits(delivery));
    match (found, delivery) {
        (Some((rank, payment)), _) => {
            why.push(format!("payment: {} (rank {})", payment.short(), rank + 1));
            Some(*payment)
        }
        (None, Delivery::None) => None,
        (None, _) if ranking.is_empty() => None,
        (None, _) => {
            why.push("payment: none of your ranked methods fits".to_string());
            None
        }
    }
}

fn nearness(town: Option<&str>, city: Option<&str>) -> Nearness {
    let (Some(town), Some(city)) = (town, city) else {
        return Nearness::Unknown;
    };
    let home = town.split(TOWN_SEPARATOR).next().unwrap_or(town);
    let city_words = normalize(city);
    if city_words.is_empty() {
        Nearness::Unknown
    } else if city_words == normalize(home) {
        Nearness::SameTown(city.trim().to_string())
    } else {
        Nearness::OtherTown(city.trim().to_string())
    }
}

fn pitch_text(pitch: Pitch, asking: Option<f64>) -> PitchText {
    match pitch {
        Pitch::AskAvailability => PitchText::Availability,
        Pitch::Offer(offer) => PitchText::Offer(offer),
        Pitch::SettleOffer(offer) if asking.is_some_and(|asking| offer >= asking) => {
            PitchText::SettleAtAsking
        }
        Pitch::SettleOffer(offer) => PitchText::Settle(offer),
    }
}

fn template_label(plan: &Plan) -> String {
    let kind = match plan.pitch_text {
        PitchText::Availability => "availability only",
        PitchText::Offer(_) => "negotiate",
        PitchText::Settle(_) | PitchText::SettleAtAsking => "settle",
    };
    format!("template: {kind}{}, {}", plan.delivery.label(), plan.tone.key())
}

fn render(plan: &Plan) -> String {
    let possessive = match plan.tone {
        Tone::Formal => "seu",
        Tone::Informal => "teu",
    };
    let mut body = plan.item.as_ref().map_or_else(
        || format!("{}, vi o {possessive} anúncio.", plan.greeting),
        |item| format!("{}, vi o {possessive} anúncio de {item}.", plan.greeting),
    );
    body.push_str(AVAILABLE);
    let shipping = match &plan.delivery {
        Delivery::Shipping { destination } => {
            Some(destination.as_ref().map(|town| format!(" para {town}")).unwrap_or_default())
        }
        Delivery::None | Delivery::Pickup { .. } => None,
    };
    let ask = match plan.tone {
        Tone::Formal => "Pode fazer",
        Tone::Informal => "Fazes",
    };
    let price_part = match (plan.pitch_text, &shipping) {
        (PitchText::Availability, _) => return body,
        (PitchText::Offer(offer), Some(to)) => {
            format!(" {ask} {} com portes incluídos{to}?", euros(offer))
        }
        (PitchText::Offer(offer), None) => format!(" {ask} por {}?", euros(offer)),
        (PitchText::Settle(offer), Some(to)) => {
            format!(" Ofereço {}, com portes incluídos{to}.", euros(offer))
        }
        (PitchText::Settle(offer), None) => format!(" Ofereço {}.", euros(offer)),
        (PitchText::SettleAtAsking, Some(to)) => {
            format!(" {AT_ASKING}, com portes incluídos{to}.")
        }
        (PitchText::SettleAtAsking, None) => format!(" {AT_ASKING}."),
    };
    body.push_str(&price_part);
    body.push_str(&delivery_part(&plan.delivery, plan.payment));
    body
}

fn delivery_part(delivery: &Delivery, payment: Option<Payment>) -> String {
    match delivery {
        Delivery::None => String::new(),
        Delivery::Pickup { place, today } => format!(
            " Posso ir buscar{}{}{}.",
            place.as_deref().map(local_phrase).unwrap_or_default(),
            if *today { " hoje" } else { "" },
            match payment {
                Some(Payment::Cash) => PICKUP_CASH,
                Some(Payment::MbWay) => PICKUP_MB_WAY,
                Some(Payment::BankTransfer | Payment::OlxPay) | None => "",
            }
        ),
        Delivery::Shipping { .. } => match payment {
            Some(Payment::BankTransfer) => SHIP_TRANSFER,
            Some(Payment::OlxPay) => SHIP_OLX_PAY,
            Some(Payment::Cash | Payment::MbWay) | None => "",
        }
        .to_string(),
    }
}

/// The ad's title up to its first separator, without a leading "Vendo", the seller's terms
/// ("urgente", "preço fixo", "só levantamento") or trailing punctuation:
/// "Vendo PS5 Slim urgente, como nova" -> "PS5 Slim"
fn item_name(title: &str) -> Option<String> {
    let head = before_separator(title);
    let words: Vec<&str> = head.split_whitespace().collect();
    let start = usize::from(
        words.first().is_some_and(|first| SALE_WORDS.contains(&first.to_lowercase().as_str())),
    );
    let item = without_seller_terms(&words[start..]).join(" ");
    let item = item.trim_end_matches(TITLE_PUNCTUATION).trim();
    (!item.is_empty()).then(|| item.to_string())
}

/// The item's first few words: "iPhone 13 Pro Max 256GB" -> "iPhone 13 Pro"
fn model_name(item: &str) -> Option<String> {
    let model = item.split_whitespace().take(MODEL_WORDS).collect::<Vec<_>>().join(" ");
    (!model.is_empty()).then_some(model)
}

fn before_separator(title: &str) -> &str {
    let mut head = title.split(MODEL_SEPARATORS).next().unwrap_or(title);
    for dash in MODEL_DASHES {
        head = head.split(dash).next().unwrap_or(head);
    }
    head
}

/// The words before the first flag or delivery phrase
fn without_seller_terms<'a, 'b>(words: &'a [&'b str]) -> &'a [&'b str] {
    let has_terms = |part: &[&str]| {
        let text = part.join(" ");
        !detect_flags(&text, None).is_empty()
            || mentions_any(&text, PICKUP_ONLY_PHRASES)
            || mentions_any(&text, SHIPPING_ONLY_PHRASES)
    };
    let Some(end) = (0..words.len()).find(|end| has_terms(&words[..=*end])) else {
        return words;
    };
    let start = (0..=end).rev().find(|start| has_terms(&words[*start..=end])).unwrap_or(0);
    &words[..start]
}

const fn greeting(tone: Tone, hour: u32) -> &'static str {
    match tone {
        Tone::Informal => INFORMAL_GREETING,
        Tone::Formal if hour < MORNING_END_HOUR => "Bom dia",
        Tone::Formal if hour < AFTERNOON_END_HOUR => "Boa tarde",
        Tone::Formal => "Boa noite",
    }
}

fn sign_off(name: Option<&str>) -> String {
    name.map(str::trim)
        .filter(|name| !name.is_empty())
        .map_or_else(|| SIGN_OFF_PREFIX.to_string(), |name| format!("{SIGN_OFF_PREFIX}, {name}"))
}

fn local_phrase(town: &str) -> String {
    if town.eq_ignore_ascii_case("porto") { " ao Porto".to_string() } else { format!(" a {town}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ITEM: &str = "PS5 Slim";

    fn settings() -> DraftSettings {
        DraftSettings {
            tone: Tone::Formal,
            sign_off: Some("Gonçalo Gouveia".to_string()),
            town: Some("Coimbra".to_string()),
            pickup: false,
            shipping: false,
            payment: Vec::new(),
        }
    }

    fn listing() -> ListingFacts {
        ListingFacts {
            title: ITEM.to_string(),
            description: None,
            city: Some("Coimbra".to_string()),
            asking: Some(250.0),
            flags: Vec::new(),
        }
    }

    fn proposal(pitch: Pitch) -> Proposal {
        Proposal { pitch, arithmetic: "offer".to_string() }
    }

    fn draft(pitch: Pitch, settings: &DraftSettings, listing: &ListingFacts) -> Draft {
        draft_message(&proposal(pitch), listing, settings, 10).unwrap()
    }

    #[test]
    fn test_template_selection_across_settings_and_listings() {
        let pickup = DraftSettings { pickup: true, ..settings() };
        let shipping = DraftSettings { shipping: true, ..settings() };
        let both = DraftSettings { pickup: true, shipping: true, ..settings() };
        let urgent = ListingFacts { flags: vec![ListingFlag::Urgent], ..listing() };
        let far = ListingFacts { city: Some("Porto".to_string()), ..listing() };
        let pickup_only = ListingFacts { title: "PS5 Slim só levantamento".into(), ..far.clone() };
        let ships_only = ListingFacts { title: "PS5 Slim, só envio".into(), ..listing() };
        let no_city = ListingFacts { city: None, ..listing() };
        let cases = [
            (
                Pitch::Offer(210.0),
                settings(),
                listing(),
                "Bom dia, vi o seu anúncio de PS5 Slim. Ainda está disponível? Pode fazer por 210€?",
            ),
            (
                Pitch::Offer(210.0),
                pickup.clone(),
                listing(),
                "Bom dia, vi o seu anúncio de PS5 Slim. Ainda está disponível? Pode fazer por 210€? Posso ir buscar a Coimbra.",
            ),
            (
                Pitch::Offer(210.0),
                pickup.clone(),
                urgent.clone(),
                "Bom dia, vi o seu anúncio de PS5 Slim. Ainda está disponível? Pode fazer por 210€? Posso ir buscar a Coimbra hoje.",
            ),
            (
                Pitch::Offer(210.0),
                both.clone(),
                far.clone(),
                "Bom dia, vi o seu anúncio de PS5 Slim. Ainda está disponível? Pode fazer 210€ com portes incluídos para Coimbra?",
            ),
            (
                Pitch::Offer(210.0),
                pickup.clone(),
                far,
                "Bom dia, vi o seu anúncio de PS5 Slim. Ainda está disponível? Pode fazer por 210€?",
            ),
            (
                Pitch::Offer(210.0),
                shipping.clone(),
                pickup_only,
                "Bom dia, vi o seu anúncio de PS5 Slim. Ainda está disponível? Pode fazer por 210€?",
            ),
            (
                Pitch::Offer(210.0),
                both.clone(),
                ships_only,
                "Bom dia, vi o seu anúncio de PS5 Slim. Ainda está disponível? Pode fazer 210€ com portes incluídos para Coimbra?",
            ),
            (
                Pitch::Offer(210.0),
                pickup.clone(),
                no_city,
                "Bom dia, vi o seu anúncio de PS5 Slim. Ainda está disponível? Pode fazer por 210€?",
            ),
            (
                Pitch::SettleOffer(230.0),
                pickup.clone(),
                listing(),
                "Bom dia, vi o seu anúncio de PS5 Slim. Ainda está disponível? Ofereço 230€. Posso ir buscar a Coimbra.",
            ),
            (
                Pitch::SettleOffer(250.0),
                pickup,
                urgent.clone(),
                "Bom dia, vi o seu anúncio de PS5 Slim. Ainda está disponível? Fico já pelo preço pedido. Posso ir buscar a Coimbra hoje.",
            ),
            (
                Pitch::SettleOffer(230.0),
                shipping,
                listing(),
                "Bom dia, vi o seu anúncio de PS5 Slim. Ainda está disponível? Ofereço 230€, com portes incluídos para Coimbra.",
            ),
            (
                Pitch::AskAvailability,
                both,
                urgent,
                "Bom dia, vi o seu anúncio de PS5 Slim. Ainda está disponível?",
            ),
        ];
        for (pitch, settings, listing, expected) in cases {
            assert_eq!(draft(pitch, &settings, &listing).body, expected, "{pitch:?} {listing:?}");
        }
    }

    #[test]
    fn test_one_benefit_at_most_and_only_a_payment_that_fits() {
        let ranked = vec![Payment::BankTransfer, Payment::MbWay, Payment::Cash];
        let pickup = DraftSettings { pickup: true, payment: ranked.clone(), ..settings() };
        let shipping = DraftSettings { shipping: true, payment: ranked, ..settings() };
        let cash_only = DraftSettings { payment: vec![Payment::Cash], ..shipping.clone() };
        let urgent = ListingFacts { flags: vec![ListingFlag::Urgent], ..listing() };
        let cases = [
            (&pickup, listing(), "Posso ir buscar a Coimbra e pagar por MB Way."),
            (&pickup, urgent, "Posso ir buscar a Coimbra hoje."),
            (&shipping, listing(), "para Coimbra? Posso pagar por transferência."),
            (&cash_only, listing(), "com portes incluídos para Coimbra?"),
        ];
        for (settings, listing, ending) in cases {
            let body = draft(Pitch::Offer(210.0), settings, &listing).body;
            assert!(body.ends_with(ending), "{body}");
        }
    }

    #[test]
    fn test_olx_pay_is_offered_with_shipping() {
        let settings =
            DraftSettings { shipping: true, payment: vec![Payment::OlxPay], ..settings() };
        let body = draft(Pitch::Offer(210.0), &settings, &listing()).body;
        assert!(body.ends_with("Posso pagar pelo OLX."), "{body}");
    }

    #[test]
    fn test_seller_text_rules_out_shipping_or_pickup() {
        let cases = [
            ("só levantamento", true, false),
            ("Não envio", true, false),
            ("não faço envios", true, false),
            ("entrega apenas em mão", true, false),
            ("apenas envio", false, true),
            ("não entrego em mão", false, true),
            ("pagamento só em mão", false, false),
            ("envio para todo o país", false, false),
        ];
        for (text, pickup_only, shipping_only) in cases {
            assert_eq!(
                (
                    mentions_any(text, PICKUP_ONLY_PHRASES),
                    mentions_any(text, SHIPPING_ONLY_PHRASES)
                ),
                (pickup_only, shipping_only),
                "{text}"
            );
        }
    }

    #[test]
    fn test_description_counts_as_the_seller_text() {
        let settings = DraftSettings { shipping: true, ..settings() };
        let listing =
            ListingFacts { description: Some("Não envio, só em mão.".to_string()), ..listing() };
        let draft = draft(Pitch::Offer(210.0), &settings, &listing);
        assert!(!draft.body.contains("portes"), "{}", draft.body);
        assert!(draft.why.contains("no shipping: the seller says pickup only"), "{}", draft.why);
    }

    #[test]
    fn test_town_matching_ignores_case_accents_and_the_area_after_a_comma() {
        let cases = [
            (Some("Lisboa, Alvalade"), Some("lisboa"), Nearness::SameTown("lisboa".into())),
            (Some("Évora"), Some("Evora"), Nearness::SameTown("Evora".into())),
            (Some("Vila Real"), Some("Vila"), Nearness::OtherTown("Vila".into())),
            (None, Some("Lisboa"), Nearness::Unknown),
            (Some("Lisboa"), None, Nearness::Unknown),
            (Some("Lisboa"), Some(" "), Nearness::Unknown),
        ];
        for (town, city, expected) in cases {
            assert_eq!(nearness(town, city), expected, "{town:?} {city:?}");
        }
    }

    #[test]
    fn test_drop_order_is_payment_then_pickup_detail_then_model_then_item() {
        let settings = DraftSettings { pickup: true, payment: vec![Payment::MbWay], ..settings() };
        let cases = [
            (
                "PS5 Slim Digital",
                "Bom dia, vi o seu anúncio de PS5 Slim Digital. Ainda está disponível? Pode fazer por 210€? Posso ir buscar a Coimbra e pagar por MB Way.",
                "",
            ),
            (
                "PS5 Slim Digital 1TB com dois comandos e jogos",
                "Bom dia, vi o seu anúncio de PS5 Slim Digital 1TB com dois comandos e jogos. Ainda está disponível? Pode fazer por 210€? Posso ir buscar a Coimbra.",
                " · dropped to fit 160: payment",
            ),
            (
                "PS5 Slim Digital 1TB com dois comandos jogos e caixa original",
                "Bom dia, vi o seu anúncio de PS5 Slim Digital 1TB com dois comandos jogos e caixa original. Ainda está disponível? Pode fazer por 210€? Posso ir buscar.",
                " · dropped to fit 160: payment, pickup detail",
            ),
            (
                "PS5 Slim Digital 1TB com dois comandos três jogos caixa original e fatura",
                "Bom dia, vi o seu anúncio de PS5 Slim Digital. Ainda está disponível? Pode fazer por 210€? Posso ir buscar.",
                " · dropped to fit 160: payment, pickup detail, item → model",
            ),
        ];
        for (title, body, dropped) in cases {
            let listing = ListingFacts { title: title.to_string(), ..listing() };
            let draft = draft(Pitch::Offer(210.0), &settings, &listing);
            let why_end = &draft.why[draft.why.len() - dropped.len()..];
            assert_eq!((draft.body.as_str(), why_end), (body, dropped), "{title}");
        }
    }

    #[test]
    fn test_item_is_dropped_when_even_the_model_is_too_long() {
        let listing = ListingFacts { title: "x".repeat(200), ..listing() };
        let draft = draft(Pitch::Offer(210.0), &settings(), &listing);
        assert_eq!(
            draft.body,
            "Bom dia, vi o seu anúncio. Ainda está disponível? Pode fazer por 210€?"
        );
    }

    #[test]
    fn test_no_draft_when_the_message_cannot_fit() {
        let draft = draft_message(&proposal(Pitch::Offer(1e170)), &listing(), &settings(), 10);
        assert_eq!(draft, None);
    }

    #[test]
    fn test_informal_tone_uses_olá_and_tu_forms() {
        let settings = DraftSettings { tone: Tone::Informal, ..settings() };
        let body = draft(Pitch::Offer(210.0), &settings, &listing()).body;
        assert_eq!(
            body,
            "Olá, vi o teu anúncio de PS5 Slim. Ainda está disponível? Fazes por 210€?"
        );
    }

    #[test]
    fn test_formal_greeting_follows_the_time_of_day() {
        let cases = [(9, "Bom dia"), (15, "Boa tarde"), (21, "Boa noite")];
        for (hour, expected) in cases {
            let draft =
                draft_message(&proposal(Pitch::AskAvailability), &listing(), &settings(), hour);
            assert!(draft.unwrap().body.starts_with(expected), "{hour}");
        }
    }

    #[test]
    fn test_never_pt_br_never_tu_when_formal_and_no_invented_claims() {
        let all = DraftSettings {
            pickup: true,
            shipping: true,
            payment: Payment::ALL.to_vec(),
            ..settings()
        };
        let flags = [
            vec![ListingFlag::New],
            vec![ListingFlag::GreatCondition, ListingFlag::Urgent],
            vec![ListingFlag::NonNegotiable],
        ];
        let banned = [
            "você",
            "voce",
            "Oi",
            "frete",
            "pegar",
            "celular",
            "tu ",
            "teu",
            "defeito",
            "risco",
            "estragad",
            "vi mais barato",
            "outra proposta",
        ];
        for flags in flags {
            for pitch in [Pitch::AskAvailability, Pitch::Offer(210.0), Pitch::SettleOffer(230.0)] {
                for city in [Some("Coimbra".to_string()), Some("Faro".to_string())] {
                    let listing = ListingFacts { flags: flags.clone(), city, ..listing() };
                    let body = draft(pitch, &all, &listing).body;
                    let found: Vec<_> = banned.iter().filter(|word| body.contains(*word)).collect();
                    assert!(found.is_empty(), "{found:?} in {body}");
                }
            }
        }
    }

    #[test]
    fn test_why_names_the_template_inputs_and_arithmetic() {
        let settings = DraftSettings { pickup: true, payment: vec![Payment::Cash], ..settings() };
        let proposal = Proposal {
            pitch: Pitch::Offer(190.0),
            arithmetic: "offer 190€ = min(0.85·P, 0.9·M) (P 225€, M 230€)".to_string(),
        };
        let draft = draft_message(&proposal, &listing(), &settings, 10).unwrap();
        assert_eq!(
            draft.why,
            "template: negotiate + pickup, formal · pickup: listing in Coimbra, your town · payment: cash (rank 1) · offer 190€ = min(0.85·P, 0.9·M) (P 225€, M 230€)"
        );
    }

    #[test]
    fn test_why_explains_a_missing_pickup_and_payment() {
        let settings = DraftSettings {
            pickup: true,
            shipping: true,
            town: None,
            payment: vec![Payment::Cash],
            ..settings()
        };
        let draft = draft(Pitch::Offer(210.0), &settings, &listing());
        assert_eq!(
            draft.why,
            "template: negotiate + shipping, formal · no pickup: the listing's town or yours is unknown · shipping: no town set, so no address · payment: none of your ranked methods fits · offer"
        );
    }

    #[test]
    fn test_item_name_drops_the_sale_word_and_shortens_to_the_model() {
        let cases = [
            ("Vendo PS5 Slim!!", Some("PS5 Slim"), Some("PS5 Slim")),
            (
                "iPhone 13 Pro Max 256GB - como novo",
                Some("iPhone 13 Pro Max 256GB"),
                Some("iPhone 13 Pro"),
            ),
            ("Router Wi-Fi 6 TP-Link", Some("Router Wi-Fi 6 TP-Link"), Some("Router Wi-Fi 6")),
            ("PS5 Slim urgente, com 2 comandos", Some("PS5 Slim"), Some("PS5 Slim")),
            ("Cadeira gaming preço fixo", Some("Cadeira gaming"), Some("Cadeira gaming")),
            ("Bicicleta BTT só levantamento", Some("Bicicleta BTT"), Some("Bicicleta BTT")),
            ("Sofá não negociável", Some("Sofá"), Some("Sofá")),
            ("URGENTE", None, None),
            ("  ", None, None),
        ];
        for (title, item, model) in cases {
            let name = item_name(title);
            assert_eq!(
                (name.as_deref(), name.as_deref().and_then(model_name).as_deref()),
                (item, model),
                "{title}"
            );
        }
    }

    #[test]
    fn test_sign_off_is_on_its_own_line_and_not_counted() {
        let draft = draft(Pitch::AskAvailability, &settings(), &listing());
        assert_eq!(
            (draft.full_text(), draft.count()),
            (
                "Bom dia, vi o seu anúncio de PS5 Slim. Ainda está disponível?\nCumprimentos, Gonçalo Gouveia"
                    .to_string(),
                61
            )
        );
    }

    #[test]
    fn test_porto_takes_the_article() {
        let settings = DraftSettings { pickup: true, town: Some("Porto".into()), ..settings() };
        let listing = ListingFacts { city: Some("Porto".to_string()), ..listing() };
        let body = draft(Pitch::Offer(210.0), &settings, &listing).body;
        assert!(body.ends_with("Posso ir buscar ao Porto."), "{body}");
    }
}
