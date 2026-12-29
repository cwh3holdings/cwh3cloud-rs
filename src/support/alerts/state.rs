//! What the alert checks found so far, and what there is to tell about it.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::Destination;

/// How long a check must be fine before its alert is over, so one that goes back and forth doesn't
/// send an email each time.
const OVER_AFTER_SECONDS: i64 = 300;
/// How often an alert that stays open is sent again.
const REMIND_EVERY_SECONDS: i64 = 86_400;
/// When the checks didn't run for this long, a problem that hadn't lasted long enough yet starts over.
const GAP_SECONDS: i64 = 300;
/// An alert whose check says nothing for this long is dropped, such as one about a Site that is gone.
const FORGET_AFTER_SECONDS: i64 = 86_400;
/// How many alerts that are over are kept.
const PAST_ALERTS: usize = 100;

/// What one check found. A check that can't tell gives no finding, which leaves its alert as it was.
#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    /// Names the check, such as `disk` or `queue-waiting:demo`.
    pub key: String,
    pub is_problem: bool,
    /// How many seconds the problem must last before it's worth an alert.
    pub hold: i64,
    pub title: String,
    pub detail: String,
    /// The Console page about it.
    pub path: String,
}

/// A problem a check found: waiting to last long enough, or open.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Tracked {
    pub title: String,
    pub detail: String,
    pub path: String,
    pub since: i64,
    pub opened_at: Option<i64>,
    /// When the problem was gone, once the alert is over.
    #[serde(default)]
    pub over_at: Option<i64>,
    #[serde(default)]
    pub(super) told_at: Option<i64>,
    #[serde(default)]
    pub(super) fine_since: Option<i64>,
    #[serde(default)]
    pub(super) seen_at: i64,
}

/// Something to tell the Console's owner.
#[derive(Debug, Clone, PartialEq)]
pub enum Update {
    Started(Tracked),
    Still(Tracked),
    Over(Tracked),
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub checked_at: Option<i64>,
    pub destination: Option<Destination>,
    pub alerts: BTreeMap<String, Tracked>,
    /// Alerts that are over, until an email has said so.
    pub closed: Vec<Tracked>,
    /// Alerts that fired and aren't open anymore, oldest first, for the Alerts page.
    pub past: Vec<Tracked>,
    /// Why the last email wasn't sent, until one is.
    pub send_error: Option<String>,
    pub send_failed_at: Option<i64>,
    /// Whether alerts are on but their sender can't send, such as while its domain isn't verified.
    pub sender_is_broken: bool,
    /// When the checks that don't run every minute last ran.
    pub slow_checks: BTreeMap<String, i64>,
}

impl State {
    pub fn open(&self) -> impl Iterator<Item = &Tracked> {
        let mut open: Vec<&Tracked> = self.alerts.values().filter(|alert| alert.opened_at.is_some()).collect();
        open.sort_by_key(|alert| alert.since);
        open.into_iter()
    }

    /// Whether a check that runs only every `seconds` is due, noting that it runs now if so.
    pub fn is_due(&mut self, check: &str, seconds: i64, now: i64) -> bool {
        // A few seconds early counts, since the scheduler doesn't start at the same second each minute.
        let is_due = self
            .slow_checks
            .get(check)
            .is_none_or(|last| now - last >= seconds - 10 || *last > now);
        if is_due {
            self.slow_checks.insert(check.to_owned(), now);
        }
        is_due
    }

    /// Takes in what the checks found at `now`.
    pub fn apply(&mut self, findings: Vec<Finding>, now: i64) {
        let had_gap = self.checked_at.is_none_or(|last| now - last > GAP_SECONDS);
        self.checked_at = Some(now);
        if had_gap {
            self.alerts.retain(|_, alert| alert.opened_at.is_some());
        }

        for finding in findings {
            if finding.is_problem {
                let alert = self.alerts.entry(finding.key).or_insert_with(|| Tracked {
                    since: now,
                    ..Tracked::default()
                });
                alert.title = finding.title;
                alert.detail = finding.detail;
                alert.path = finding.path;
                alert.fine_since = None;
                alert.seen_at = now;
                if alert.opened_at.is_none() && now - alert.since >= finding.hold {
                    alert.opened_at = Some(now);
                }
            } else if let Some(alert) = self.alerts.get_mut(&finding.key) {
                alert.seen_at = now;
                let fine_since = *alert.fine_since.get_or_insert(now);
                if alert.opened_at.is_none() {
                    self.alerts.remove(&finding.key);
                } else if now - fine_since >= OVER_AFTER_SECONDS
                    && let Some(mut alert) = self.alerts.remove(&finding.key)
                {
                    alert.over_at = Some(fine_since);
                    self.past.push(alert.clone());
                    // One nobody was told about needs no all-clear.
                    if alert.told_at.is_some() {
                        self.closed.push(alert);
                    }
                }
            }
        }
        let forgotten = self
            .alerts
            .extract_if(.., |_, alert| now - alert.seen_at >= FORGET_AFTER_SECONDS)
            .map(|(_, alert)| alert)
            .filter(|alert| alert.opened_at.is_some());
        self.past.extend(forgotten);
        let too_many = self.past.len().saturating_sub(PAST_ALERTS);
        self.past.drain(..too_many);
    }

    /// What hasn't been told yet: new alerts, those open for another day, and those that are over.
    pub fn news(&self, now: i64) -> Vec<Update> {
        let mut news = Vec::new();
        for alert in self.open() {
            match alert.told_at {
                None => news.push(Update::Started(alert.clone())),
                // One that looks fine now is about to be over.
                Some(told) if now - told >= REMIND_EVERY_SECONDS && alert.fine_since.is_none() => {
                    news.push(Update::Still(alert.clone()));
                }
                Some(_) => {}
            }
        }
        news.extend(self.closed.iter().cloned().map(Update::Over));
        news
    }

    /// Notes that everything in [`news`](Self::news) has been sent.
    pub fn told(&mut self, now: i64) {
        for alert in self.alerts.values_mut().filter(|alert| alert.opened_at.is_some()) {
            if alert
                .told_at
                .is_none_or(|told| now - told >= REMIND_EVERY_SECONDS && alert.fine_since.is_none())
            {
                alert.told_at = Some(now);
            }
        }
        self.closed.clear();
        self.send_error = None;
        self.send_failed_at = None;
    }
}

/// The saved state, or an empty one when there is none or it can't be read.
pub async fn load(path: &str) -> State {
    match tokio::fs::read_to_string(path).await {
        Ok(text) => serde_json::from_str(&text).unwrap_or_else(|error| {
            tracing::warn!(%error, "the alerts' state couldn't be read, so it starts empty");
            State::default()
        }),
        Err(_) => State::default(),
    }
}

/// Saves the state in one step, so the Dashboard never reads half of it.
pub async fn save(path: &str, state: &State) -> laravel::Result<()> {
    if let Some(folder) = std::path::Path::new(path).parent() {
        tokio::fs::create_dir_all(folder).await?;
    }
    let partial = format!("{path}.tmp");
    tokio::fs::write(&partial, serde_json::to_vec_pretty(state)?).await?;
    tokio::fs::rename(&partial, path).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: i64 = 60;

    fn finding(is_problem: bool, hold: i64) -> Vec<Finding> {
        vec![Finding {
            key: "disk".to_owned(),
            is_problem,
            hold,
            title: "Disk is filling up".to_owned(),
            detail: String::new(),
            path: "/".to_owned(),
        }]
    }

    /// Runs the check every minute from `from` up to and including `to`.
    fn minutes(state: &mut State, from: i64, to: i64, is_problem: bool, hold: i64) {
        for minute in from..=to {
            state.apply(finding(is_problem, hold), minute * MINUTE);
        }
    }

    #[test]
    fn a_problem_opens_only_once_it_lasts() {
        let mut state = State::default();
        minutes(&mut state, 0, 9, true, 10 * MINUTE);
        assert_eq!(state.open().count(), 0);

        // One good minute starts it over.
        minutes(&mut state, 10, 10, false, 10 * MINUTE);
        minutes(&mut state, 11, 20, true, 10 * MINUTE);
        assert_eq!(state.open().count(), 0);

        minutes(&mut state, 21, 21, true, 10 * MINUTE);
        assert_eq!(state.open().next().map(|alert| alert.since), Some(11 * MINUTE));
    }

    #[test]
    fn time_the_checks_didnt_run_doesnt_count() {
        let mut state = State::default();
        minutes(&mut state, 0, 1, true, 10 * MINUTE);
        minutes(&mut state, 60, 60, true, 10 * MINUTE);
        assert_eq!(state.open().count(), 0);
    }

    #[test]
    fn an_alert_is_told_once_then_daily_then_when_its_over() {
        let mut state = State::default();
        minutes(&mut state, 0, 0, true, 0);
        assert!(matches!(state.news(0)[..], [Update::Started(_)]));
        state.told(0);

        let day = REMIND_EVERY_SECONDS / MINUTE;
        minutes(&mut state, 1, day - 1, true, 0);
        assert!(state.news((day - 1) * MINUTE).is_empty());
        minutes(&mut state, day, day, true, 0);
        assert!(matches!(state.news(day * MINUTE)[..], [Update::Still(_)]));
        state.told(day * MINUTE);

        // Fine for less than five minutes isn't over yet.
        minutes(&mut state, day + 1, day + 5, false, 0);
        assert!(state.news((day + 5) * MINUTE).is_empty());
        assert_eq!(state.open().count(), 1);
        minutes(&mut state, day + 6, day + 6, false, 0);
        assert!(matches!(state.news((day + 6) * MINUTE)[..], [Update::Over(_)]));
        state.told((day + 6) * MINUTE);
        assert!(state.news((day + 7) * MINUTE).is_empty());
    }

    #[test]
    fn a_problem_nobody_was_told_about_needs_no_all_clear() {
        let mut state = State::default();
        minutes(&mut state, 0, 0, true, 0);
        minutes(&mut state, 1, 6, false, 0);

        assert!(state.alerts.is_empty() && state.closed.is_empty());
        assert_eq!(state.past[0].over_at, Some(MINUTE));
    }

    #[test]
    fn only_the_newest_past_alerts_are_kept() {
        let mut state = State::default();
        for round in 0..=PAST_ALERTS as i64 {
            minutes(&mut state, round * 10, round * 10, true, 0);
            minutes(&mut state, round * 10 + 1, round * 10 + 9, false, 0);
        }

        assert_eq!(state.past.len(), PAST_ALERTS);
        assert_eq!(state.past[0].since, 10 * MINUTE);
    }

    #[test]
    fn a_check_that_cant_tell_leaves_its_alert_open_for_a_day() {
        let mut state = State::default();
        minutes(&mut state, 0, 0, true, 0);
        state.apply(Vec::new(), 60 * MINUTE);
        assert_eq!(state.open().count(), 1);
        state.apply(Vec::new(), FORGET_AFTER_SECONDS);
        assert_eq!(state.open().count(), 0);
        assert_eq!((state.past.len(), state.past[0].over_at), (1, None));
    }
}
