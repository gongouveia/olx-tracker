use axum::{
    extract::{Form, Path, Query, State},
    http::HeaderMap,
    response::{Html, IntoResponse, Response},
};

use crate::api::{OlxClient, SearchParams};
use crate::campaign::opportunity::{Filter, Opportunity, assess, pitch};
use crate::campaign::wizard::{self, Answers, Step};
use crate::campaign::{CampaignStatus, EventKind};
use crate::db::{Campaign, Database, Listing, NewCampaign, Search};
use crate::matches_price_range;
use crate::negotiation::{Draft, MIN_MARKET_LISTINGS};
use crate::preferences::Preferences;
use crate::server::AppState;
use crate::server::daemon::run_searches_blocking;

use super::forms::{ChatForm, OpportunityQuery, SavedQuery};
use super::views::{
    self, CampaignPage, ChatContext, ChatFragment, DraftFragment, HomePage, NoteFragment,
    OpportunitiesFragment, OpportunitiesView,
};
use super::{UiError, current_hour, open_db, redirect, render};

const CHECK_MAX_RESULTS: i32 = 100;
const PREVIEW_LIMIT: i32 = 50;
const DEFAULT_SORT: &str = "newest";
const ACTION_LAUNCH: &str = "launch";
const CHECK_FAILED: &str = "The OLX check failed. The server log has the details.";
const BOUGHT_NOTE: &str = "Recorded as bought. The campaign itself is unchanged.";
const SAVED_AS_DRAFT: &str = "Campaign saved as a draft.";
const CAMPAIGN_CHANGE_NOT_ALLOWED: &str = "This campaign cannot change to that state.";

pub async fn home(State(state): State<AppState>) -> Result<Html<String>, UiError> {
    let db = open_db(&state)?;
    let nav = views::nav(&db, &state)?;
    let town = saved_town(&state);
    let context = ChatContext { town: town.as_deref(), editing: false };
    let chat = views::chat(Step::Product, &wizard::Fields::default(), None, None, context);
    render(&HomePage { nav, chat })
}

/// The home town from the settings, offered as a one-tap answer to "Which town or area?"
fn saved_town(state: &AppState) -> Option<String> {
    match Preferences::load(&super::settings::settings_store(state)) {
        Ok(prefs) => prefs.town,
        Err(err) => {
            tracing::warn!("Could not read the settings for the chat: {err:?}");
            None
        }
    }
}

pub async fn chat_step(
    State(state): State<AppState>,
    Form(form): Form<ChatForm>,
) -> Result<Html<String>, UiError> {
    let fields = form.fields();
    let town = saved_town(&state);
    if !form.goto.is_empty() {
        let step = Step::parse(&form.goto)
            .filter(|step| *step != Step::Summary)
            .ok_or_else(|| UiError::bad_request("Unknown chat step."))?;
        let context = ChatContext { town: town.as_deref(), editing: true };
        return render(&ChatFragment { chat: views::chat(step, &fields, None, None, context) });
    }
    let step = Step::parse(&form.step).ok_or_else(|| UiError::bad_request("Unknown chat step."))?;
    let editing = !form.editing.is_empty();
    let context = ChatContext { town: town.as_deref(), editing };
    if let Err(message) = wizard::check_step(step, &fields) {
        return render(&ChatFragment {
            chat: views::chat(step, &fields, Some(message), None, context),
        });
    }
    let finished = step.next() == Step::Summary || (editing && wizard::check(&fields).is_ok());
    if !finished {
        return render(&ChatFragment {
            chat: views::chat(step.next(), &fields, None, None, context),
        });
    }
    match wizard::check(&fields) {
        Err(message) => render(&ChatFragment {
            chat: views::chat(Step::Ceiling, &fields, Some(message), None, context),
        }),
        Ok(answers) => {
            let count = live_count_text(&state, &answers).await;
            let summary = views::summary(&answers, &count);
            render(&ChatFragment {
                chat: views::chat(Step::Summary, &fields, None, Some(summary), context),
            })
        }
    }
}

pub async fn create(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<ChatForm>,
) -> Result<Response, UiError> {
    let fields = form.fields();
    let answers = match wizard::check(&fields) {
        Ok(answers) => answers,
        Err(message) => {
            let town = saved_town(&state);
            let context = ChatContext { town: town.as_deref(), editing: false };
            let chat = views::chat(Step::Ceiling, &fields, Some(message), None, context);
            return Ok(render(&ChatFragment { chat })?.into_response());
        }
    };
    let launch = form.action == ACTION_LAUNCH;
    let status = if launch { CampaignStatus::Running } else { CampaignStatus::Draft };
    let db = open_db(&state)?;
    let (campaign_id, search_id) = create_campaign(&db, &answers, status)?;
    drop(db);
    let notice = if launch {
        check_notice(check_search(&state, search_id).await)
    } else {
        SAVED_AS_DRAFT.to_string()
    };
    Ok(redirect(&headers, &campaign_path(campaign_id, &notice)))
}

pub async fn show(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Query(query): Query<SavedQuery>,
) -> Result<Html<String>, UiError> {
    let db = open_db(&state)?;
    let campaign = load_campaign(&db, id)?;
    let search = load_search(&db, &campaign)?;
    let nav = views::nav(&db, &state)?;
    let history = views::history(&db.list_campaign_events(id)?);
    let view = opportunities_view(&db, &campaign, &Filter::default())?;
    render(&CampaignPage {
        nav,
        campaign: views::campaign_view(&campaign, &search),
        history,
        view,
        notice: query.notice,
    })
}

pub async fn opportunities(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Query(query): Query<OpportunityQuery>,
) -> Result<Html<String>, UiError> {
    let db = open_db(&state)?;
    let campaign = load_campaign(&db, id)?;
    let view = opportunities_view(&db, &campaign, &query.filter())?;
    render(&OpportunitiesFragment { view })
}

pub async fn pause(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Result<Response, UiError> {
    change_status(
        &state,
        &headers,
        id,
        Transition::new(CampaignStatus::Running, CampaignStatus::Paused, EventKind::Paused),
    )
}

pub async fn resume(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Result<Response, UiError> {
    change_status(
        &state,
        &headers,
        id,
        Transition::new(CampaignStatus::Paused, CampaignStatus::Running, EventKind::Resumed),
    )
}

pub async fn start(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Result<Response, UiError> {
    change_status(
        &state,
        &headers,
        id,
        Transition::new(CampaignStatus::Draft, CampaignStatus::Running, EventKind::Launched),
    )
}

pub async fn check(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Result<Response, UiError> {
    let search_id = {
        let db = open_db(&state)?;
        let campaign = load_campaign(&db, id)?;
        if campaign.status == CampaignStatus::Done {
            return Err(UiError::conflict(CAMPAIGN_CHANGE_NOT_ALLOWED));
        }
        campaign.search_id
    };
    let notice = check_notice(check_search(&state, search_id).await);
    Ok(redirect(&headers, &campaign_path(id, &notice)))
}

pub async fn copy(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Result<Response, UiError> {
    let db = open_db(&state)?;
    let campaign = load_campaign(&db, id)?;
    let search = load_search(&db, &campaign)?;
    let answers = Answers {
        product: campaign.product.clone(),
        min_price: search.min_price,
        max_price: search.max_price,
        place: campaign.place.clone(),
        intent: campaign.intent,
        ceiling: campaign.ceiling,
    };
    let (new_id, _) = create_campaign(&db, &answers, CampaignStatus::Draft)?;
    Ok(redirect(&headers, &campaign_path(new_id, SAVED_AS_DRAFT)))
}

pub async fn draft(
    State(state): State<AppState>,
    Path((id, listing_id)): Path<(i64, i64)>,
) -> Result<Html<String>, UiError> {
    let db = open_db(&state)?;
    let campaign = load_campaign(&db, id)?;
    let listing = load_listing(&db, &campaign, listing_id)?;
    let result = draft_for(&state, &db, &campaign, listing)?;
    if result.is_ok() {
        db.record_campaign_event(id, EventKind::DraftCreated, Some(listing_id), None)?;
    }
    let send = views::SendView {
        connected: views::olx_connected(&state)?,
        sent: db.message_sent_for(listing_id)?,
        url: format!("/campaigns/{id}/listings/{listing_id}/send"),
    };
    render(&DraftFragment { draft: views::draft_view(format!("draft-{listing_id}"), result), send })
}

/// The first message for `listing`, as the Draft button shows it and the Send button sends it
pub(super) fn draft_for(
    state: &AppState,
    db: &Database,
    campaign: &Campaign,
    listing: Listing,
) -> anyhow::Result<Result<Draft, &'static str>> {
    let average = market_average(db, campaign.search_id)?;
    let prefs = Preferences::load(&super::settings::settings_store(state))?;
    let opportunity = assess(listing, average);
    Ok(pitch(&opportunity, campaign.intent, average, campaign.ceiling).and_then(|proposal| {
        views::pitch_message(&proposal, &opportunity.facts(), &prefs, current_hour())
    }))
}

pub async fn skip(
    State(state): State<AppState>,
    Path((id, listing_id)): Path<(i64, i64)>,
) -> Result<Html<String>, UiError> {
    let db = open_db(&state)?;
    let campaign = load_campaign(&db, id)?;
    load_listing(&db, &campaign, listing_id)?;
    db.record_campaign_event(id, EventKind::Skipped, Some(listing_id), None)?;
    Ok(Html(String::new()))
}

pub async fn delete(
    State(state): State<AppState>,
    Path((id, listing_id)): Path<(i64, i64)>,
) -> Result<Html<String>, UiError> {
    let db = open_db(&state)?;
    let campaign = load_campaign(&db, id)?;
    let listing = load_listing(&db, &campaign, listing_id)?;
    db.dismiss_listing(&listing)?;
    db.record_campaign_event(id, EventKind::Deleted, Some(listing_id), None)?;
    Ok(Html(String::new()))
}

pub async fn restore(
    State(state): State<AppState>,
    Path((id, listing_id)): Path<(i64, i64)>,
) -> Result<Html<String>, UiError> {
    let db = open_db(&state)?;
    load_campaign(&db, id)?;
    db.restore_listing(listing_id)?;
    Ok(Html(String::new()))
}

pub async fn bought(
    State(state): State<AppState>,
    Path((id, listing_id)): Path<(i64, i64)>,
) -> Result<Html<String>, UiError> {
    let db = open_db(&state)?;
    let campaign = load_campaign(&db, id)?;
    load_listing(&db, &campaign, listing_id)?;
    db.record_campaign_event(id, EventKind::MarkedBought, Some(listing_id), None)?;
    render(&NoteFragment { text: BOUGHT_NOTE.to_string() })
}

#[derive(Clone, Copy)]
struct Transition {
    from: CampaignStatus,
    to: CampaignStatus,
    event: EventKind,
}

impl Transition {
    const fn new(from: CampaignStatus, to: CampaignStatus, event: EventKind) -> Self {
        Self { from, to, event }
    }
}

fn change_status(
    state: &AppState,
    headers: &HeaderMap,
    id: i64,
    transition: Transition,
) -> Result<Response, UiError> {
    let db = open_db(state)?;
    let campaign = load_campaign(&db, id)?;
    if campaign.status != transition.from {
        return Err(UiError::conflict(CAMPAIGN_CHANGE_NOT_ALLOWED));
    }
    db.set_search_active(campaign.search_id, transition.to == CampaignStatus::Running)?;
    db.set_campaign_status(id, transition.to)?;
    db.record_campaign_event(id, transition.event, None, None)?;
    Ok(redirect(headers, &campaign_path(id, "")))
}

fn create_campaign(
    db: &Database,
    answers: &Answers,
    status: CampaignStatus,
) -> anyhow::Result<(i64, i64)> {
    let search_id = db.create_search(
        &answers.product,
        &answers.product,
        answers.min_price,
        answers.max_price,
        None,
        None,
        None,
        Some(DEFAULT_SORT),
        None,
    )?;
    if status != CampaignStatus::Running {
        db.set_search_active(search_id, false)?;
    }
    let campaign_id = db.create_campaign(&NewCampaign {
        name: answers.product.clone(),
        product: answers.product.clone(),
        status,
        intent: answers.intent,
        ceiling: answers.ceiling,
        place: answers.place.clone(),
        search_id,
    })?;
    let event = if status == CampaignStatus::Running {
        EventKind::Launched
    } else {
        EventKind::DraftCreated
    };
    let detail = (status == CampaignStatus::Draft).then_some(SAVED_AS_DRAFT);
    db.record_campaign_event(campaign_id, event, None, detail)?;
    Ok((campaign_id, search_id))
}

pub(super) fn load_campaign(db: &Database, id: i64) -> Result<Campaign, UiError> {
    db.get_campaign(id)?.ok_or_else(|| UiError::not_found("Campaign not found."))
}

fn load_search(db: &Database, campaign: &Campaign) -> Result<Search, UiError> {
    db.get_search(campaign.search_id)?
        .ok_or_else(|| UiError::not_found("The tracked search of this campaign is missing."))
}

pub(super) fn load_listing(
    db: &Database,
    campaign: &Campaign,
    listing_id: i64,
) -> Result<Listing, UiError> {
    db.get_listing(listing_id)?
        .filter(|listing| listing.search_id == campaign.search_id)
        .ok_or_else(|| UiError::not_found("Listing not found in this campaign."))
}

fn market_average(db: &Database, search_id: i64) -> anyhow::Result<Option<f64>> {
    Ok(db
        .get_search_stats(search_id)?
        .filter(|stats| stats.total_listings >= MIN_MARKET_LISTINGS)
        .and_then(|stats| stats.avg_price))
}

fn opportunities_view(
    db: &Database,
    campaign: &Campaign,
    filter: &Filter,
) -> anyhow::Result<OpportunitiesView> {
    let average = market_average(db, campaign.search_id)?;
    let skipped = db.skipped_listing_ids(campaign.id)?;
    let sent = db.sent_listing_ids()?;
    let deleted = db.dismissed_listings()?;
    let assessed: Vec<Opportunity> = db
        .get_listings_for_search(campaign.search_id)?
        .into_iter()
        .filter(|listing| !skipped.contains(&listing.id))
        .filter(|listing| !deleted.iter().any(|item| item.listing_id == listing.id))
        .map(|listing| assess(listing, average))
        .collect();
    let total = assessed.len();
    let shown = filter.apply(assessed);
    let hidden = deleted
        .into_iter()
        .map(|item| views::HiddenView {
            listing_id: item.listing_id,
            title: item.title,
            url: item.url,
        })
        .collect();
    Ok(views::opportunities(campaign, filter, total, average, shown, hidden, &sent))
}

async fn live_count_text(state: &AppState, answers: &Answers) -> String {
    match count_listings(state, answers).await {
        Ok(count) if count >= PREVIEW_LIMIT as usize => {
            format!("{PREVIEW_LIMIT}+ listings match on OLX right now")
        }
        Ok(count) => format!("{count} listings match on OLX right now"),
        Err(err) => {
            tracing::warn!("Could not count the OLX listings for the preview: {err:?}");
            "Could not count the listings on OLX right now.".to_string()
        }
    }
}

async fn count_listings(state: &AppState, answers: &Answers) -> anyhow::Result<usize> {
    let client = OlxClient::new(&state.config)?;
    let params = SearchParams {
        query: answers.product.clone(),
        min_price: answers.min_price,
        max_price: answers.max_price,
        limit: PREVIEW_LIMIT,
        ..SearchParams::default()
    };
    let offers = client.search_all(&params, PREVIEW_LIMIT).await?;
    Ok(offers
        .iter()
        .filter(|offer| {
            matches_price_range(offer.get_price(), answers.min_price, answers.max_price)
        })
        .count())
}

async fn check_search(state: &AppState, search_id: i64) -> anyhow::Result<(usize, usize)> {
    let db_path = state.db_path.clone();
    let config = state.config.clone();
    tokio::task::spawn_blocking(move || {
        run_searches_blocking(&db_path, &config, Some(search_id), CHECK_MAX_RESULTS)
    })
    .await?
}

fn check_notice(outcome: anyhow::Result<(usize, usize)>) -> String {
    match outcome {
        Ok((new_listings, deals)) => {
            format!("Checked OLX: {new_listings} new listings, {deals} deals.")
        }
        Err(err) => {
            tracing::warn!("The OLX check failed: {err:?}");
            CHECK_FAILED.to_string()
        }
    }
}

fn campaign_path(id: i64, notice: &str) -> String {
    if notice.is_empty() {
        format!("/campaigns/{id}")
    } else {
        format!("/campaigns/{id}?notice={}", urlencoding::encode(notice))
    }
}
