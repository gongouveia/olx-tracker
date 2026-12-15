//! Reads the claims of an OLX token. The signature is not checked: only OLX can do that, and
//! the claims are used only to tell when a token stops being worth sending.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{DateTime, Utc};
use serde::Deserialize;

const OLX_ISSUER_PREFIX: &str = "https://auth.olx.";

#[derive(Deserialize)]
struct Claims {
    exp: Option<i64>,
    iss: Option<String>,
}

fn claims(token: &str) -> Option<Claims> {
    let mut parts = token.split('.');
    let (Some(_header), Some(payload), Some(_signature), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return None;
    };
    let bytes = URL_SAFE_NO_PAD.decode(payload.trim_end_matches('=')).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// When the token stops being accepted, if it is a JWT that says so
pub fn expires_at(token: &str) -> Option<DateTime<Utc>> {
    DateTime::from_timestamp(claims(token)?.exp?, 0)
}

/// Whether the token is a JWT issued by an OLX login service (auth.olx.pt, auth.olx.pl, ...)
pub fn is_olx_issued(token: &str) -> bool {
    claims(token).and_then(|c| c.iss).is_some_and(|iss| iss.starts_with(OLX_ISSUER_PREFIX))
}

#[cfg(test)]
pub(crate) fn fake_token(claims: &serde_json::Value) -> String {
    let encode = |json: &str| URL_SAFE_NO_PAD.encode(json);
    format!("{}.{}.signature", encode(r#"{"alg":"RS256"}"#), encode(&claims.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn test_expires_at_reads_exp() {
        let token = fake_token(&json!({"exp": 1_797_375_852}));
        assert_eq!(expires_at(&token), DateTime::from_timestamp(1_797_375_852, 0));
    }

    #[test]
    fn test_expires_at_tolerates_padding() {
        let token = fake_token(&json!({"exp": 1}));
        let (head, rest) = token.split_once('.').unwrap();
        let (payload, sig) = rest.split_once('.').unwrap();
        let padded = format!("{head}.{payload}==.{sig}");
        assert_eq!(expires_at(&padded), DateTime::from_timestamp(1, 0));
    }

    #[test]
    fn test_expires_at_none_for_non_jwt() {
        assert_eq!(expires_at("plain-opaque-token"), None);
        assert_eq!(expires_at("a.b"), None);
        assert_eq!(expires_at("a.b.c.d"), None);
        assert_eq!(expires_at("a.!!!.c"), None);
        assert_eq!(expires_at(&fake_token(&json!({"iss": "x"}))), None);
    }

    #[test]
    fn test_is_olx_issued() {
        assert!(is_olx_issued(&fake_token(&json!({"iss": "https://auth.olx.pt/"}))));
        assert!(is_olx_issued(&fake_token(&json!({"iss": "https://auth.olx.pl/"}))));
        assert!(!is_olx_issued(&fake_token(&json!({"iss": "https://accounts.google.com"}))));
        assert!(!is_olx_issued(&fake_token(&json!({"exp": 1}))));
        assert!(!is_olx_issued("not-a-jwt"));
    }
}
