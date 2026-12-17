use jiff::{Timestamp, Zoned};

const MINUTE: i64 = 60;
const WEEK_DAYS: i32 = 7;

pub fn when(changed: i64, now: &Zoned) -> String {
    let Ok(at) = Timestamp::from_second(changed) else { return String::new() };
    if (0..MINUTE).contains(&(now.timestamp().as_second() - changed)) {
        return "now".into();
    }
    let at = at.to_zoned(now.time_zone().clone());
    let Ok(days) = now.date().since(at.date()).map(|span| span.get_days()) else { return String::new() };
    match days {
        0 => at.strftime("%H:%M").to_string(),
        1 => "Yesterday".into(),
        days if (2..WEEK_DAYS).contains(&days) => at.strftime("%a").to_string(),
        _ if at.year() == now.year() => at.strftime("%-d %b").to_string(),
        _ => at.strftime("%-d %b %Y").to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_reads_shorter_the_nearer_it_is() {
        let now: Zoned = "2026-12-16T22:40:00Z".parse::<Timestamp>().unwrap().to_zoned(jiff::tz::TimeZone::UTC);
        let of = |at: &str| when(at.parse::<Timestamp>().unwrap().as_second(), &now);
        assert_eq!(of("2026-12-16T22:39:30Z"), "now");
        assert_eq!(of("2026-12-16T18:12:00Z"), "18:12");
        assert_eq!(of("2026-12-15T23:59:00Z"), "Yesterday");
        assert_eq!(of("2026-12-12T08:00:00Z"), "Sat");
        assert_eq!(of("2026-12-09T08:00:00Z"), "9 Dec");
        assert_eq!(of("2025-12-09T08:00:00Z"), "9 Dec 2025");
    }
}
