//! Opening messages to sellers, following the negotiation conventions (#14)

mod draft;
mod pricing;

pub use draft::{
    Draft, DraftSettings, ListingFacts, MESSAGE_LIMIT, Payment, Pitch, Proposal, Tone,
    draft_message,
};
pub use pricing::{
    Negotiation, explain_already_good, explain_negotiate, explain_settle, negotiate, round_down,
    round_up, settle_offer,
};

pub const MIN_MARKET_LISTINGS: i64 = 5;
