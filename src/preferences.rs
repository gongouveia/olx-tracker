//! Global defaults for every campaign, set in the settings window. They live in the `[olx]`
//! section of `settings.toml`, next to `olx.my_address`, and are never secrets.

use anyhow::Result;
use toml::{Table, Value};

use crate::negotiation::{DraftSettings, Payment, Tone};
use crate::settings::SettingsStore;

const TOWN_KEY: &str = "my_address";
const RADIUS_KEY: &str = "radius_km";
const DISTRICT_KEY: &str = "district";
const PICKUP_KEY: &str = "pickup";
const SHIPPING_KEY: &str = "shipping";
const TONE_KEY: &str = "tone";
const SIGN_OFF_KEY: &str = "sign_off";
const PAYMENT_KEY: &str = "payment_methods";
pub const DEFAULT_RADIUS_KM: u32 = 10;
const MAX_RADIUS_KM: u32 = 500;
const MAX_TOWN_CHARS: usize = 100;
const MAX_DISTRICT_CHARS: usize = 100;
const MAX_SIGN_OFF_CHARS: usize = 60;
pub const MAX_PAYMENT_RANKS: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preferences {
    pub town: Option<String>,
    pub radius_km: u32,
    pub district: Option<String>,
    pub pickup: bool,
    pub shipping: bool,
    pub tone: Tone,
    pub sign_off: Option<String>,
    pub payment: Vec<Payment>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            town: None,
            radius_km: DEFAULT_RADIUS_KM,
            district: None,
            pickup: false,
            shipping: false,
            tone: Tone::Formal,
            sign_off: None,
            payment: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PreferenceFields {
    pub town: String,
    pub radius_km: String,
    pub district: String,
    pub pickup: bool,
    pub shipping: bool,
    pub tone: String,
    pub sign_off: String,
    pub payment: Vec<String>,
}

impl Preferences {
    pub fn load(store: &SettingsStore) -> Result<Self> {
        let olx = store.olx_table()?;
        Ok(Self {
            town: text(&olx, TOWN_KEY),
            radius_km: olx
                .get(RADIUS_KEY)
                .and_then(Value::as_integer)
                .and_then(|radius| u32::try_from(radius).ok())
                .unwrap_or(DEFAULT_RADIUS_KM),
            district: text(&olx, DISTRICT_KEY),
            pickup: flag(&olx, PICKUP_KEY),
            shipping: flag(&olx, SHIPPING_KEY),
            tone: olx
                .get(TONE_KEY)
                .and_then(Value::as_str)
                .and_then(Tone::parse)
                .unwrap_or(Tone::Formal),
            sign_off: text(&olx, SIGN_OFF_KEY),
            payment: olx
                .get(PAYMENT_KEY)
                .and_then(Value::as_array)
                .map(|items| {
                    items.iter().filter_map(Value::as_str).filter_map(Payment::parse).collect()
                })
                .unwrap_or_default(),
        })
    }

    pub fn save(&self, store: &SettingsStore) -> Result<()> {
        let mut olx = store.olx_table()?;
        set_text(&mut olx, TOWN_KEY, self.town.as_deref());
        set_text(&mut olx, DISTRICT_KEY, self.district.as_deref());
        set_text(&mut olx, SIGN_OFF_KEY, self.sign_off.as_deref());
        olx.insert(RADIUS_KEY.to_owned(), Value::Integer(i64::from(self.radius_km)));
        olx.insert(PICKUP_KEY.to_owned(), Value::Boolean(self.pickup));
        olx.insert(SHIPPING_KEY.to_owned(), Value::Boolean(self.shipping));
        olx.insert(TONE_KEY.to_owned(), Value::String(self.tone.key().to_owned()));
        let payment = self.payment.iter().map(|p| Value::String(p.key().to_owned())).collect();
        olx.insert(PAYMENT_KEY.to_owned(), Value::Array(payment));
        store.save_olx_table(olx)
    }

    pub fn from_fields(fields: &PreferenceFields) -> Result<Self, String> {
        Ok(Self {
            town: limited(&fields.town, MAX_TOWN_CHARS, "The town or area")?,
            radius_km: radius(&fields.radius_km)?,
            district: limited(&fields.district, MAX_DISTRICT_CHARS, "The district")?,
            pickup: fields.pickup,
            shipping: fields.shipping,
            tone: Tone::parse(fields.tone.trim()).ok_or_else(|| "Choose a tone.".to_string())?,
            sign_off: limited(&fields.sign_off, MAX_SIGN_OFF_CHARS, "The sign-off name")?,
            payment: payment_ranking(&fields.payment)?,
        })
    }

    pub fn to_fields(&self) -> PreferenceFields {
        let mut payment: Vec<String> = self.payment.iter().map(|p| p.key().to_owned()).collect();
        payment.resize(MAX_PAYMENT_RANKS, String::new());
        PreferenceFields {
            town: self.town.clone().unwrap_or_default(),
            radius_km: self.radius_km.to_string(),
            district: self.district.clone().unwrap_or_default(),
            pickup: self.pickup,
            shipping: self.shipping,
            tone: self.tone.key().to_owned(),
            sign_off: self.sign_off.clone().unwrap_or_default(),
            payment,
        }
    }

    pub fn draft_settings(&self) -> DraftSettings {
        DraftSettings {
            tone: self.tone,
            sign_off: self.sign_off.clone(),
            town: self.town.clone(),
            pickup: self.pickup,
            shipping: self.shipping,
            top_payment: self.payment.first().copied(),
        }
    }
}

fn text(olx: &Table, key: &str) -> Option<String> {
    olx.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn flag(olx: &Table, key: &str) -> bool {
    olx.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn set_text(olx: &mut Table, key: &str, value: Option<&str>) {
    match value {
        Some(value) => olx.insert(key.to_owned(), Value::String(value.to_owned())),
        None => olx.remove(key),
    };
}

fn limited(raw: &str, max_chars: usize, what: &str) -> Result<Option<String>, String> {
    let value = raw.trim();
    if value.is_empty() {
        return Ok(None);
    }
    if value.chars().any(char::is_control) {
        return Err(format!("{what} must be one line."));
    }
    if value.chars().count() > max_chars {
        return Err(format!("{what} is longer than {max_chars} characters."));
    }
    Ok(Some(value.to_string()))
}

fn radius(raw: &str) -> Result<u32, String> {
    let value = raw.trim();
    if value.is_empty() {
        return Ok(DEFAULT_RADIUS_KM);
    }
    match value.parse::<u32>() {
        Ok(radius) if radius <= MAX_RADIUS_KM => Ok(radius),
        _ => Err(format!("The radius must be a whole number of km, up to {MAX_RADIUS_KM}.")),
    }
}

fn payment_ranking(choices: &[String]) -> Result<Vec<Payment>, String> {
    let mut ranking: Vec<Payment> = Vec::new();
    for choice in choices.iter().map(|choice| choice.trim()).filter(|choice| !choice.is_empty()) {
        let payment =
            Payment::parse(choice).ok_or_else(|| "Unknown payment method.".to_string())?;
        if ranking.contains(&payment) {
            return Err("Each payment method can appear only once in the ranking.".to_string());
        }
        ranking.push(payment);
    }
    Ok(ranking)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (tempfile::TempDir, SettingsStore) {
        let dir = tempfile::tempdir().unwrap();
        let store = SettingsStore::new(dir.path().join("settings.toml"));
        (dir, store)
    }

    fn fields() -> PreferenceFields {
        PreferenceFields {
            town: "Coimbra".to_string(),
            radius_km: "10".to_string(),
            district: "Coimbra".to_string(),
            pickup: true,
            shipping: false,
            tone: "formal".to_string(),
            sign_off: "Gonçalo Gouveia".to_string(),
            payment: vec!["cash".to_string(), "mbway".to_string(), String::new()],
        }
    }

    #[test]
    fn test_saved_preferences_load_back_unchanged() {
        let (_dir, store) = store();
        let preferences = Preferences::from_fields(&fields()).unwrap();

        preferences.save(&store).unwrap();

        assert_eq!(Preferences::load(&store).unwrap(), preferences);
    }

    #[test]
    fn test_save_keeps_other_settings_in_the_file() {
        let (_dir, store) = store();
        std::fs::write(store.path(), "[olx]\nother = 1\n[extra]\nx = true\n").unwrap();

        Preferences::default().save(&store).unwrap();

        let olx = store.olx_table().unwrap();
        assert_eq!(olx.get("other").and_then(Value::as_integer), Some(1));
    }

    #[test]
    fn test_town_key_is_the_existing_address_setting() {
        let (_dir, store) = store();
        Preferences::from_fields(&fields()).unwrap().save(&store).unwrap();

        assert_eq!(store.my_address().unwrap().as_deref(), Some("Coimbra"));
    }

    #[test]
    fn test_missing_settings_load_defaults() {
        let (_dir, store) = store();
        assert_eq!(Preferences::load(&store).unwrap(), Preferences::default());
    }

    #[test]
    fn test_form_rejects_bad_values() {
        let cases = [
            (
                PreferenceFields { radius_km: "far".to_string(), ..fields() },
                "The radius must be a whole number of km, up to 500.",
            ),
            (PreferenceFields { tone: "rude".to_string(), ..fields() }, "Choose a tone."),
            (
                PreferenceFields { payment: vec!["cash".into(), "cash".into()], ..fields() },
                "Each payment method can appear only once in the ranking.",
            ),
            (
                PreferenceFields { payment: vec!["crypto".into()], ..fields() },
                "Unknown payment method.",
            ),
            (
                PreferenceFields { sign_off: "x".repeat(61), ..fields() },
                "The sign-off name is longer than 60 characters.",
            ),
        ];
        for (fields, expected) in cases {
            assert_eq!(Preferences::from_fields(&fields), Err(expected.to_string()));
        }
    }

    #[test]
    fn test_top_payment_is_the_first_ranked_method() {
        let preferences = Preferences::from_fields(&fields()).unwrap();
        assert_eq!(preferences.draft_settings().top_payment, Some(Payment::Cash));
    }
}
