//! Campaigns: a saved goal for one product, backed by a tracked search

pub mod opportunity;
pub mod wizard;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Intent {
    Discount,
    Deal,
}

impl Intent {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Discount => "discount",
            Self::Deal => "deal",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Discount => "Discount",
            Self::Deal => "Deal",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "discount" => Some(Self::Discount),
            "deal" => Some(Self::Deal),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CampaignStatus {
    Draft,
    Running,
    Paused,
    Done,
}

impl CampaignStatus {
    pub const ALL: [Self; 4] = [Self::Running, Self::Paused, Self::Done, Self::Draft];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Running => "running",
            Self::Paused => "paused",
            Self::Done => "done",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Draft => "Drafts",
            Self::Running => "Running",
            Self::Paused => "Paused",
            Self::Done => "Done",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "draft" => Some(Self::Draft),
            "running" => Some(Self::Running),
            "paused" => Some(Self::Paused),
            "done" => Some(Self::Done),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventKind {
    Launched,
    Paused,
    Resumed,
    DraftCreated,
    Skipped,
    Deleted,
    MarkedBought,
    MessageSent,
}

impl EventKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Launched => "launched",
            Self::Paused => "paused",
            Self::Resumed => "resumed",
            Self::DraftCreated => "draft_created",
            Self::Skipped => "skipped",
            Self::Deleted => "deleted",
            Self::MarkedBought => "marked_bought",
            Self::MessageSent => "message_sent",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Launched => "Launched",
            Self::Paused => "Paused",
            Self::Resumed => "Resumed",
            Self::DraftCreated => "Draft created",
            Self::Skipped => "Skipped an opportunity",
            Self::Deleted => "Deleted an opportunity",
            Self::MarkedBought => "Marked as bought",
            Self::MessageSent => "Message sent",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "launched" => Some(Self::Launched),
            "paused" => Some(Self::Paused),
            "resumed" => Some(Self::Resumed),
            "draft_created" => Some(Self::DraftCreated),
            "skipped" => Some(Self::Skipped),
            "deleted" => Some(Self::Deleted),
            "marked_bought" => Some(Self::MarkedBought),
            "message_sent" => Some(Self::MessageSent),
            _ => None,
        }
    }
}
