use askama::Template;

use crate::auth::CredentialStore;
use crate::campaign::opportunity::{Chip, Filter, Opportunity, SortOrder};
use crate::campaign::wizard::{Answers, Fields, Step};
use crate::campaign::{CampaignStatus, EventKind, Intent};
use crate::db::{Campaign, CampaignEvent, Database, Search};
use crate::negotiation::{
    Draft, ListingFacts, MESSAGE_LIMIT, Payment, Pitch, Proposal, Tone, draft_message,
};
use crate::preferences::{PreferenceFields, Preferences};
use crate::server::AppState;

const TIME_STAMP_LENGTH: usize = 16;
const HTTPS_PREFIX: &str = "https://";
const HTTP_PREFIX: &str = "http://";
const PREVIEW_OFFER: f64 = 190.0;
const PREVIEW_ASKING: f64 = 210.0;
const PREVIEW_TITLE: &str = "TV Xiaomi";
const PREVIEW_ARITHMETIC: &str = "sample offer 190€ on 210€";
const PREVIEW_DRAFT_ID: &str = "preview";
const SUMMARY_QUESTION: &str = "Here is the campaign. Launch it now, or save it as a draft.";
const PRODUCT_QUESTION: &str = "Which product model are you looking for?";
const PRODUCT_HINT: &str = "For example: Xiaomi TV A2 55";
const PRICE_QUESTION: &str = "What price range are you looking at?";
const PRICE_HINT: &str = "Pick a range, or type your own. Both ends are optional.";
const PLACE_QUESTION: &str = "Which town or area?";
const PLACE_HINT: &str = "A town or area, never a street address.";
const INTENT_QUESTION: &str =
    "Do you want a discount (you can wait) or a deal (settle fast at a price you would pay now)?";
const INTENT_HINT: &str = "Pick one. You can change the campaign later.";
const CEILING_DISCOUNT_QUESTION: &str = "What is the most you would pay? Optional for a discount.";
const CEILING_DEAL_QUESTION: &str = "What is the most you would pay? A deal needs it.";
const CEILING_HINT: &str = "Your offers never go above this.";
const ANY_PRICE: &str = "Any price";
const ANYWHERE: &str = "Anywhere";
const NO_CEILING: &str = "No ceiling";
const STEP_COUNT: usize = 5;
const REVIEW_PROGRESS: &str = "Review and launch";
const PRICE_PRESETS: [(Option<f64>, Option<f64>); 4] = [
    (None, Some(100.0)),
    (Some(100.0), Some(250.0)),
    (Some(250.0), Some(500.0)),
    (Some(500.0), Some(1000.0)),
];
const EDITING_PARAM: &str = "editing";
const GOTO_PARAM: &str = "goto";
const STEP_PARAM: &str = "step";
const FLAG_ON: &str = "1";
const MIN_AVERAGE_NOTE: &str = "No average yet: it needs at least 5 listings from this search.";
const EMPTY_LIST: &str = "No opportunities yet. Use Check now to look on OLX again.";
const NOTHING_LEFT: &str = "Nothing matches these filters.";
const TOO_LONG: &str = "This message is too long even in its shortest form.";
const INVALID_SETTINGS: &str = "Fix the highlighted settings to see the preview.";
const POLL_GUARD: &str = "[!document.querySelector('.draft-text')]";
const CONNECTED_NOTE: &str =
    "A token is stored in credentials.toml. Drafts can be sent to sellers from here.";
const DISCONNECTED_NOTE: &str =
    "Run `olx-tracker login` to connect and send drafts from here. Searching works without it.";
const UNKNOWN_CONNECTION_NOTE: &str = "credentials.toml could not be read.";

#[derive(Template)]
#[template(path = "home.html")]
pub struct HomePage {
    pub nav: Nav,
    pub chat: ChatView,
}

#[derive(Template)]
#[template(path = "chat.html")]
pub struct ChatFragment {
    pub chat: ChatView,
}

#[derive(Template)]
#[template(path = "campaign.html")]
pub struct CampaignPage {
    pub nav: Nav,
    pub campaign: CampaignView,
    pub history: Vec<HistoryItem>,
    pub view: OpportunitiesView,
    pub notice: String,
}

#[derive(Template)]
#[template(path = "opportunities.html")]
pub struct OpportunitiesFragment {
    pub view: OpportunitiesView,
}

#[derive(Template)]
#[template(path = "draft.html")]
pub struct DraftFragment {
    pub draft: DraftView,
    pub send: SendView,
}

#[derive(Template)]
#[template(path = "sent.html")]
pub struct SendResultFragment {
    pub sent_at: Option<String>,
    pub message: String,
    pub queued: Option<QueuedView>,
}

/// A pressed draft waiting its turn, or going now
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueuedView {
    /// `m:ss` until it goes; empty while it is going
    pub wait: String,
    pub sending: bool,
    pub status_url: String,
    pub cancel_url: String,
}

#[derive(Template)]
#[template(path = "queue.html")]
pub struct QueueFragment {
    pub items: Vec<QueueItem>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueItem {
    pub title: String,
    pub campaign_url: String,
    pub wait: String,
    pub sending: bool,
    pub cancel_url: String,
}

#[derive(Template)]
#[template(path = "note.html")]
pub struct NoteFragment {
    pub text: String,
}

#[derive(Template)]
#[template(path = "settings.html")]
pub struct SettingsPage {
    pub nav: Nav,
    pub form: SettingsView,
    pub preview: DraftView,
    pub saved: bool,
    pub llm: super::llm::LlmView,
}

#[derive(Template)]
#[template(path = "preview.html")]
pub struct PreviewFragment {
    pub preview: DraftView,
}

#[derive(Template)]
#[template(path = "login.html")]
pub struct LoginPage {
    pub error: Option<String>,
}

#[derive(Template)]
#[template(path = "error.html")]
pub struct ErrorFragment {
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Nav {
    pub groups: Vec<NavGroup>,
    pub olx_connected: bool,
    pub olx_note: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NavGroup {
    pub label: &'static str,
    pub items: Vec<NavItem>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NavItem {
    pub href: String,
    pub title: String,
    pub meta: String,
}

/// One form field a chat button submits
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Param {
    pub name: &'static str,
    pub value: String,
}

/// A one-tap answer: submitting it is the same as typing those values and pressing Send
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuickReply {
    pub label: String,
    pub params: Vec<Param>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Turn {
    pub bot: bool,
    pub text: String,
    /// For an answer: the fields that reopen its question, keeping every other answer
    pub edit: Vec<Param>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatView {
    pub step: &'static str,
    pub hint: &'static str,
    pub progress: String,
    pub editing: bool,
    pub error: Option<String>,
    pub transcript: Vec<Turn>,
    pub replies: Vec<QuickReply>,
    pub fields: Fields,
    pub summary: Option<SummaryView>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SummaryView {
    pub product: String,
    pub price: String,
    pub place: String,
    pub intent: &'static str,
    pub ceiling: String,
    pub count: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CampaignView {
    pub id: i64,
    pub product: String,
    pub status_key: &'static str,
    pub status_label: &'static str,
    pub intent: &'static str,
    pub price: String,
    pub ceiling: String,
    pub place: String,
    pub created: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryItem {
    pub when: String,
    pub label: &'static str,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpportunitiesView {
    pub campaign_id: i64,
    pub hidden: Vec<HiddenView>,
    pub refresh_query: String,
    pub chips: Vec<ChipView>,
    pub min_price: String,
    pub max_price: String,
    pub sorts: Vec<SortView>,
    pub cards: Vec<CardView>,
    pub summary_line: String,
    pub average_line: String,
    pub empty_line: String,
    pub poll_guard: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HiddenView {
    pub listing_id: i64,
    pub title: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChipView {
    pub key: &'static str,
    pub label: &'static str,
    pub active: bool,
    pub href: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SortView {
    pub key: &'static str,
    pub label: &'static str,
    pub selected: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardView {
    pub listing_id: i64,
    pub title: String,
    pub url: String,
    pub price: String,
    pub meta: String,
    pub versus: Option<VersusView>,
    pub flags: Vec<&'static str>,
    pub reason: String,
    pub sent: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersusView {
    pub text: String,
    pub below: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftView {
    pub id: String,
    pub text: String,
    pub count: usize,
    pub limit: usize,
    pub why: String,
    pub error: Option<String>,
}

/// The Send part of a draft: shown only when OLX is connected and the listing has no message yet
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendView {
    pub connected: bool,
    pub sent: bool,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsView {
    pub fields: PreferenceFields,
    pub informal: bool,
    pub ranks: Vec<RankView>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RankView {
    pub position: usize,
    pub name: String,
    pub options: Vec<OptionView>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionView {
    pub key: &'static str,
    pub label: &'static str,
    pub selected: bool,
}

pub fn nav(db: &Database, state: &AppState) -> anyhow::Result<Nav> {
    let campaigns = db.list_campaigns()?;
    let groups = CampaignStatus::ALL
        .into_iter()
        .filter_map(|status| {
            let items: Vec<NavItem> = campaigns
                .iter()
                .filter(|campaign| campaign.status == status)
                .map(nav_item)
                .collect();
            (!items.is_empty()).then_some(NavGroup { label: status.label(), items })
        })
        .collect();
    let (olx_connected, olx_note) = olx_connection(state);
    Ok(Nav { groups, olx_connected, olx_note })
}

/// Whether an OLX token is stored, as `login` and `set olx.access_token` store it
pub fn olx_connected(state: &AppState) -> anyhow::Result<bool> {
    CredentialStore::beside(&state.config_path).has_olx_access_token()
}

fn olx_connection(state: &AppState) -> (bool, &'static str) {
    match olx_connected(state) {
        Ok(true) => (true, CONNECTED_NOTE),
        Ok(false) => (false, DISCONNECTED_NOTE),
        Err(_) => (false, UNKNOWN_CONNECTION_NOTE),
    }
}

fn nav_item(campaign: &Campaign) -> NavItem {
    NavItem {
        href: format!("/campaigns/{}", campaign.id),
        title: campaign.product.clone(),
        meta: format!("{} · {}", campaign.intent.label(), ceiling_text(campaign.ceiling)),
    }
}

/// Where the chat is and what it can offer: `town` is the saved home town, offered as an answer
#[derive(Debug, Clone, Copy, Default)]
pub struct ChatContext<'a> {
    pub town: Option<&'a str>,
    pub editing: bool,
}

pub fn chat(
    step: Step,
    fields: &Fields,
    error: Option<String>,
    summary: Option<SummaryView>,
    context: ChatContext<'_>,
) -> ChatView {
    ChatView {
        step: step.key(),
        hint: hint(step),
        progress: progress(step),
        editing: context.editing,
        error,
        transcript: transcript(step, fields),
        replies: quick_replies(step, fields, context),
        fields: fields.clone(),
        summary,
    }
}

fn progress(step: Step) -> String {
    let index = Step::ALL.iter().position(|candidate| *candidate == step).unwrap_or(0);
    if step == Step::Summary {
        REVIEW_PROGRESS.to_string()
    } else {
        format!("Step {} of {STEP_COUNT}", index + 1)
    }
}

fn field_params(fields: &Fields) -> Vec<Param> {
    vec![
        Param { name: "product", value: fields.product.clone() },
        Param { name: "price_min", value: fields.price_min.clone() },
        Param { name: "price_max", value: fields.price_max.clone() },
        Param { name: "place", value: fields.place.clone() },
        Param { name: "intent", value: fields.intent.clone() },
        Param { name: "ceiling", value: fields.ceiling.clone() },
    ]
}

/// Every answer, with `overrides` applied, submitted as the answer to `step`
fn answer_params(
    step: Step,
    fields: &Fields,
    overrides: &[(&'static str, String)],
    editing: bool,
) -> Vec<Param> {
    let mut params: Vec<Param> = field_params(fields)
        .into_iter()
        .map(|param| {
            let value = overrides
                .iter()
                .find(|(name, _)| *name == param.name)
                .map_or(param.value, |(_, value)| value.clone());
            Param { name: param.name, value }
        })
        .collect();
    params.push(Param { name: STEP_PARAM, value: step.key().to_string() });
    if editing {
        params.push(Param { name: EDITING_PARAM, value: FLAG_ON.to_string() });
    }
    params
}

fn euros_value(value: Option<f64>) -> String {
    value.map(|value| format!("{value:.0}")).unwrap_or_default()
}

fn quick_replies(step: Step, fields: &Fields, context: ChatContext<'_>) -> Vec<QuickReply> {
    let reply = |label: String, overrides: &[(&'static str, String)]| QuickReply {
        label,
        params: answer_params(step, fields, overrides, context.editing),
    };
    match step {
        Step::Price => {
            let mut replies = vec![reply(
                ANY_PRICE.to_string(),
                &[("price_min", String::new()), ("price_max", String::new())],
            )];
            replies.extend(PRICE_PRESETS.into_iter().map(|(min, max)| {
                reply(
                    price_range_text(min, max),
                    &[("price_min", euros_value(min)), ("price_max", euros_value(max))],
                )
            }));
            replies
        }
        Step::Place => {
            let mut replies = Vec::new();
            if let Some(town) = context.town.map(str::trim).filter(|town| !town.is_empty()) {
                replies.push(reply(town.to_string(), &[("place", town.to_string())]));
            }
            replies.push(reply(ANYWHERE.to_string(), &[("place", String::new())]));
            replies
        }
        Step::Intent => [Intent::Discount, Intent::Deal]
            .into_iter()
            .map(|intent| {
                reply(intent_choice(intent).to_string(), &[("intent", intent.as_str().to_string())])
            })
            .collect(),
        Step::Ceiling => {
            let mut replies = Vec::new();
            if let Some(max) = parse_or_none(&fields.price_max) {
                replies.push(reply(
                    format!("{} (top of the range)", money(max)),
                    &[("ceiling", euros_value(Some(max)))],
                ));
            }
            if fields.intent != Intent::Deal.as_str() {
                replies.push(reply(NO_CEILING.to_string(), &[("ceiling", String::new())]));
            }
            replies
        }
        Step::Product | Step::Summary => Vec::new(),
    }
}

const fn intent_choice(intent: Intent) -> &'static str {
    match intent {
        Intent::Discount => "Discount: I can wait",
        Intent::Deal => "Deal: settle fast",
    }
}

pub fn summary(answers: &Answers, count: &str) -> SummaryView {
    SummaryView {
        product: answers.product.clone(),
        price: price_range_text(answers.min_price, answers.max_price),
        place: answers.place.clone().unwrap_or_else(|| ANYWHERE.to_string()),
        intent: answers.intent.label(),
        ceiling: ceiling_text(answers.ceiling),
        count: count.to_string(),
    }
}

fn question(step: Step, fields: &Fields) -> &'static str {
    match step {
        Step::Product => PRODUCT_QUESTION,
        Step::Price => PRICE_QUESTION,
        Step::Place => PLACE_QUESTION,
        Step::Intent => INTENT_QUESTION,
        Step::Ceiling if fields.intent == Intent::Deal.as_str() => CEILING_DEAL_QUESTION,
        Step::Ceiling => CEILING_DISCOUNT_QUESTION,
        Step::Summary => SUMMARY_QUESTION,
    }
}

const fn hint(step: Step) -> &'static str {
    match step {
        Step::Product => PRODUCT_HINT,
        Step::Price => PRICE_HINT,
        Step::Place => PLACE_HINT,
        Step::Intent => INTENT_HINT,
        Step::Ceiling => CEILING_HINT,
        Step::Summary => "",
    }
}

fn transcript(step: Step, fields: &Fields) -> Vec<Turn> {
    let current = Step::ALL.iter().position(|candidate| *candidate == step).unwrap_or(0);
    let mut turns = Vec::new();
    for done in Step::ALL.into_iter().take(current) {
        turns.push(Turn { bot: true, text: question(done, fields).to_string(), edit: Vec::new() });
        let mut edit = field_params(fields);
        edit.push(Param { name: GOTO_PARAM, value: done.key().to_string() });
        turns.push(Turn { bot: false, text: answer_text(done, fields), edit });
    }
    turns.push(Turn { bot: true, text: question(step, fields).to_string(), edit: Vec::new() });
    turns
}

fn answer_text(step: Step, fields: &Fields) -> String {
    match step {
        Step::Product => fields.product.trim().to_string(),
        Step::Price => {
            let min = parse_or_none(&fields.price_min);
            let max = parse_or_none(&fields.price_max);
            price_range_text(min, max)
        }
        Step::Place => {
            let place = fields.place.trim();
            if place.is_empty() { ANYWHERE.to_string() } else { place.to_string() }
        }
        Step::Intent => Intent::parse(&fields.intent).map_or("", Intent::label).to_string(),
        Step::Ceiling => ceiling_text(parse_or_none(&fields.ceiling)),
        Step::Summary => String::new(),
    }
}

fn parse_or_none(raw: &str) -> Option<f64> {
    crate::campaign::wizard::parse_euros(raw).ok().flatten()
}

fn price_range_text(min: Option<f64>, max: Option<f64>) -> String {
    match (min, max) {
        (None, None) => ANY_PRICE.to_string(),
        (None, Some(max)) => format!("Up to {}", money(max)),
        (Some(min), None) => format!("From {}", money(min)),
        (Some(min), Some(max)) => format!("{} to {}", money(min), money(max)),
    }
}

fn ceiling_text(ceiling: Option<f64>) -> String {
    ceiling.map_or_else(|| NO_CEILING.to_string(), money)
}

pub fn money(value: f64) -> String {
    if value.fract() == 0.0 { format!("{value:.0}€") } else { format!("{value:.2}€") }
}

pub fn campaign_view(campaign: &Campaign, search: &Search) -> CampaignView {
    CampaignView {
        id: campaign.id,
        product: campaign.product.clone(),
        status_key: campaign.status.as_str(),
        status_label: campaign.status.label(),
        intent: campaign.intent.label(),
        price: price_range_text(search.min_price, search.max_price),
        ceiling: ceiling_text(campaign.ceiling),
        place: campaign.place.clone().unwrap_or_else(|| "Anywhere".to_string()),
        created: short_time(&campaign.created_at),
    }
}

pub fn history(events: &[CampaignEvent]) -> Vec<HistoryItem> {
    events
        .iter()
        .map(|event| HistoryItem {
            when: short_time(&event.created_at),
            label: event.kind.label(),
            detail: event_detail(event),
        })
        .collect()
}

fn event_detail(event: &CampaignEvent) -> String {
    match (event.kind, event.listing_id) {
        (
            EventKind::Skipped
            | EventKind::Deleted
            | EventKind::MarkedBought
            | EventKind::DraftCreated
            | EventKind::MessageSent,
            Some(id),
        ) => {
            format!("Listing {id}")
        }
        _ => event.detail.clone().unwrap_or_default(),
    }
}

pub fn opportunities(
    campaign: &Campaign,
    filter: &Filter,
    total: usize,
    average: Option<f64>,
    shown: Vec<Opportunity>,
    hidden: Vec<HiddenView>,
    sent: &[i64],
) -> OpportunitiesView {
    let cards: Vec<CardView> = shown
        .iter()
        .map(|opportunity| card(opportunity, sent.contains(&opportunity.listing.id)))
        .collect();
    let summary_line = format!("Showing {} of {} listings", cards.len(), total);
    let average_line = average.map_or_else(
        || MIN_AVERAGE_NOTE.to_string(),
        |average| format!("Average price {} from this search", money(average)),
    );
    let empty_line = if total == 0 { EMPTY_LIST } else { NOTHING_LEFT }.to_string();
    OpportunitiesView {
        campaign_id: campaign.id,
        hidden,
        refresh_query: query_string(&filter.query_pairs()),
        chips: Chip::ALL.into_iter().map(|chip| chip_view(campaign.id, filter, chip)).collect(),
        min_price: filter.min_price.map(|value| format!("{value:.0}")).unwrap_or_default(),
        max_price: filter.max_price.map(|value| format!("{value:.0}")).unwrap_or_default(),
        sorts: SortOrder::ALL
            .into_iter()
            .map(|sort| SortView {
                key: sort.key(),
                label: sort.label(),
                selected: sort == filter.sort,
            })
            .collect(),
        cards,
        summary_line,
        average_line,
        empty_line,
        poll_guard: POLL_GUARD,
    }
}

fn chip_view(campaign_id: i64, filter: &Filter, chip: Chip) -> ChipView {
    let toggled = filter.toggled(chip);
    ChipView {
        key: chip.key(),
        label: chip.label(),
        active: filter.is_on(chip),
        href: format!(
            "/campaigns/{campaign_id}/opportunities?{}",
            query_string(&toggled.query_pairs())
        ),
    }
}

fn query_string(pairs: &[(String, String)]) -> String {
    pairs.iter().map(|(key, value)| format!("{key}={value}")).collect::<Vec<_>>().join("&")
}

fn card(opportunity: &Opportunity, sent: bool) -> CardView {
    let listing = &opportunity.listing;
    let place = [listing.city.as_deref(), listing.region.as_deref()]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(", ");
    let meta = if place.is_empty() {
        short_time(&listing.first_seen_at)
    } else {
        format!("{place} · {}", short_time(&listing.first_seen_at))
    };
    CardView {
        listing_id: listing.id,
        title: listing.title.clone(),
        url: web_link(&listing.url),
        price: listing.price.map_or_else(|| "No price".to_string(), money),
        meta,
        versus: opportunity.versus_average.map(|percent| VersusView {
            text: format!("{} vs avg", crate::campaign::opportunity::signed_percent(percent)),
            below: percent < 0.0,
        }),
        flags: opportunity.flags.iter().map(|flag| flag.label()).collect(),
        reason: opportunity.reason(),
        sent,
    }
}

fn web_link(url: &str) -> String {
    if url.starts_with(HTTPS_PREFIX) || url.starts_with(HTTP_PREFIX) {
        url.to_string()
    } else {
        String::new()
    }
}

pub fn draft_view(id: String, draft: Result<Draft, &'static str>) -> DraftView {
    match draft {
        Ok(draft) => DraftView {
            id,
            count: draft.count(),
            text: draft.full_text(),
            limit: MESSAGE_LIMIT,
            why: draft.why,
            error: None,
        },
        Err(message) => DraftView {
            id,
            text: String::new(),
            count: 0,
            limit: MESSAGE_LIMIT,
            why: String::new(),
            error: Some(message.to_string()),
        },
    }
}

pub fn pitch_message(
    proposal: &Proposal,
    listing: &ListingFacts,
    prefs: &Preferences,
    hour: u32,
) -> Result<Draft, &'static str> {
    draft_message(proposal, listing, &prefs.draft_settings(), hour).ok_or(TOO_LONG)
}

pub fn preview(fields: &PreferenceFields, hour: u32) -> DraftView {
    let draft = Preferences::from_fields(fields).map_err(|_| INVALID_SETTINGS).and_then(|prefs| {
        let proposal = Proposal {
            pitch: Pitch::Offer(PREVIEW_OFFER),
            arithmetic: PREVIEW_ARITHMETIC.to_string(),
        };
        pitch_message(&proposal, &preview_listing(&prefs), &prefs, hour)
    });
    draft_view(PREVIEW_DRAFT_ID.to_string(), draft)
}

/// A sample listing in the user's own town, so the preview shows pickup when it is on
fn preview_listing(prefs: &Preferences) -> ListingFacts {
    ListingFacts {
        title: PREVIEW_TITLE.to_string(),
        description: None,
        city: prefs.town.clone(),
        asking: Some(PREVIEW_ASKING),
        flags: Vec::new(),
    }
}

pub fn settings_view(fields: PreferenceFields, error: Option<String>) -> SettingsView {
    let ranks = (1..=fields.payment.len())
        .map(|position| {
            let selected_key = fields.payment[position - 1].clone();
            RankView {
                position,
                name: format!("payment_{position}"),
                options: std::iter::once(("", "Not ranked"))
                    .chain(Payment::ALL.into_iter().map(|payment| (payment.key(), payment.label())))
                    .map(|(key, label)| OptionView { key, label, selected: key == selected_key })
                    .collect(),
            }
        })
        .collect();
    let informal = Tone::parse(&fields.tone) == Some(Tone::Informal);
    SettingsView { fields, informal, ranks, error }
}

fn short_time(raw: &str) -> String {
    let trimmed = raw.get(..TIME_STAMP_LENGTH).unwrap_or(raw);
    format!("{} UTC", trimmed.replace('T', " "))
}
