//! An optional monthly cap on LLM use, in euros or requests, estimated from the token counts
//! `OpenRouter` returns and the model prices in the cached model list.

use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use super::models::{ModelCache, ModelInfo};

pub const USAGE_FILE: &str = "llm_usage.json";
/// A rough conversion for estimates only: `OpenRouter` prices are in US dollars
pub const EUR_PER_USD: f64 = 0.86;
pub const EUR_UNIT: &str = "eur";
pub const REQUESTS_UNIT: &str = "requests";
const MONTH_FORMAT: &str = "%Y-%m";

/// The most LLM use allowed in one calendar month (UTC)
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum UsageCap {
    Euros(f64),
    Requests(u64),
}

impl UsageCap {
    /// Builds a cap from a unit (`eur` or `requests`) and an amount typed by the user
    pub fn parse(unit: &str, amount: &str) -> Result<Self> {
        let amount = amount.trim().replace(',', ".");
        match unit.trim() {
            EUR_UNIT => match amount.parse::<f64>() {
                Ok(euros) if euros.is_finite() && euros > 0.0 => Ok(Self::Euros(euros)),
                _ => bail!("The cap in € is a positive amount such as 2.50"),
            },
            REQUESTS_UNIT => match amount.parse::<u64>() {
                Ok(requests) if requests > 0 => Ok(Self::Requests(requests)),
                _ => bail!("The cap in requests is a positive whole number such as 200"),
            },
            _ => bail!("The cap unit is {EUR_UNIT} or {REQUESTS_UNIT}"),
        }
    }

    pub fn is_reached(&self, usage: &MonthUsage) -> bool {
        match *self {
            Self::Euros(euros) => usage.cost_eur >= euros,
            Self::Requests(requests) => usage.requests >= requests,
        }
    }

    pub const fn unit(&self) -> &'static str {
        match self {
            Self::Euros(_) => EUR_UNIT,
            Self::Requests(_) => REQUESTS_UNIT,
        }
    }

    /// The amount without its unit, as the settings form shows it
    pub fn amount(&self) -> String {
        match *self {
            Self::Euros(euros) => format!("{euros:.2}"),
            Self::Requests(requests) => requests.to_string(),
        }
    }
}

/// Stored in `settings.toml` as e.g. `2.50 eur` or `200 requests`
impl fmt::Display for UsageCap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.amount(), self.unit())
    }
}

impl FromStr for UsageCap {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        let (amount, unit) = s.trim().split_once(' ').unwrap_or((s, ""));
        Self::parse(unit, amount)
    }
}

/// What one month has used so far
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
pub struct MonthUsage {
    pub month: String,
    pub requests: u64,
    pub cost_eur: f64,
}

/// The current month's usage, kept in the data directory next to `settings.toml`
#[derive(Debug, Clone)]
pub struct UsageLedger {
    path: PathBuf,
}

impl UsageLedger {
    pub fn in_dir(dir: &Path) -> Self {
        Self { path: dir.join(USAGE_FILE) }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The usage recorded for `month`; zero when the file is missing or holds an older month
    pub fn load(&self, month: &str) -> MonthUsage {
        std::fs::read_to_string(&self.path)
            .ok()
            .and_then(|content| serde_json::from_str::<MonthUsage>(&content).ok())
            .filter(|usage| usage.month == month)
            .unwrap_or_else(|| MonthUsage { month: month.to_owned(), ..MonthUsage::default() })
    }

    /// Adds one request and its estimated cost to `month`
    pub fn record(&self, month: &str, cost_eur: f64) -> Result<MonthUsage> {
        let mut usage = self.load(month);
        usage.requests += 1;
        usage.cost_eur += cost_eur;
        let body = serde_json::to_vec(&usage)?;
        std::fs::write(&self.path, body)
            .with_context(|| format!("Failed to write {}", self.path.display()))?;
        Ok(usage)
    }
}

/// Returned by the client instead of calling `OpenRouter` once the monthly cap is reached
#[derive(Debug, Clone, PartialEq)]
pub struct CapReached {
    pub cap: UsageCap,
}

impl fmt::Display for CapReached {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "The monthly LLM cap of {} is reached: AI features are paused until next month \
             or a higher cap",
            self.cap
        )
    }
}

impl std::error::Error for CapReached {}

/// Checks the cap before each request and records the estimated cost after it
#[derive(Debug, Clone)]
pub struct UsageGuard {
    pub ledger: UsageLedger,
    pub cache: ModelCache,
    pub cap: Option<UsageCap>,
}

impl UsageGuard {
    /// The ledger and model cache kept in `dir`
    pub fn in_dir(dir: &Path, cap: Option<UsageCap>) -> Self {
        Self { ledger: UsageLedger::in_dir(dir), cache: ModelCache::in_dir(dir), cap }
    }

    /// Fails with [`CapReached`] when `month` has used up the cap
    pub fn check(&self, month: &str) -> Result<()> {
        match self.cap {
            Some(cap) if cap.is_reached(&self.ledger.load(month)) => Err(CapReached { cap }.into()),
            _ => Ok(()),
        }
    }

    pub fn is_paused(&self, month: &str) -> bool {
        self.check(month).is_err()
    }

    /// Records one request; its cost is zero when the model's price is not in the cache
    pub fn record(&self, month: &str, model: &str, prompt: u32, completion: u32) -> Result<()> {
        let cost = self
            .cache
            .load_any()
            .and_then(|models| models.into_iter().find(|m| m.id == model))
            .and_then(|m| estimate_eur(&m, prompt, completion))
            .unwrap_or(0.0);
        self.ledger.record(month, cost).map(drop)
    }
}

/// The estimated cost in euros of a request with these token counts
pub fn estimate_eur(model: &ModelInfo, prompt_tokens: u32, completion_tokens: u32) -> Option<f64> {
    let (prompt, completion) = model.prices()?;
    let usd = prompt.mul_add(f64::from(prompt_tokens), completion * f64::from(completion_tokens));
    Some(usd * EUR_PER_USD)
}

/// The calendar month (UTC) usage is counted in, e.g. `2026-12`
pub fn current_month() -> String {
    chrono::Utc::now().format(MONTH_FORMAT).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::models::tests::model;

    const MONTH: &str = "2026-12";

    #[test]
    fn test_cap_parses_both_units_and_round_trips() {
        assert_eq!(UsageCap::parse("eur", " 2,5 ").unwrap(), UsageCap::Euros(2.5));
        assert_eq!(UsageCap::parse("requests", "200").unwrap(), UsageCap::Requests(200));
        assert_eq!("2.50 eur".parse::<UsageCap>().unwrap(), UsageCap::Euros(2.5));
        assert_eq!(UsageCap::Requests(200).to_string(), "200 requests");
    }

    #[test]
    fn test_cap_rejects_bad_amounts_and_units() {
        for (unit, amount) in [("eur", "0"), ("eur", "x"), ("requests", "1.5"), ("usd", "1")] {
            assert!(UsageCap::parse(unit, amount).is_err(), "{unit} {amount}");
        }
    }

    #[test]
    fn test_ledger_counts_per_month_and_resets_on_a_new_one() {
        let dir = tempfile::tempdir().unwrap();
        let ledger = UsageLedger::in_dir(dir.path());

        ledger.record(MONTH, 0.25).unwrap();
        let usage = ledger.record(MONTH, 0.5).unwrap();

        assert_eq!(usage, MonthUsage { month: MONTH.into(), requests: 2, cost_eur: 0.75 });
        assert_eq!(
            ledger.load("2027-01"),
            MonthUsage { month: "2027-01".into(), ..Default::default() }
        );
    }

    #[test]
    fn test_guard_refuses_at_the_cap() {
        let dir = tempfile::tempdir().unwrap();
        let guard = UsageGuard::in_dir(dir.path(), Some(UsageCap::Requests(2)));

        guard.record(MONTH, "m/x", 10, 10).unwrap();
        assert!(guard.check(MONTH).is_ok());
        guard.record(MONTH, "m/x", 10, 10).unwrap();

        let err = guard.check(MONTH).unwrap_err();
        assert_eq!(
            err.downcast_ref::<CapReached>(),
            Some(&CapReached { cap: UsageCap::Requests(2) })
        );
        assert!(guard.is_paused(MONTH));
        assert!(!guard.is_paused("2027-01"));
    }

    #[test]
    fn test_guard_without_cap_never_pauses() {
        let dir = tempfile::tempdir().unwrap();
        let guard = UsageGuard::in_dir(dir.path(), None);
        guard.record(MONTH, "m/x", 1, 1).unwrap();
        assert!(guard.check(MONTH).is_ok());
    }

    #[test]
    fn test_guard_estimates_euros_from_cached_prices() {
        let dir = tempfile::tempdir().unwrap();
        let guard = UsageGuard::in_dir(dir.path(), Some(UsageCap::Euros(0.01)));
        guard.cache.save(&[model("a/m", "0.00001", "0.00002", 1)], 1).unwrap();

        guard.record(MONTH, "a/m", 100, 200).unwrap();

        let usage = guard.ledger.load(MONTH);
        assert!(0.005f64.mul_add(-EUR_PER_USD, usage.cost_eur).abs() < 1e-12, "{usage:?}");
        assert!(guard.check(MONTH).is_ok());
        guard.record(MONTH, "a/m", 1000, 2000).unwrap();
        assert!(guard.is_paused(MONTH));
    }

    #[test]
    fn test_unknown_model_counts_the_request_at_no_cost() {
        let dir = tempfile::tempdir().unwrap();
        let guard = UsageGuard::in_dir(dir.path(), None);
        guard.record(MONTH, "unknown/m", 100, 100).unwrap();
        assert_eq!(
            guard.ledger.load(MONTH),
            MonthUsage { month: MONTH.into(), requests: 1, cost_eur: 0.0 }
        );
    }
}
