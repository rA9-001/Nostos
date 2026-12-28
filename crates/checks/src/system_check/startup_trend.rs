//! How starting Windows has gone over the past weeks.

use std::collections::HashSet;
use std::time::Duration;

use nostos_core::Timestamp;

use super::health_history::BootSample;

/// One start on the chart.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StartupPoint {
    pub start_utc: Timestamp,
    pub seconds: f64,
}

/// The last change to what starts at sign-in, and what it did: the proof that switching
/// something off helped.
#[derive(Clone, Debug, PartialEq)]
pub struct StartupProof {
    /// The first start without them.
    pub changed_utc: Timestamp,
    /// What stopped starting at sign-in (switched off, or moved to start later).
    pub removed: Vec<String>,
    /// The typical start before, in seconds.
    pub before: f64,
    /// The typical start since.
    pub after: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct StartupTrend {
    /// True when the figures are the watcher's "ready after sign-in". False when they are the
    /// time to sign-in, which Windows records by itself but includes the wait at the sign-in screen.
    pub uses_ready: bool,
    /// The recent starts, oldest first.
    pub points: Vec<StartupPoint>,
    /// The median over the last seven days, or `None` with fewer than two starts.
    pub this_week: Option<f64>,
    /// The median over the four weeks before that, or `None` with fewer than three.
    pub before: Option<f64>,
    /// Programs that start with Windows now and did not in the weeks before, when known.
    pub new_programs: Vec<String>,
    pub proof: Option<StartupProof>,
}

impl StartupTrend {
    /// Slower by at least five seconds and a fifth: less is a morning, not a trend.
    pub fn slower(&self) -> bool {
        self.this_week.zip(self.before).is_some_and(|(now, then)| now - then >= 5.0 && now >= then * 1.2)
    }

    pub fn faster(&self) -> bool {
        self.this_week.zip(self.before).is_some_and(|(now, then)| then - now >= 5.0 && then >= now * 1.2)
    }
}

/// A figure longer than this is someone who walked away from the sign-in screen, not a slow PC.
pub const PLAUSIBLE_SECONDS: f64 = 300.0;

const MAX_POINTS: usize = 30;

/// Starts of Windows the watcher measured before "ready" is used for the chart.
const MIN_READY: usize = 3;

const DAY: Duration = Duration::from_secs(86_400);

pub fn from(boots: &[BootSample], now_utc: Timestamp) -> StartupTrend {
    // A resume from hibernation puts a session back: nothing started, so nothing to compare.
    let mut starts: Vec<_> = boots.iter().filter(|b| b.kind != "resume").collect();
    starts.sort_by_key(|b| b.start_utc);
    let uses_ready = starts.iter().filter(|b| plausible(b.ready_seconds).is_some()).count() >= MIN_READY;
    let value = |b: &BootSample| plausible(if uses_ready { b.ready_seconds } else { b.to_sign_in_seconds });

    let mut points: Vec<_> =
        starts.iter().filter_map(|b| Some(StartupPoint { start_utc: b.start_utc, seconds: value(b)? })).collect();

    let week_ago = now_utc - 7 * DAY;
    let month_ago = week_ago - 28 * DAY;
    let seconds =
        |wanted: &dyn Fn(Timestamp) -> bool| points.iter().filter(|p| wanted(p.start_utc)).map(|p| p.seconds).collect();
    let this_week = median(seconds(&|t| t >= week_ago), 2);
    let before = median(seconds(&|t| t < week_ago && t >= month_ago), 3);

    let proof = proof(&starts, value);
    points.drain(..points.len().saturating_sub(MAX_POINTS));
    StartupTrend { uses_ready, points, this_week, before, new_programs: new_programs(&starts, week_ago), proof }
}

/// What starts with Windows now and did not in any start known from before this week.
fn new_programs(starts: &[&BootSample], week_ago: Timestamp) -> Vec<String> {
    let known: Vec<_> = starts.iter().filter_map(|b| Some((b.start_utc, b.programs.as_ref()?))).collect();
    let (earlier, recent) = known.split_at(known.partition_point(|(at, _)| *at < week_ago));
    match recent.last() {
        Some((_, latest)) if !earlier.is_empty() => without(latest, earlier.iter().flat_map(|(_, programs)| *programs)),
        _ => Vec::new(),
    }
}

/// The names in `list` that are not among `others`, each once and sorted, ignoring case.
fn without<'a>(list: &[String], others: impl Iterator<Item = &'a String>) -> Vec<String> {
    let mut seen: HashSet<String> = others.map(|n| n.to_lowercase()).collect();
    let mut left: Vec<_> = list.iter().filter(|n| seen.insert(n.to_lowercase())).cloned().collect();
    left.sort();
    left
}

/// The latest start at which programs stopped starting, against the starts on either side (up to
/// five each, at least two). Only an improvement of three seconds and a tenth counts: less is the
/// ordinary difference between one morning and the next.
fn proof(starts: &[&BootSample], value: impl Fn(&BootSample) -> Option<f64>) -> Option<StartupProof> {
    let known: Vec<_> = starts.iter().filter_map(|b| Some((b.start_utc, b.programs.as_ref()?, value(b)?))).collect();
    let (at, removed) = (1..known.len()).rev().find_map(|i| {
        let removed = without(known[i - 1].1, known[i].1.iter());
        (!removed.is_empty()).then_some((i, removed))
    })?;
    let typical = |starts: &[(Timestamp, &Vec<String>, f64)]| median(starts.iter().map(|s| s.2).collect(), 2);
    let before = typical(&known[at.saturating_sub(5)..at])?;
    let after = typical(&known[at..known.len().min(at + 5)])?;
    (before - after >= 3.0 && after <= before * 0.9).then(|| StartupProof {
        changed_utc: known[at].0,
        removed,
        before,
        after,
    })
}

fn plausible(seconds: Option<f64>) -> Option<f64> {
    seconds.filter(|&s| s > 0.0 && s < PLAUSIBLE_SECONDS)
}

fn median(mut values: Vec<f64>, least: usize) -> Option<f64> {
    if values.len() < least {
        return None;
    }
    values.sort_by(f64::total_cmp);
    let middle = values.len() / 2;
    Some(if values.len() % 2 == 1 { values[middle] } else { (values[middle - 1] + values[middle]) / 2.0 })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test::at;

    fn now() -> Timestamp {
        at("2026-12-17T12:00:00Z")
    }

    fn boot(days_ago: f64, to_sign_in: f64, ready: Option<f64>, programs: Option<&[&str]>) -> BootSample {
        BootSample {
            start_utc: now() - DAY.mul_f64(days_ago),
            kind: "full".into(),
            to_sign_in_seconds: Some(to_sign_in),
            ready_seconds: ready,
            programs: programs.map(|p| p.iter().map(|n| n.to_string()).collect()),
            ..Default::default()
        }
    }

    fn seconds(trend: &StartupTrend) -> Vec<f64> {
        trend.points.iter().map(|p| p.seconds).collect()
    }

    #[test]
    fn the_chart_uses_the_time_to_ready_once_the_watcher_has_measured_a_few_starts() {
        let mut boots =
            vec![boot(3.0, 20.0, Some(30.0), None), boot(2.0, 22.0, Some(31.0), None), boot(1.0, 21.0, None, None)];
        assert!(!from(&boots, now()).uses_ready);

        boots[2].ready_seconds = Some(29.0);
        boots.push(boot(0.5, 900.0, None, None));
        let trend = from(&boots, now());
        assert!(trend.uses_ready);
        assert_eq!(seconds(&trend), [30.0, 31.0, 29.0]);
    }

    #[test]
    fn a_resume_from_hibernation_and_a_walk_away_from_the_sign_in_screen_are_left_out() {
        let resume = BootSample { kind: "resume".into(), ..boot(2.0, 25.0, None, None) };
        let boots = [boot(3.0, 20.0, None, None), resume, boot(1.0, 600.0, None, None), boot(0.5, 22.0, None, None)];
        assert_eq!(seconds(&from(&boots, now())), [20.0, 22.0]);
    }

    #[test]
    fn a_slower_week_names_what_started_with_windows_since() {
        let mut boots: Vec<_> = (8..=30)
            .rev()
            .step_by(3)
            .map(|day| boot(f64::from(day), 20.0, Some(25.0), Some(&["OneDrive", "Steam"])))
            .collect();
        boots.push(boot(3.0, 20.0, Some(40.0), Some(&["OneDrive", "Steam", "Discord"])));
        boots.push(boot(1.0, 20.0, Some(42.0), Some(&["OneDrive", "steam", "Discord", "Razer Synapse"])));

        let trend = from(&boots, now());
        assert!(trend.slower() && !trend.faster());
        assert_eq!((trend.this_week, trend.before), (Some(41.0), Some(25.0)));
        assert_eq!(trend.new_programs, ["Discord", "Razer Synapse"]);
    }

    #[test]
    fn a_few_seconds_either_way_is_not_a_trend() {
        let boots = [(20.0, 25.0), (15.0, 26.0), (10.0, 24.0), (2.0, 28.0), (1.0, 29.0)]
            .map(|(day, ready)| boot(day, 20.0, Some(ready), None));
        let trend = from(&boots, now());
        assert!(!trend.slower() && !trend.faster());
    }

    #[test]
    fn switching_programs_off_is_shown_to_have_helped_when_it_measurably_did() {
        let starts = |after: [f64; 3]| {
            let before = [(10.0, 31.0), (9.0, 30.0), (8.0, 32.0)];
            let on =
                before.map(|(day, ready)| boot(day, 20.0, Some(ready), Some(&["OneDrive", "Razer Synapse", "Steam"])));
            let off = [5.0, 4.0, 3.0]
                .into_iter()
                .zip(after)
                .map(|(day, ready)| boot(day, 20.0, Some(ready), Some(&["OneDrive", "Steam"])));
            on.into_iter().chain(off).collect::<Vec<_>>()
        };
        let proof = from(&starts([22.0, 21.0, 23.0]), now()).proof.unwrap();
        assert_eq!(proof.removed, ["Razer Synapse"]);
        assert_eq!((proof.before, proof.after, proof.changed_utc), (31.0, 22.0, now() - 5 * DAY));

        assert_eq!(from(&starts([30.0, 31.0, 29.0]), now()).proof, None);
    }
}
