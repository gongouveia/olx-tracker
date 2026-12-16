//! Secret settings kept in `credentials.toml`: the OLX token, the Google Chat webhook URL and the
//! `OpenRouter` API key.

pub mod jwt;
pub mod login;
mod store;

pub use store::{CREDENTIALS_FILE, CredentialStore};
