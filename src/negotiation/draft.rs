//! PT-PT first messages built from the #14 templates. Nothing here sends anything: the user
//! copies the text into OLX by hand.

pub const MESSAGE_LIMIT: usize = 160;
const SIGN_OFF_PREFIX: &str = "Cumprimentos";
const INFORMAL_GREETING: &str = "Olá";
const MORNING_END_HOUR: u32 = 13;
const AFTERNOON_END_HOUR: u32 = 20;
const SETTLE_CASH: &str = "em dinheiro";
const SETTLE_MB_WAY: &str = "por MB Way";
const PICKUP_CASH: &str = " e pagar em mão";
const PICKUP_MB_WAY: &str = " e pagar por MB Way";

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
    pub top_payment: Option<Payment>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Pitch {
    AskAvailability,
    Offer(f64),
    SettleOffer(f64),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Draft {
    pub body: String,
    pub sign_off: String,
}

impl Draft {
    pub fn count(&self) -> usize {
        self.body.chars().count()
    }

    pub fn full_text(&self) -> String {
        format!("{}\n{}", self.body, self.sign_off)
    }
}

pub fn draft_message(pitch: Pitch, settings: &DraftSettings, hour: u32) -> Option<Draft> {
    let greeting = greeting(settings.tone, hour);
    let body = candidates(pitch, settings, greeting)
        .into_iter()
        .find(|body| body.chars().count() <= MESSAGE_LIMIT)?;
    Some(Draft { body, sign_off: sign_off(settings.sign_off.as_deref()) })
}

fn candidates(pitch: Pitch, settings: &DraftSettings, greeting: &str) -> Vec<String> {
    match pitch {
        Pitch::AskAvailability => {
            vec![format!("{greeting}, vi o seu anúncio. Ainda está disponível?")]
        }
        Pitch::Offer(offer) => offer_candidates(greeting, offer, settings),
        Pitch::SettleOffer(offer) => vec![format!(
            "{greeting}, tenho interesse no anúncio. Ofereço {}€, com pagamento na hora{}.",
            price(offer),
            settle_payment(settings.top_payment)
        )],
    }
}

fn offer_candidates(greeting: &str, offer: f64, settings: &DraftSettings) -> Vec<String> {
    let mut candidates = Vec::with_capacity(4);
    if let (true, Some(town)) = (settings.pickup, settings.town.as_deref()) {
        candidates.push(format!(
            "{greeting}, ainda está disponível? Pode fazer por {}€? Posso ir buscar {}{}.",
            price(offer),
            local_phrase(town),
            pickup_payment(settings.top_payment)
        ));
    }
    if settings.shipping {
        let destination =
            settings.town.as_deref().map(|town| format!(" para {town}")).unwrap_or_default();
        candidates.push(format!(
            "{greeting}, ainda está disponível? Pode fazer {}€ com portes incluídos{destination}?",
            price(offer)
        ));
    }
    candidates.push(format!(
        "{greeting}, vi o seu anúncio. Ainda está disponível? Pode fazer por {}€?",
        price(offer)
    ));
    candidates.push(format!("{greeting}, ainda está disponível? Aceita {}€?", price(offer)));
    candidates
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

fn price(offer: f64) -> String {
    format!("{offer:.0}")
}

fn local_phrase(town: &str) -> String {
    if town.eq_ignore_ascii_case("porto") { "ao Porto".to_string() } else { format!("a {town}") }
}

const fn pickup_payment(payment: Option<Payment>) -> &'static str {
    match payment {
        Some(Payment::Cash) => PICKUP_CASH,
        Some(Payment::MbWay) => PICKUP_MB_WAY,
        Some(Payment::BankTransfer | Payment::OlxPay) | None => "",
    }
}

fn settle_payment(payment: Option<Payment>) -> String {
    match payment {
        Some(Payment::Cash) => format!(" {SETTLE_CASH}"),
        Some(Payment::MbWay) => format!(" {SETTLE_MB_WAY}"),
        Some(Payment::BankTransfer | Payment::OlxPay) | None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> DraftSettings {
        DraftSettings {
            tone: Tone::Formal,
            sign_off: Some("Gonçalo Gouveia".to_string()),
            town: Some("Lisboa".to_string()),
            pickup: false,
            shipping: false,
            top_payment: None,
        }
    }

    fn body(pitch: Pitch, settings: &DraftSettings, hour: u32) -> String {
        draft_message(pitch, settings, hour).unwrap().body
    }

    #[test]
    fn test_default_offer_uses_the_first_template() {
        let text = body(Pitch::Offer(630.0), &settings(), 10);
        assert_eq!(text, "Bom dia, vi o seu anúncio. Ainda está disponível? Pode fazer por 630€?");
    }

    #[test]
    fn test_pickup_offer_names_the_town_and_top_payment() {
        let settings = DraftSettings {
            pickup: true,
            top_payment: Some(Payment::Cash),
            town: Some("Porto".to_string()),
            ..settings()
        };
        let text = body(Pitch::Offer(190.0), &settings, 15);
        assert_eq!(
            text,
            "Boa tarde, ainda está disponível? Pode fazer por 190€? Posso ir buscar ao Porto e pagar em mão."
        );
    }

    #[test]
    fn test_shipping_offer_names_the_town_when_set() {
        let settings = DraftSettings { shipping: true, ..settings() };
        let text = body(Pitch::Offer(50.0), &settings, 21);
        assert_eq!(
            text,
            "Boa noite, ainda está disponível? Pode fazer 50€ com portes incluídos para Lisboa?"
        );
    }

    #[test]
    fn test_shipping_offer_without_a_town_drops_the_destination() {
        let settings = DraftSettings { shipping: true, town: None, ..settings() };
        let text = body(Pitch::Offer(50.0), &settings, 9);
        assert_eq!(text, "Bom dia, ainda está disponível? Pode fazer 50€ com portes incluídos?");
    }

    #[test]
    fn test_informal_tone_uses_olá() {
        let settings = DraftSettings { tone: Tone::Informal, ..settings() };
        let text = body(Pitch::Offer(630.0), &settings, 10);
        assert!(text.starts_with("Olá, "), "{text}");
    }

    #[test]
    fn test_settle_offer_mentions_mb_way_when_it_is_the_top_payment() {
        let settings = DraftSettings { top_payment: Some(Payment::MbWay), ..settings() };
        let text = body(Pitch::SettleOffer(370.0), &settings, 14);
        assert_eq!(
            text,
            "Boa tarde, tenho interesse no anúncio. Ofereço 370€, com pagamento na hora por MB Way."
        );
    }

    #[test]
    fn test_ask_availability_has_no_offer() {
        let text = body(Pitch::AskAvailability, &settings(), 10);
        assert_eq!(text, "Bom dia, vi o seu anúncio. Ainda está disponível?");
    }

    #[test]
    fn test_sign_off_is_on_its_own_line_and_not_counted() {
        let draft = draft_message(Pitch::Offer(630.0), &settings(), 10).unwrap();
        assert_eq!(
            draft.full_text(),
            "Bom dia, vi o seu anúncio. Ainda está disponível? Pode fazer por 630€?\nCumprimentos, Gonçalo Gouveia"
        );
    }

    #[test]
    fn test_count_is_characters_before_the_sign_off() {
        let draft = draft_message(Pitch::Offer(630.0), &settings(), 10).unwrap();
        assert_eq!(draft.count(), 70);
    }

    #[test]
    fn test_long_town_drops_the_shipping_template() {
        let town = "a".repeat(120);
        let settings = DraftSettings { shipping: true, town: Some(town), ..settings() };
        let text = body(Pitch::Offer(50.0), &settings, 10);
        assert_eq!(text, "Bom dia, vi o seu anúncio. Ainda está disponível? Pode fazer por 50€?");
    }

    #[test]
    fn test_shortest_template_is_the_last_resort() {
        let candidates = candidates(Pitch::Offer(50.0), &settings(), "Olá");
        let last = candidates.last().unwrap();
        assert_eq!(last, "Olá, ainda está disponível? Aceita 50€?");
    }

    #[test]
    fn test_no_draft_when_the_message_cannot_fit() {
        let draft = draft_message(Pitch::SettleOffer(1e170), &settings(), 10);
        assert_eq!(draft, None);
    }
}
