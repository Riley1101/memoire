//! Word goals and the daily tally (`writingState` in `writing.svelte.js`),
//! kept where the Svelte app keeps them, in the stored `writing` object:
//! `dailyGoal`, `sceneGoals` by writing, `projectGoals` by binder, and `log`,
//! the net words written each local day.

use gpui::{App, BorrowAppContext};
use serde_json::{Map, Value};

use crate::store::Store;

/// How many days of the log are kept.
const LOG_DAYS: i64 = 90;

/// Today as the log keys it: the local date, `YYYY-MM-DD`.
pub fn today() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

fn number(value: Option<&Value>) -> usize {
    value
        .and_then(Value::as_f64)
        .filter(|n| n.is_finite() && *n > 0.)
        .map_or(0, |n| n.round() as usize)
}

/// Words a day; 0 is no goal.
pub fn daily(store: &Store) -> usize {
    number(store.object("writing").get("dailyGoal"))
}

/// The target for one writing, by its name in the library.
pub fn scene(store: &Store, name: &str) -> usize {
    number(
        store
            .object("writing")
            .get("sceneGoals")
            .and_then(|goals| goals.get(name)),
    )
}

/// The target for a binder.
pub fn project(store: &Store, binder: &str) -> usize {
    number(
        store
            .object("writing")
            .get("projectGoals")
            .and_then(|goals| goals.get(binder)),
    )
}

/// Words written today, net.
pub fn today_words(store: &Store) -> usize {
    number(
        store
            .object("writing")
            .get("log")
            .and_then(|log| log.get(today())),
    )
}

pub fn set_daily(words: usize, cx: &mut App) {
    cx.update_global::<Store, _>(|store, _| store.set_in("writing", "dailyGoal", words.into()));
}

pub fn set_scene(name: &str, words: usize, cx: &mut App) {
    set_keyed("sceneGoals", name, words, cx);
}

pub fn set_project(binder: &str, words: usize, cx: &mut App) {
    set_keyed("projectGoals", binder, words, cx);
}

/// One entry of a goals object; 0 clears it.
fn set_keyed(entry: &str, key: &str, words: usize, cx: &mut App) {
    cx.update_global::<Store, _>(|store, _| {
        let mut goals = match store.object("writing").remove(entry) {
            Some(Value::Object(goals)) => goals,
            _ => Map::new(),
        };
        if words > 0 {
            goals.insert(key.to_string(), words.into());
        } else {
            goals.remove(key);
        }
        store.set_in("writing", entry, Value::Object(goals));
    });
}

/// Adds `delta` words to today in the log.
pub fn record(delta: isize, cx: &mut App) {
    if delta == 0 {
        return;
    }
    let now = chrono::Local::now();
    let today = now.format("%Y-%m-%d").to_string();
    let cutoff = (now - chrono::Duration::days(LOG_DAYS))
        .format("%Y-%m-%d")
        .to_string();
    cx.update_global::<Store, _>(|store, _| {
        let mut log = match store.object("writing").remove("log") {
            Some(Value::Object(log)) => log,
            _ => Map::new(),
        };
        add(&mut log, &today, delta, &cutoff);
        store.set_in("writing", "log", Value::Object(log));
    });
}

/// The log with `delta` added to `today`, never below zero (cutting old text
/// shouldn't hide what was written today), and days before `cutoff` gone.
fn add(log: &mut Map<String, Value>, today: &str, delta: isize, cutoff: &str) {
    let was = number(log.get(today)) as isize;
    log.insert(today.to_string(), (was + delta).max(0).into());
    log.retain(|day, _| day.as_str() >= cutoff);
}

/// How far along, 0 to 100.
pub fn percent(value: usize, goal: usize) -> usize {
    if goal == 0 {
        0
    } else {
        ((value as f64 / goal as f64) * 100.).round().min(100.) as usize
    }
}

/// A goal typed in a field: digits only, anything else none.
pub fn parse(text: &str) -> usize {
    text.trim().replace([',', ' '], "").parse().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_log_adds_up_floors_at_zero_and_forgets_old_days() {
        let mut log = Map::new();
        log.insert("2026-01-01".into(), 300.into());
        add(&mut log, "2026-12-17", 120, "2026-09-18");
        add(&mut log, "2026-12-17", -20, "2026-09-18");
        assert_eq!(log.get("2026-12-17"), Some(&Value::from(100)));
        assert!(!log.contains_key("2026-01-01"));
        add(&mut log, "2026-12-17", -500, "2026-09-18");
        assert_eq!(log.get("2026-12-17"), Some(&Value::from(0)));
    }

    #[test]
    fn goals_read_as_the_svelte_app_writes_them() {
        assert_eq!(number(Some(&Value::from(1500))), 1500);
        assert_eq!(number(Some(&Value::from(1499.6))), 1500);
        assert_eq!(number(Some(&Value::from(-3))), 0);
        assert_eq!(number(None), 0);
        assert_eq!(percent(250, 1000), 25);
        assert_eq!(percent(2000, 1000), 100);
        assert_eq!(percent(5, 0), 0);
        assert_eq!(parse(" 1,500 "), 1500);
        assert_eq!(parse("lots"), 0);
    }
}
