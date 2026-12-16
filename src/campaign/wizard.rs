//! The guided chat that collects a campaign's settings, one step at a time. Every step is checked
//! again on launch, so a hand-edited form cannot skip a rule.

use super::Intent;

pub const PRODUCT_LIMIT: usize = 100;
pub const PLACE_LIMIT: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Product,
    Price,
    Place,
    Intent,
    Ceiling,
    Summary,
}

impl Step {
    pub const ALL: [Self; 6] =
        [Self::Product, Self::Price, Self::Place, Self::Intent, Self::Ceiling, Self::Summary];

    pub fn parse(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|step| step.key() == key)
    }

    pub const fn key(self) -> &'static str {
        match self {
            Self::Product => "product",
            Self::Price => "price",
            Self::Place => "place",
            Self::Intent => "intent",
            Self::Ceiling => "ceiling",
            Self::Summary => "summary",
        }
    }

    pub const fn next(self) -> Self {
        match self {
            Self::Product => Self::Price,
            Self::Price => Self::Place,
            Self::Place => Self::Intent,
            Self::Intent => Self::Ceiling,
            Self::Ceiling | Self::Summary => Self::Summary,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Fields {
    pub product: String,
    pub price_min: String,
    pub price_max: String,
    pub place: String,
    pub intent: String,
    pub ceiling: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Answers {
    pub product: String,
    pub min_price: Option<f64>,
    pub max_price: Option<f64>,
    pub place: Option<String>,
    pub intent: Intent,
    pub ceiling: Option<f64>,
}

pub fn check_step(step: Step, fields: &Fields) -> Result<(), String> {
    match step {
        Step::Product => product(&fields.product).map(drop),
        Step::Price => prices(fields).map(drop),
        Step::Place => place(&fields.place).map(drop),
        Step::Intent => intent(&fields.intent).map(drop),
        Step::Ceiling => ceiling(fields).map(drop),
        Step::Summary => check(fields).map(drop),
    }
}

pub fn check(fields: &Fields) -> Result<Answers, String> {
    let product = product(&fields.product)?;
    let (min_price, max_price) = prices(fields)?;
    let place = place(&fields.place)?;
    let intent = intent(&fields.intent)?;
    let ceiling = ceiling(fields)?;
    Ok(Answers { product, min_price, max_price, place, intent, ceiling })
}

fn product(raw: &str) -> Result<String, String> {
    let product = raw.trim();
    if product.is_empty() {
        return Err("Tell me the product model, for example Xiaomi TV A2 55.".to_string());
    }
    single_line(product, PRODUCT_LIMIT, "The product model")?;
    Ok(product.to_string())
}

fn place(raw: &str) -> Result<Option<String>, String> {
    let place = raw.trim();
    if place.is_empty() {
        return Ok(None);
    }
    single_line(place, PLACE_LIMIT, "The place")?;
    Ok(Some(place.to_string()))
}

fn prices(fields: &Fields) -> Result<(Option<f64>, Option<f64>), String> {
    let min = parse_euros(&fields.price_min)?;
    let max = parse_euros(&fields.price_max)?;
    if let (Some(min), Some(max)) = (min, max) {
        if min > max {
            return Err("The lowest price is above the highest.".to_string());
        }
    }
    Ok((min, max))
}

fn intent(raw: &str) -> Result<Intent, String> {
    Intent::parse(raw.trim()).ok_or_else(|| "Choose discount or deal.".to_string())
}

fn ceiling(fields: &Fields) -> Result<Option<f64>, String> {
    let value = parse_euros(&fields.ceiling)?;
    match (intent(&fields.intent)?, value) {
        (Intent::Deal, None) => Err("A deal needs a ceiling: the most you would pay.".to_string()),
        (_, Some(value)) if value <= 0.0 => Err("The ceiling must be above zero.".to_string()),
        (_, value) => Ok(value),
    }
}

pub fn parse_euros(raw: &str) -> Result<Option<f64>, String> {
    let trimmed = raw.trim().trim_end_matches('€').trim().replace(',', ".");
    if trimmed.is_empty() {
        return Ok(None);
    }
    match trimmed.parse::<f64>() {
        Ok(value) if value.is_finite() && value >= 0.0 => Ok(Some(value)),
        _ => Err(format!("{} is not a price in euros.", raw.trim())),
    }
}

fn single_line(value: &str, limit: usize, what: &str) -> Result<(), String> {
    if value.chars().any(char::is_control) {
        return Err(format!("{what} must be one line."));
    }
    if value.chars().count() > limit {
        return Err(format!("{what} is longer than {limit} characters."));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields() -> Fields {
        Fields {
            product: "Xiaomi TV A2 55".to_string(),
            price_min: String::new(),
            price_max: "300".to_string(),
            place: "Coimbra".to_string(),
            intent: "discount".to_string(),
            ceiling: String::new(),
        }
    }

    #[test]
    fn test_complete_discount_campaign_checks() {
        let expected = Answers {
            product: "Xiaomi TV A2 55".to_string(),
            min_price: None,
            max_price: Some(300.0),
            place: Some("Coimbra".to_string()),
            intent: Intent::Discount,
            ceiling: None,
        };
        assert_eq!(check(&fields()), Ok(expected));
    }

    #[test]
    fn test_deal_needs_a_ceiling() {
        let fields = Fields { intent: "deal".to_string(), ..fields() };
        assert_eq!(
            check_step(Step::Ceiling, &fields),
            Err("A deal needs a ceiling: the most you would pay.".to_string())
        );
    }

    #[test]
    fn test_discount_ceiling_is_optional_and_parsed_with_euro_sign() {
        let fields = Fields { ceiling: " 250,5 € ".to_string(), ..fields() };
        assert_eq!(check(&fields).unwrap().ceiling, Some(250.5));
    }

    #[test]
    fn test_price_range_must_be_ordered() {
        let fields = Fields { price_min: "400".to_string(), ..fields() };
        assert_eq!(
            check_step(Step::Price, &fields),
            Err("The lowest price is above the highest.".to_string())
        );
    }

    #[test]
    fn test_empty_place_is_none() {
        let fields = Fields { place: "  ".to_string(), ..fields() };
        assert_eq!(check(&fields).unwrap().place, None);
    }

    #[test]
    fn test_product_is_required() {
        let fields = Fields { product: " ".to_string(), ..fields() };
        assert!(check_step(Step::Product, &fields).unwrap_err().starts_with("Tell me the product"));
    }

    #[test]
    fn test_unknown_intent_is_rejected() {
        let fields = Fields { intent: "haggle".to_string(), ..fields() };
        assert_eq!(check_step(Step::Intent, &fields), Err("Choose discount or deal.".to_string()));
    }

    #[test]
    fn test_parse_euros_table() {
        let cases = [
            ("", Ok(None)),
            ("300", Ok(Some(300.0))),
            ("12,5€", Ok(Some(12.5))),
            ("0", Ok(Some(0.0))),
            ("-3", Err("-3 is not a price in euros.".to_string())),
            ("abc", Err("abc is not a price in euros.".to_string())),
            ("inf", Err("inf is not a price in euros.".to_string())),
        ];
        for (raw, expected) in cases {
            assert_eq!(parse_euros(raw), expected, "{raw:?}");
        }
    }

    #[test]
    fn test_steps_advance_to_the_summary() {
        let mut walked = vec![Step::Product];
        while let Some(next) = walked.last().copied().filter(|step| *step != Step::Summary) {
            walked.push(next.next());
        }
        let keys: Vec<&str> = walked.into_iter().map(Step::key).collect();
        assert_eq!(keys, ["product", "price", "place", "intent", "ceiling", "summary"]);
    }
}
