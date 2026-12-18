use serde::Deserialize;

use crate::campaign::opportunity::{Chip, Filter, SortOrder};
use crate::campaign::wizard::Fields;
use crate::preferences::PreferenceFields;

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct ChatForm {
    pub step: String,
    /// Reopens this step's question (an answer's Edit button), keeping every answer
    pub goto: String,
    /// Set while changing an earlier answer: once every answer is valid, go to the summary
    pub editing: String,
    pub action: String,
    pub product: String,
    pub price_min: String,
    pub price_max: String,
    pub place: String,
    pub intent: String,
    pub ceiling: String,
}

impl ChatForm {
    pub fn fields(&self) -> Fields {
        Fields {
            product: self.product.clone(),
            price_min: self.price_min.clone(),
            price_max: self.price_max.clone(),
            place: self.place.clone(),
            intent: self.intent.clone(),
            ceiling: self.ceiling.clone(),
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct OpportunityQuery {
    pub urgent: String,
    pub new: String,
    pub great: String,
    pub below_average: String,
    pub hide_fixed: String,
    pub min_price: String,
    pub max_price: String,
    pub sort: String,
}

impl OpportunityQuery {
    pub fn filter(&self) -> Filter {
        let switches = [
            (Chip::Urgent, &self.urgent),
            (Chip::New, &self.new),
            (Chip::Great, &self.great),
            (Chip::BelowAverage, &self.below_average),
            (Chip::HideFixed, &self.hide_fixed),
        ];
        Filter {
            chips: switches
                .into_iter()
                .filter(|(_, value)| value.as_str() == ON)
                .map(|(chip, _)| chip)
                .collect(),
            min_price: parse_bound(&self.min_price),
            max_price: parse_bound(&self.max_price),
            sort: SortOrder::parse(&self.sort).unwrap_or_default(),
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct SettingsForm {
    pub town: String,
    pub radius_km: String,
    pub district: String,
    pub pickup: Option<String>,
    pub shipping: Option<String>,
    pub tone: String,
    pub sign_off: String,
    pub payment_1: String,
    pub payment_2: String,
    pub payment_3: String,
    pub payment_4: String,
}

impl SettingsForm {
    pub fn into_fields(self) -> PreferenceFields {
        PreferenceFields {
            town: self.town,
            radius_km: self.radius_km,
            district: self.district,
            pickup: self.pickup.is_some(),
            shipping: self.shipping.is_some(),
            tone: self.tone,
            sign_off: self.sign_off,
            payment: vec![self.payment_1, self.payment_2, self.payment_3, self.payment_4],
        }
    }
}

/// The typed-in `OpenRouter` key. Not `Debug`, so it cannot reach a log by accident.
#[derive(Default, Deserialize)]
#[serde(default)]
pub struct LlmKeyForm {
    pub api_key: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct LlmModelForm {
    pub provider: String,
    pub model: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct LlmCapForm {
    pub cap_unit: String,
    pub cap_amount: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct SavedQuery {
    pub saved: String,
    pub notice: String,
}

const ON: &str = "1";

fn parse_bound(value: &str) -> Option<f64> {
    value.trim().parse::<f64>().ok().filter(|bound| bound.is_finite() && *bound >= 0.0)
}

/// The Send button posts the draft text the user saw
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct SendForm {
    pub text: String,
}
