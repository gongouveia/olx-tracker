//! Opening messages to sellers, following the negotiation conventions (#14)

mod draft;
mod pricing;

pub use draft::{Draft, DraftSettings, MESSAGE_LIMIT, Payment, Pitch, Tone, draft_message};
pub use pricing::{Negotiation, negotiate, round_down, round_up, settle_offer};

pub const MIN_MARKET_LISTINGS: i64 = 5;
