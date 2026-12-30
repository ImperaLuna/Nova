use jiff::Timestamp;
use jiff::tz::TimeZone;
use nova_ai_usage_api::{AiProvider, AiUsage, Credit, ProviderUsage, UsageState, UsageWindow};
use nova_look::span::{DAY_MINUTES, minutes};

pub const WARN_PERCENT: u8 = 80;
pub const WARN_CREDIT_CENTS: i64 = 500;
const WHOLE_DOLLARS_FROM_CENTS: i64 = 1000 * 100;

const MINUTE_MS: i64 = 60 * 1000;
const DAY_MS: i64 = DAY_MINUTES * MINUTE_MS;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub name: &'static str,
    pub percent: u8,
    pub warn: bool,
    pub left: String,
    pub reset: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreditRows {
    pub name: &'static str,
    pub warn: bool,
    pub spent: [(&'static str, String); 3],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    None,
    Before(&'static str),
    After(&'static str),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    pub provider: Option<AiProvider>,
    pub name: &'static str,
    pub plan: String,
    pub state: UsageState,
    pub main: Option<Row>,
    pub second: Option<Row>,
    pub credit: Option<CreditRows>,
    pub hero: String,
    pub unit: Unit,
    pub message: String,
}

impl Summary {
    pub fn hero_with_unit(&self) -> String {
        match self.unit {
            Unit::None => self.hero.clone(),
            Unit::Before(unit) => format!("{unit}{}", self.hero),
            Unit::After(unit) => format!("{}{unit}", self.hero),
        }
    }

    pub fn warn(&self) -> bool {
        self.main.as_ref().is_some_and(|row| row.warn) || self.credit.as_ref().is_some_and(|credit| credit.warn)
    }

    pub fn has_number(&self) -> bool {
        self.unit != Unit::None
    }

    pub fn has_indicator(&self) -> bool {
        self.state != UsageState::Ready
    }
}

pub fn is_warn(percent: u8) -> bool {
    percent >= WARN_PERCENT
}

pub fn provider_name(provider: AiProvider) -> &'static str {
    match provider {
        AiProvider::Claude => "Claude",
        AiProvider::Codex => "Codex",
        AiProvider::OpenRouter => "OpenRouter",
    }
}

fn checking(provider: Option<AiProvider>) -> &'static str {
    match provider {
        Some(AiProvider::OpenRouter) => "Checking your credit…",
        _ => "Checking your plan limits…",
    }
}

fn amount(cents: i64) -> String {
    let cents = cents.unsigned_abs();
    if cents >= WHOLE_DOLLARS_FROM_CENTS.unsigned_abs() {
        return (cents / 100).to_string();
    }
    format!("{}.{:02}", cents / 100, cents % 100)
}

fn dollar_sign(cents: i64) -> &'static str {
    if cents < 0 { "-$" } else { "$" }
}

fn dollars(cents: i64) -> String {
    format!("{}{}", dollar_sign(cents), amount(cents))
}

fn credit_rows(credit: Credit) -> CreditRows {
    CreditRows {
        name: "Credit left",
        warn: credit.left_cents < WARN_CREDIT_CENTS,
        spent: [
            ("Today", dollars(credit.today_cents)),
            ("This week", dollars(credit.week_cents)),
            ("This month", dollars(credit.month_cents)),
        ],
    }
}

fn window_name(window: UsageWindow) -> &'static str {
    match window {
        UsageWindow::Session => "5-hour session",
        UsageWindow::Weekly => "Weekly",
    }
}

fn duration(ms: i64) -> String {
    minutes(((ms + MINUTE_MS - 1) / MINUTE_MS).max(1))
}

fn until(resets_at: Option<&str>, now: Timestamp) -> Option<(Timestamp, i64)> {
    let at: Timestamp = resets_at?.parse().ok()?;
    let ms = at.as_millisecond() - now.as_millisecond();
    (ms > 0).then_some((at, ms))
}

pub fn left_text(resets_at: Option<&str>, now: Timestamp) -> String {
    until(resets_at, now).map(|(_, ms)| format!("{} left", duration(ms))).unwrap_or_default()
}

pub fn reset_text(resets_at: Option<&str>, now: Timestamp, zone: &TimeZone) -> String {
    let Some((at, ms)) = until(resets_at, now) else { return String::new() };
    if ms < DAY_MS {
        return format!("Resets in {}", duration(ms));
    }
    format!("Resets {}", at.to_zoned(zone.clone()).strftime("%a %H:%M"))
}

pub fn summarize(provider: Option<&ProviderUsage>, now: Timestamp, zone: &TimeZone) -> Summary {
    let state = provider.map_or(UsageState::Loading, |provider| provider.state);
    let limits = provider.filter(|_| state == UsageState::Ready).map(|provider| provider.limits.as_slice());
    let mut rows = limits.unwrap_or_default().iter().map(|limit| Row {
        name: window_name(limit.window),
        percent: limit.percent,
        warn: is_warn(limit.percent),
        left: left_text(limit.resets_at.as_deref(), now),
        reset: reset_text(limit.resets_at.as_deref(), now, zone),
    });
    let (main, second) = (rows.next(), rows.next());
    let credit = provider.filter(|_| state == UsageState::Ready).and_then(|provider| provider.credit);
    let (hero, unit) = match (&main, credit, state) {
        (Some(main), ..) => (main.percent.to_string(), Unit::After("%")),
        (None, Some(credit), _) => (amount(credit.left_cents), Unit::Before(dollar_sign(credit.left_cents))),
        (None, None, UsageState::Loading) => ("…".to_owned(), Unit::None),
        (None, None, _) => ("–".to_owned(), Unit::None),
    };
    let message = match (unit, state) {
        (Unit::Before(_) | Unit::After(_), _) => String::new(),
        (Unit::None, UsageState::Loading) => checking(provider.map(|provider| provider.provider)).to_owned(),
        (Unit::None, _) => provider.and_then(|provider| provider.hint.clone()).unwrap_or_default(),
    };
    Summary {
        provider: provider.map(|provider| provider.provider),
        name: provider.map_or("", |provider| provider_name(provider.provider)),
        plan: provider.and_then(|provider| provider.plan.clone()).unwrap_or_default(),
        state,
        main,
        second,
        credit: credit.map(credit_rows),
        hero,
        unit,
        message,
    }
}

pub fn shown(usage: &AiUsage) -> Option<&ProviderUsage> {
    usage.providers.iter().find(|provider| provider.provider == usage.shown).or(usage.providers.first())
}

pub fn others(usage: &AiUsage) -> impl Iterator<Item = &ProviderUsage> {
    let bar = shown(usage).map(|provider| provider.provider);
    usage.providers.iter().filter(move |provider| Some(provider.provider) != bar)
}

#[cfg(test)]
mod tests {
    use super::*;
    use nova_ai_usage_api::UsageLimit;

    fn now() -> Timestamp {
        "2026-10-23T08:00:00Z".parse().unwrap()
    }

    fn limit(window: UsageWindow, percent: u8, resets_at: &str) -> UsageLimit {
        UsageLimit { window, percent, resets_at: Some(resets_at.to_owned()) }
    }

    fn event() -> AiUsage {
        AiUsage {
            shown: AiProvider::Codex,
            providers: vec![
                ProviderUsage {
                    provider: AiProvider::Claude,
                    state: UsageState::Ready,
                    plan: None,
                    limits: vec![
                        limit(UsageWindow::Session, 42, "2026-10-23T10:14:00Z"),
                        limit(UsageWindow::Weekly, 61, "2026-10-27T03:00:00Z"),
                    ],
                    credit: None,
                    hint: None,
                },
                ProviderUsage {
                    provider: AiProvider::Codex,
                    state: UsageState::Ready,
                    plan: Some("Pro".to_owned()),
                    limits: vec![limit(UsageWindow::Weekly, 84, "2026-10-29T10:20:00Z")],
                    credit: None,
                    hint: None,
                },
            ],
        }
    }

    #[test]
    fn session_comes_first_and_weekly_second() {
        let usage = event();
        let claude = summarize(usage.providers.first(), now(), &TimeZone::UTC);
        assert_eq!(claude.name, "Claude");
        assert_eq!(claude.hero, "42");
        assert_eq!(claude.hero_with_unit(), "42%");
        let main = claude.main.as_ref().unwrap();
        assert_eq!((main.name, main.left.as_str()), ("5-hour session", "2h 14m left"));
        assert_eq!(claude.second.as_ref().unwrap().name, "Weekly");
        assert_eq!(claude.second.as_ref().unwrap().reset, "Resets Tue 03:00");
        assert_eq!(claude.plan, "");
        assert!(!claude.warn());
        assert!(!claude.has_indicator());
    }

    #[test]
    fn a_weekly_only_plan_shows_its_weekly_limit() {
        let usage = event();
        let codex = summarize(usage.providers.get(1), now(), &TimeZone::UTC);
        assert_eq!(codex.hero, "84");
        assert_eq!(codex.main.as_ref().unwrap().name, "Weekly");
        assert_eq!(codex.second, None);
        assert_eq!(codex.plan, "Pro");
        assert!(codex.warn(), "84% is past the warning line");
    }

    #[test]
    fn warning_starts_at_80() {
        assert!(!is_warn(79));
        assert!(is_warn(80));
    }

    #[test]
    fn reset_text_is_relative_within_a_day() {
        let utc = TimeZone::UTC;
        assert_eq!(reset_text(Some("2026-10-23T08:45:00Z"), now(), &utc), "Resets in 45m");
        assert_eq!(reset_text(Some("2026-10-23T11:00:00Z"), now(), &utc), "Resets in 3h");
        assert_eq!(reset_text(Some("2026-10-27T03:00:00Z"), now(), &utc), "Resets Tue 03:00");
        let east = TimeZone::fixed(jiff::tz::offset(1));
        assert_eq!(reset_text(Some("2026-10-27T03:00:00Z"), now(), &east), "Resets Tue 04:00", "in local time");
        assert_eq!(reset_text(Some("2026-10-23T07:00:00Z"), now(), &utc), "", "a past reset says nothing");
        assert_eq!(reset_text(None, now(), &utc), "");
        assert_eq!(reset_text(Some("not a time"), now(), &utc), "");
    }

    #[test]
    fn left_text_rounds_up_and_ends_at_the_reset() {
        assert_eq!(left_text(Some("2026-10-23T08:00:01Z"), now()), "1m left");
        assert_eq!(left_text(Some("2026-10-23T08:59:30Z"), now()), "1h left");
        assert_eq!(left_text(Some("2026-10-26T10:00:00Z"), now()), "3d 2h left");
        assert_eq!(left_text(Some("2026-10-23T08:00:00Z"), now()), "");
        let later: Timestamp = "2026-10-23T08:00:00.600Z".parse().unwrap();
        assert_eq!(left_text(Some("2026-10-23T08:01:00.700Z"), later), "2m left", "rounded from the milliseconds");
    }

    #[test]
    fn loading_and_unavailable_have_no_numbers() {
        let loading = summarize(None, now(), &TimeZone::UTC);
        assert_eq!((loading.hero.as_str(), loading.hero_with_unit().as_str()), ("…", "…"));
        assert_eq!(loading.message, "Checking your plan limits…");
        assert!(loading.has_indicator());
        let unavailable = ProviderUsage {
            provider: AiProvider::Codex,
            state: UsageState::Unavailable,
            plan: None,
            limits: vec![limit(UsageWindow::Weekly, 10, "2026-10-29T10:20:00Z")],
            credit: None,
            hint: Some("Sign in to Codex".to_owned()),
        };
        let summary = summarize(Some(&unavailable), now(), &TimeZone::UTC);
        assert_eq!((summary.hero.as_str(), summary.main.as_ref()), ("–", None));
        assert_eq!(summary.message, "Sign in to Codex");
        assert!(summary.has_indicator());
    }

    fn openrouter(left_cents: i64) -> ProviderUsage {
        ProviderUsage {
            provider: AiProvider::OpenRouter,
            state: UsageState::Ready,
            plan: None,
            limits: vec![],
            credit: Some(Credit { left_cents, today_cents: 42, week_cents: 318, month_cents: 123_456 }),
            hint: None,
        }
    }

    #[test]
    fn openrouter_shows_dollars() {
        let summary = summarize(Some(&openrouter(1240)), now(), &TimeZone::UTC);
        assert_eq!((summary.name, summary.hero.as_str()), ("OpenRouter", "12.40"));
        assert_eq!(summary.hero_with_unit(), "$12.40");
        assert!(summary.has_number() && !summary.has_indicator());
        assert_eq!((summary.main, summary.message.as_str()), (None, ""));
        let spent = summary.credit.unwrap().spent.map(|(name, spent)| format!("{name} {spent}"));
        assert_eq!(spent, ["Today $0.42", "This week $3.18", "This month $1234"]);
    }

    #[test]
    fn credit_warns_below_five_dollars_and_can_be_owed() {
        let of = |cents| summarize(Some(&openrouter(cents)), now(), &TimeZone::UTC);
        assert!(!of(500).warn());
        assert!(of(499).warn());
        assert_eq!(of(-25).hero_with_unit(), "-$0.25");
    }

    #[test]
    fn openrouter_says_it_checks_the_credit() {
        let loading = ProviderUsage { state: UsageState::Loading, credit: None, ..openrouter(0) };
        assert_eq!(summarize(Some(&loading), now(), &TimeZone::UTC).message, "Checking your credit…");
    }

    #[test]
    fn the_bar_shows_novad_s_pick_and_the_panel_lists_the_rest() {
        let mut usage = event();
        assert_eq!(shown(&usage).map(|provider| provider.provider), Some(AiProvider::Codex));
        let rest: Vec<_> = others(&usage).map(|provider| provider.provider).collect();
        assert_eq!(rest, [AiProvider::Claude]);
        usage.providers.remove(1);
        assert_eq!(shown(&usage).map(|provider| provider.provider), Some(AiProvider::Claude), "else the first");
        assert_eq!(others(&usage).count(), 0, "which isn't listed again");
    }
}
