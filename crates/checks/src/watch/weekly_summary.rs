//! The last seven days against the seven before, for the top of the Watcher tab.

use std::ops::Range;
use std::time::Duration;

use nostos_core::Timestamp;

use super::problems::{Problem, problem_kinds};
use super::watch_fixes::{WatchDay, WatchFix};
use crate::date::DateOnly;

/// One week's figures.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WeekFigures {
    /// Programs that crashed, counting each crash.
    pub crashes: i32,
    /// Times Windows stopped with a blue screen.
    pub blue_screens: i32,
    /// Times the internet dropped out.
    pub dropouts: i32,
    /// How long it was out, in all.
    pub offline: Duration,
    /// The connection's average answer time; `None` when the watcher took no look.
    pub average_ping_ms: Option<f64>,
    /// Problems the watcher fixed on its own.
    pub fixed: i32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WeeklySummary {
    pub this_week: WeekFigures,
    pub last_week: WeekFigures,
    /// The watcher was already looking the week before, so the comparison means something.
    pub has_last_week: bool,
}

impl WeeklySummary {
    pub fn build(problems: &[Problem], days: &[WatchDay], fixes: &[WatchFix], now_utc: Timestamp) -> Self {
        const WEEK: Duration = Duration::from_secs(7 * 86_400);
        let this_start = now_utc - WEEK;
        let last_start = this_start - WEEK;
        let today = DateOnly::from(now_utc.local());
        let within = |from: i32, to: i32| {
            days.iter().filter(move |d| d.date > today.add_days(from) && d.date <= today.add_days(to))
        };
        let figures = |days: Vec<&WatchDay>, week| figures(problems, &days, fixes, week, now_utc);

        Self {
            this_week: figures(within(-7, 0).collect(), this_start..now_utc),
            last_week: figures(within(-14, -7).collect(), last_start..this_start),
            has_last_week: within(-14, -7).any(|d| d.looks > 0),
        }
    }
}

fn figures(
    problems: &[Problem],
    days: &[&WatchDay],
    fixes: &[WatchFix],
    week: Range<Timestamp>,
    now_utc: Timestamp,
) -> WeekFigures {
    let mut f = WeekFigures::default();
    for p in problems {
        let started = week.contains(&p.start_utc);
        match p.kind.as_str() {
            problem_kinds::APP_CRASH if started => f.crashes += p.count.max(1),
            problem_kinds::BLUE_SCREEN if started => f.blue_screens += 1,
            problem_kinds::NET_OUTAGE => {
                f.dropouts += i32::from(started);
                // Cut to the week: an outage across the boundary counts on both sides.
                f.offline += p.end_utc.unwrap_or(now_utc).min(week.end).since(p.start_utc.max(week.start));
            }
            _ => {}
        }
    }

    let answered: i32 = days.iter().map(|d| d.answered).sum();
    let sum: f64 = days.iter().filter(|d| d.answered > 0).map(|d| d.ping_sum_ms).sum();
    f.average_ping_ms = (answered > 0).then(|| sum / f64::from(answered));
    f.fixed = fixes.iter().filter(|x| x.helped && week.contains(&x.utc)).count() as i32;
    f
}

#[cfg(test)]
mod tests {
    use super::problem_kinds::*;
    use super::*;
    use crate::test::*;

    fn now() -> Timestamp {
        at("2026-12-17T12:00:00Z")
    }

    fn day(days_ago: i32, ping_sum_ms: f64) -> WatchDay {
        WatchDay { date: DateOnly::from(now().local()).add_days(-days_ago), looks: 100, answered: 100, ping_sum_ms }
    }

    #[test]
    fn the_week_counts_crashes_dropouts_and_time_offline_against_the_week_before() {
        let ended = |kind: &str, days: u32, minutes: u32, count| Problem {
            count,
            ..Problem::new(kind, now() - days * DAY, Some(now() - days * DAY + minutes * MINUTE), ["router"])
        };
        let problems = [
            ended(APP_CRASH, 1, 0, 3),
            ended(APP_CRASH, 9, 0, 5),
            ended(BLUE_SCREEN, 2, 0, 1),
            ended(NET_OUTAGE, 3, 10, 1),
            ended(NET_OUTAGE, 10, 2, 1),
            ended(NET_OUTAGE, 11, 3, 1),
        ];
        let fix = WatchFix { utc: now() - 3 * DAY, helped: true, ..Default::default() };
        let week = WeeklySummary::build(&problems, &[day(1, 2000.0), day(9, 3000.0)], &[fix], now());

        let figures = |crashes, blue_screens, dropouts, minutes: u32, ping, fixed| WeekFigures {
            crashes,
            blue_screens,
            dropouts,
            offline: minutes * MINUTE,
            average_ping_ms: Some(ping),
            fixed,
        };
        let expected = WeeklySummary {
            this_week: figures(3, 1, 1, 10, 20.0, 1),
            last_week: figures(5, 0, 2, 5, 30.0, 0),
            has_last_week: true,
        };
        assert_eq!(week, expected);
    }

    #[test]
    fn a_first_week_says_so_rather_than_comparing_with_nothing() {
        let week = WeeklySummary::build(&[], &[day(0, 2000.0)], &[], now());
        assert!(!week.has_last_week);
        assert_eq!((week.this_week.average_ping_ms, week.last_week.average_ping_ms), (Some(20.0), None));
    }

    #[test]
    fn an_outage_counts_up_to_now_and_is_split_where_the_weeks_meet() {
        let since = |start| WeeklySummary::build(&[Problem::new(NET_OUTAGE, start, None, ["router"])], &[], &[], now());
        assert_eq!(since(now() - 30 * MINUTE).this_week.offline, 30 * MINUTE);
        let long = since(now() - 8 * DAY);
        assert_eq!((long.this_week.offline, long.last_week.offline), (7 * DAY, DAY));
        assert_eq!((long.this_week.dropouts, long.last_week.dropouts), (0, 1));
    }
}
