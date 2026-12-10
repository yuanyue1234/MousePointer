//! Pure decision logic migrated from `cursor_core/switching.py`.
//!
//! This module keeps only the decision parts for the daily plan (time-of-day and
//! interval switches), the weekly plan, and the ordered timer rotation. File
//! I/O, JSON parsing, and random sampling are intentionally left to the caller
//! so the decisions stay pure and can be tested as state machines.
//!
//! The ordered rotation never mutates its inputs and never commits the next
//! sequence position by itself: it returns the updated items and the caller
//! must persist them only after the scheme has been applied successfully. A
//! failed apply therefore leaves the stored `sequential_index` untouched, so
//! the same step is retried on the next poll instead of consuming the sequence
//! or the scheduling key.

use std::collections::BTreeMap;

/// Sentinel value that asks for a random scheme.
pub const RANDOM_SCHEME_VALUE: &str = "__random__";

/// One entry of the daily schedule file.
///
/// The fields mirror the keys used by `cursor_core/switching.py`. JSON values
/// that may be absent are represented by their zero value (`mode` and `scheme`
/// as empty strings, `sequential_index` as `None`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduleItem {
    pub mode: String,
    pub interval_seconds: i64,
    pub order: String,
    pub scheme: String,
    pub time: String,
    pub selected_schemes: Vec<String>,
    pub sequential_index: Option<usize>,
}

impl Default for ScheduleItem {
    fn default() -> Self {
        Self {
            mode: String::new(),
            interval_seconds: 0,
            order: "顺序".to_owned(),
            scheme: String::new(),
            time: String::new(),
            selected_schemes: Vec::new(),
            sequential_index: None,
        }
    }
}

/// A civil (wall-clock) instant with one-second precision.
///
/// There is no timezone here: the value is interpreted as the local time used
/// by the schedule. Only the calendar date, weekday, and time of day matter for
/// the decision logic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DateTime {
    epoch_seconds: i64,
}

impl DateTime {
    pub fn from_ymd_hms(
        year: i32,
        month: u32,
        day: u32,
        hour: u32,
        minute: u32,
        second: u32,
    ) -> Self {
        let days = days_from_civil(i64::from(year), month, day);
        let seconds =
            days * 86_400 + i64::from(hour) * 3_600 + i64::from(minute) * 60 + i64::from(second);
        Self {
            epoch_seconds: seconds,
        }
    }

    pub fn from_unix_seconds(seconds: i64) -> Self {
        Self {
            epoch_seconds: seconds,
        }
    }

    pub fn unix_seconds(self) -> i64 {
        self.epoch_seconds
    }

    pub fn days_since_epoch(self) -> i64 {
        self.epoch_seconds.div_euclid(86_400)
    }

    pub fn second_of_day(self) -> i64 {
        self.epoch_seconds.rem_euclid(86_400)
    }

    /// ISO weekday: `0` is Monday, `6` is Sunday.
    pub fn weekday(self) -> u8 {
        ((self.days_since_epoch() + 3).rem_euclid(7)) as u8
    }

    pub fn ymd(self) -> (i32, u32, u32) {
        civil_from_days(self.days_since_epoch())
    }

    pub fn add_seconds(self, seconds: i64) -> Self {
        Self {
            epoch_seconds: self.epoch_seconds + seconds,
        }
    }

    pub fn add_days(self, days: i64) -> Self {
        self.add_seconds(days * 86_400)
    }

    /// Midnight at the start of the same calendar day.
    pub fn midnight(self) -> Self {
        Self {
            epoch_seconds: self.days_since_epoch() * 86_400,
        }
    }

    pub fn with_time(self, hour: u32, minute: u32, second: u32) -> Self {
        self.midnight()
            .add_seconds(i64::from(hour) * 3_600 + i64::from(minute) * 60 + i64::from(second))
    }

    /// Format as `MM-DD HH:MM`, matching the Python `%m-%d %H:%M` output.
    pub fn format_mmdd_hhmm(self) -> String {
        let (_, month, day) = self.ymd();
        let seconds = self.second_of_day();
        let hour = (seconds / 3_600) as u32;
        let minute = ((seconds % 3_600) / 60) as u32;
        format!("{month:02}-{day:02} {hour:02}:{minute:02}")
    }
}

fn parse_hhmm(text: &str) -> Option<(u32, u32)> {
    let (hour, minute) = text.split_once(':')?;
    if hour.len() != 2 || minute.len() != 2 {
        return None;
    }
    if !hour.bytes().all(|b| b.is_ascii_digit()) || !minute.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let hour = hour.parse::<u32>().ok()?;
    let minute = minute.parse::<u32>().ok()?;
    if hour > 23 || minute > 59 {
        return None;
    }
    Some((hour, minute))
}

/// Days since 1970-01-01, using the proleptic Gregorian calendar.
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = year - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let yoe = (year - era * 400) as u64;
    let mp = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * u64::from(mp) + 2) / 5 + u64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

/// Inverse of [`days_from_civil`]: returns `(year, month, day)`.
fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (
        i32::try_from(y + i64::from(month <= 2)).unwrap_or(0),
        month as u32,
        day as u32,
    )
}

/// The stored rotation index of the first `timer` item, or `0` when absent.
pub fn stored_sequential_index(items: &[ScheduleItem]) -> usize {
    items
        .iter()
        .find(|item| item.mode == "timer")
        .and_then(|item| item.sequential_index)
        .unwrap_or(0)
}

/// A copy of `items` where the first `timer` item records `next_index`.
///
/// When there is no timer item the input is returned unchanged, mirroring the
/// Python behaviour of leaving the schedule file untouched in that case.
pub fn with_sequential_index(items: &[ScheduleItem], next_index: usize) -> Vec<ScheduleItem> {
    let mut updated = items.to_vec();
    for item in &mut updated {
        if item.mode == "timer" {
            item.sequential_index = Some(next_index);
            break;
        }
    }
    updated
}

/// One ordered rotation step. `scheme` is the value to apply; `updated_items`
/// must be persisted only after the apply succeeds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SequentialStep {
    pub current_index: usize,
    pub next_index: usize,
    pub scheme: String,
    pub updated_items: Vec<ScheduleItem>,
}

/// Compute the next ordered rotation without consuming it.
pub fn sequential_step(items: &[ScheduleItem], names: &[String]) -> Option<SequentialStep> {
    if names.is_empty() {
        return None;
    }
    let current_index = stored_sequential_index(items);
    let next_index = (current_index % names.len() + 1) % names.len();
    Some(SequentialStep {
        current_index,
        next_index,
        scheme: names[next_index].clone(),
        updated_items: with_sequential_index(items, next_index),
    })
}

/// The outcome of [`pick_scheduled_scheme`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScheduledScheme {
    Empty,
    Specific(String),
    Random(String),
    Sequential(SequentialStep),
}

/// Pick the scheme to apply for one schedule item.
///
/// This is the pure version of `cursor_core/switching.py::pick_scheduled_scheme`
/// with the schedule file I/O moved out. `schedule_items` is the already loaded
/// daily schedule and `random_index` returns a random index into `names` only
/// when a random scheme is requested.
pub fn pick_scheduled_scheme(
    value: &str,
    all_names: &[String],
    random_scheme_value: &str,
    order: &str,
    index: usize,
    selected_schemes: &[String],
    schedule_items: &[ScheduleItem],
    random_index: impl FnOnce(usize) -> usize,
) -> ScheduledScheme {
    let selected: Vec<String> = selected_schemes
        .iter()
        .filter(|name| all_names.contains(name))
        .cloned()
        .collect();
    let names: &[String] = if selected.is_empty() {
        all_names
    } else {
        &selected
    };
    if names.is_empty() {
        return ScheduledScheme::Empty;
    }
    if value == random_scheme_value || order == "随机" {
        let random_index = random_index(names.len()) % names.len();
        return ScheduledScheme::Random(names[random_index].clone());
    }
    if value == "顺序" {
        if !selected.is_empty() {
            return ScheduledScheme::Specific(names[index % names.len()].clone());
        }
        return sequential_step(schedule_items, names)
            .map(ScheduledScheme::Sequential)
            .unwrap_or(ScheduledScheme::Empty);
    }
    if all_names.iter().any(|name| name == value) {
        ScheduledScheme::Specific(value.to_owned())
    } else {
        ScheduledScheme::Empty
    }
}

/// Compute the human readable "next switch" text for the tray menu.
///
/// Daily candidates come from timer items and `HH:MM` time items; weekly
/// candidates come from `week_items` keyed by ISO weekday `"0"..="6"`. The
/// nearest candidate wins and is rendered as `MM-DD HH:MM <scheme>`.
pub fn next_switch_text(
    schedule_items: &[ScheduleItem],
    week_items: &BTreeMap<String, String>,
    now: DateTime,
) -> String {
    let mut candidates: Vec<(DateTime, String)> = Vec::new();

    for item in schedule_items {
        if item.mode == "timer" {
            if item.interval_seconds > 0 {
                let scheme = if item.selected_schemes.is_empty() {
                    item.scheme.clone()
                } else {
                    let order = if item.order.is_empty() {
                        "顺序"
                    } else {
                        &item.order
                    };
                    format!("{order} {} 个方案", item.selected_schemes.len())
                };
                candidates.push((now.add_seconds(item.interval_seconds), scheme));
            }
            continue;
        }
        if let Some((hour, minute)) = parse_hhmm(&item.time) {
            if !item.scheme.is_empty() {
                let target = now.with_time(hour, minute, 0);
                let target = if target < now {
                    target.add_days(1)
                } else {
                    target
                };
                candidates.push((target, item.scheme.clone()));
            }
        }
    }

    for offset in 0..7_u32 {
        let day = (u32::from(now.weekday()) + offset) % 7;
        let Some(scheme) = week_items.get(&day.to_string()) else {
            continue;
        };
        if scheme.is_empty() {
            continue;
        }
        let target = now.midnight().add_days(i64::from(offset));
        let target = if target <= now {
            target.add_days(7)
        } else {
            target
        };
        candidates.push((target, scheme.clone()));
    }

    let Some((target, scheme)) = candidates.into_iter().min_by_key(|(target, _)| *target) else {
        return String::new();
    };
    format!("{} {scheme}", target.format_mmdd_hhmm())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn timer_item(sequential_index: Option<usize>) -> ScheduleItem {
        ScheduleItem {
            mode: "timer".to_owned(),
            sequential_index,
            ..ScheduleItem::default()
        }
    }

    fn names(count: usize) -> Vec<String> {
        (0..count).map(|i| format!("方案{i}")).collect()
    }

    fn week(entries: &[(&str, &str)]) -> BTreeMap<String, String> {
        entries
            .iter()
            .map(|(day, scheme)| (day.to_string(), scheme.to_string()))
            .collect()
    }

    #[test]
    fn datetime_known_dates_and_weekdays() {
        assert_eq!(
            DateTime::from_ymd_hms(1970, 1, 1, 0, 0, 0).days_since_epoch(),
            0
        );
        assert_eq!(DateTime::from_ymd_hms(1970, 1, 1, 0, 0, 0).weekday(), 3);
        assert_eq!(DateTime::from_ymd_hms(2026, 7, 7, 9, 0, 0).weekday(), 1);
        assert_eq!(DateTime::from_ymd_hms(2024, 2, 29, 0, 0, 0).weekday(), 3);
        assert_eq!(DateTime::from_ymd_hms(2000, 3, 1, 0, 0, 0).weekday(), 2);
        assert_eq!(
            DateTime::from_ymd_hms(2026, 7, 7, 9, 0, 0).format_mmdd_hhmm(),
            "07-07 09:00"
        );
    }

    #[test]
    fn datetime_rolls_over_month_and_year_boundaries() {
        assert_eq!(
            DateTime::from_ymd_hms(2026, 1, 31, 23, 0, 0)
                .add_seconds(3_600)
                .format_mmdd_hhmm(),
            "02-01 00:00"
        );
        assert_eq!(
            DateTime::from_ymd_hms(2026, 12, 31, 23, 0, 0)
                .add_seconds(3_600)
                .format_mmdd_hhmm(),
            "01-01 00:00"
        );
        assert_eq!(
            DateTime::from_ymd_hms(2024, 2, 28, 12, 0, 0)
                .add_days(1)
                .format_mmdd_hhmm(),
            "02-29 12:00"
        );
    }

    #[test]
    fn parse_hhmm_accepts_only_two_digit_clock_times() {
        assert_eq!(parse_hhmm("09:30"), Some((9, 30)));
        assert_eq!(parse_hhmm("00:00"), Some((0, 0)));
        assert_eq!(parse_hhmm("23:59"), Some((23, 59)));
        assert_eq!(parse_hhmm("9:30"), None);
        assert_eq!(parse_hhmm("24:00"), None);
        assert_eq!(parse_hhmm("09:60"), None);
        assert_eq!(parse_hhmm(""), None);
    }

    #[test]
    fn next_text_uses_nearest_daily_candidate() {
        let items = [
            ScheduleItem {
                mode: "timer".to_owned(),
                interval_seconds: 3_600,
                scheme: "Timer Scheme".to_owned(),
                ..ScheduleItem::default()
            },
            ScheduleItem {
                mode: "time".to_owned(),
                time: "09:30".to_owned(),
                scheme: "Morning Scheme".to_owned(),
                ..ScheduleItem::default()
            },
        ];
        let text = next_switch_text(
            &items,
            &week(&[("1", "Tuesday Scheme")]),
            DateTime::from_ymd_hms(2026, 7, 7, 9, 0, 0),
        );
        assert_eq!(text, "07-07 09:30 Morning Scheme");
    }

    #[test]
    fn next_text_rolls_past_daily_time_to_next_day() {
        let items = [ScheduleItem {
            mode: "time".to_owned(),
            time: "09:30".to_owned(),
            scheme: "Morning Scheme".to_owned(),
            ..ScheduleItem::default()
        }];
        let text = next_switch_text(
            &items,
            &BTreeMap::new(),
            DateTime::from_ymd_hms(2026, 7, 7, 10, 0, 0),
        );
        assert_eq!(text, "07-08 09:30 Morning Scheme");
    }

    #[test]
    fn next_text_week_today_waits_until_next_week() {
        let text = next_switch_text(
            &[],
            &week(&[("0", "Monday Scheme")]),
            DateTime::from_ymd_hms(2026, 7, 6, 10, 0, 0),
        );
        assert_eq!(text, "07-13 00:00 Monday Scheme");
    }

    #[test]
    fn next_text_week_tomorrow_is_tomorrow_midnight() {
        let text = next_switch_text(
            &[],
            &week(&[("1", "Tuesday Scheme")]),
            DateTime::from_ymd_hms(2026, 7, 6, 10, 0, 0),
        );
        assert_eq!(text, "07-07 00:00 Tuesday Scheme");
    }

    #[test]
    fn next_text_timer_with_selected_schemes_shows_rotation_summary() {
        let items = [ScheduleItem {
            mode: "timer".to_owned(),
            interval_seconds: 3_600,
            order: "随机".to_owned(),
            selected_schemes: vec!["A".to_owned(), "B".to_owned(), "C".to_owned()],
            ..ScheduleItem::default()
        }];
        let text = next_switch_text(
            &items,
            &BTreeMap::new(),
            DateTime::from_ymd_hms(2026, 7, 7, 9, 0, 0),
        );
        assert_eq!(text, "07-07 10:00 随机 3 个方案");
    }

    #[test]
    fn next_text_is_empty_without_candidates() {
        assert_eq!(
            next_switch_text(
                &[],
                &BTreeMap::new(),
                DateTime::from_ymd_hms(2026, 7, 7, 9, 0, 0)
            ),
            ""
        );
    }

    #[test]
    fn pick_scheduled_scheme_empty_names() {
        let picked =
            pick_scheduled_scheme("顺序", &[], RANDOM_SCHEME_VALUE, "顺序", 0, &[], &[], |_| 0);
        assert_eq!(picked, ScheduledScheme::Empty);
    }

    #[test]
    fn pick_scheduled_scheme_random_sentinel_and_order() {
        let all = names(3);
        let picked = pick_scheduled_scheme(
            RANDOM_SCHEME_VALUE,
            &all,
            RANDOM_SCHEME_VALUE,
            "顺序",
            0,
            &[],
            &[],
            |_| 2,
        );
        assert_eq!(picked, ScheduledScheme::Random("方案2".to_owned()));

        let picked = pick_scheduled_scheme(
            "方案0",
            &all,
            RANDOM_SCHEME_VALUE,
            "随机",
            0,
            &[],
            &[],
            |_| 1,
        );
        assert_eq!(picked, ScheduledScheme::Random("方案1".to_owned()));
    }

    #[test]
    fn pick_scheduled_scheme_specific_and_unknown() {
        let all = names(3);
        let picked = pick_scheduled_scheme(
            "方案1",
            &all,
            RANDOM_SCHEME_VALUE,
            "顺序",
            0,
            &[],
            &[],
            |_| 0,
        );
        assert_eq!(picked, ScheduledScheme::Specific("方案1".to_owned()));

        let picked = pick_scheduled_scheme(
            "不存在",
            &all,
            RANDOM_SCHEME_VALUE,
            "顺序",
            0,
            &[],
            &[],
            |_| 0,
        );
        assert_eq!(picked, ScheduledScheme::Empty);
    }

    #[test]
    fn pick_scheduled_scheme_selected_subset_uses_caller_index() {
        let all = names(3);
        let selected = vec!["方案0".to_owned(), "方案2".to_owned()];
        let picked = pick_scheduled_scheme(
            "顺序",
            &all,
            RANDOM_SCHEME_VALUE,
            "顺序",
            3,
            &selected,
            &[],
            |_| 0,
        );
        assert_eq!(picked, ScheduledScheme::Specific("方案2".to_owned()));
    }

    #[test]
    fn pick_scheduled_scheme_sequence_advances_timer_item() {
        let all = names(3);
        let items = [timer_item(Some(0))];
        let picked = pick_scheduled_scheme(
            "顺序",
            &all,
            RANDOM_SCHEME_VALUE,
            "顺序",
            0,
            &[],
            &items,
            |_| 0,
        );
        let ScheduledScheme::Sequential(step) = picked else {
            panic!("expected sequential step");
        };
        assert_eq!(step.current_index, 0);
        assert_eq!(step.next_index, 1);
        assert_eq!(step.scheme, "方案1");
        assert_eq!(step.updated_items[0].sequential_index, Some(1));
    }

    #[test]
    fn pick_scheduled_scheme_sequence_wraps_stale_index() {
        let all = names(3);
        let items = [timer_item(Some(5))];
        let step = sequential_step(&items, &all).unwrap();
        assert_eq!(step.current_index, 5);
        assert_eq!(step.next_index, 0);
        assert_eq!(step.scheme, "方案0");
        assert_eq!(step.updated_items[0].sequential_index, Some(0));
    }

    #[test]
    fn pick_scheduled_scheme_sequence_without_timer_item_still_rotates() {
        let all = names(3);
        let step = sequential_step(&[], &all).unwrap();
        assert_eq!(step.current_index, 0);
        assert_eq!(step.next_index, 1);
        assert_eq!(step.scheme, "方案1");
        assert_eq!(step.updated_items, Vec::<ScheduleItem>::new());
    }

    // State property tests: the ordered rotation is a small state machine whose
    // only transition is `sequential_step`. A deterministic xorshift generator
    // provides the random inputs without pulling in a non-std dependency.

    struct SimpleRng(u64);

    impl SimpleRng {
        fn next_u64(&mut self) -> u64 {
            let mut x = self.0;
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            self.0 = x;
            x
        }

        fn below(&mut self, bound: usize) -> usize {
            (self.next_u64() % bound as u64) as usize
        }
    }

    #[test]
    fn ordered_rotation_matches_round_robin_formula_for_random_state() {
        let mut rng = SimpleRng(0x9E37_79B9_7F4A_7C15);
        for _ in 0..10_000 {
            let len = rng.below(12) + 1;
            let all = names(len);
            let stored = rng.below(200);
            let items = [timer_item(Some(stored))];
            let step = sequential_step(&items, &all).unwrap();

            let expected_next = (stored % len + 1) % len;
            assert_eq!(step.current_index, stored);
            assert_eq!(step.next_index, expected_next);
            assert_eq!(step.scheme, all[expected_next]);
            assert_eq!(step.updated_items[0].sequential_index, Some(expected_next));
            // The pure step never mutates its inputs.
            assert_eq!(items[0].sequential_index, Some(stored));
        }
    }

    #[test]
    fn failed_apply_does_not_consume_sequence() {
        let mut rng = SimpleRng(0xD1B5_4A32_D192_ED03);
        for _ in 0..10_000 {
            let len = rng.below(12) + 1;
            let all = names(len);
            let stored = rng.below(200);
            let items = [timer_item(Some(stored))];

            let first = sequential_step(&items, &all).unwrap();
            // No commit happened, so a retry must produce the same step.
            let retry = sequential_step(&items, &all).unwrap();
            assert_eq!(first, retry);
            assert_eq!(items[0].sequential_index, Some(stored));
        }
    }

    #[test]
    fn committed_rotation_walks_through_all_names_in_order() {
        for len in 1..=9 {
            let all = names(len);
            for start in 0..=(2 * len) {
                let mut items = vec![timer_item(Some(start))];
                let mut seen = Vec::new();
                for _ in 0..(3 * len) {
                    let step = sequential_step(&items, &all).unwrap();
                    seen.push(step.scheme.clone());
                    items = step.updated_items;
                }
                for (offset, scheme) in seen.iter().enumerate() {
                    let expected = &all[(start % len + 1 + offset) % len];
                    assert_eq!(scheme, expected, "len={len} start={start} offset={offset}");
                }
                let final_index = items[0].sequential_index.unwrap();
                assert_eq!(final_index, (start % len + 3 * len) % len);
            }
        }
    }

    #[test]
    fn next_text_timer_output_matches_now_plus_interval() {
        let mut rng = SimpleRng(0x1234_5678_9ABC_DEF0);
        for _ in 0..1_000 {
            let seconds = rng.below(86_400) as i64;
            let interval = rng.below(7_200) as i64 + 1;
            let items = [ScheduleItem {
                mode: "timer".to_owned(),
                interval_seconds: interval,
                scheme: "S".to_owned(),
                ..ScheduleItem::default()
            }];
            let now = DateTime::from_ymd_hms(2026, 1, 1, 0, 0, 0).add_seconds(seconds);
            let text = next_switch_text(&items, &BTreeMap::new(), now);
            let expected = format!("{} S", now.add_seconds(interval).format_mmdd_hhmm());
            assert_eq!(text, expected);
        }
    }
}
