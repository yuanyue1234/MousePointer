//! Runtime scheduling state machine and configuration adaptation migrated from
//! `main.py`, `fluent_ui.py`, and `cursor_core/switching.py`.
//!
//! Responsibilities:
//! - Resolve `schedule.json`, `week_schedule.json`, and the cursor scheme library
//!   from explicit paths or `MouseCursorThemeBuilder` app-data settings.
//! - Adapt legacy JSON payloads (UTF-8 BOM, string/number coercions, missing
//!   defaults, unknown-field preservation on `sequential_index` persistence).
//! - Cache schedule state with a `(mtime_ns, size)` file signature and minimum
//!   poll-check interval using an abstract [`SchedulerClock`].
//! - Drive `input`, `timer`, daily `HH:MM`, and weekly `0..=6` switching with
//!   in-flight / manual-task deferral, retry backoff, and consume-on-success
//!   semantics for deduplication keys, timer index/timestamp, and persisted
//!   `sequential_index`.

use crate::switching::{self, RANDOM_SCHEME_VALUE, ScheduleItem, ScheduledScheme, SequentialStep};
use crate::{
    cursor_apply::{ApplyLockProvider, OsFileLock},
    schedule_editor::SCHEDULE_LOCK_FILE_NAME,
};
use serde_json::{Map, Value};
use std::{
    cell::Cell,
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, Instant, UNIX_EPOCH},
};

/// Default minimum interval between stat/reload checks in [`ScheduleStateCache`].
pub const DEFAULT_CACHE_CHECK_INTERVAL: Duration = Duration::from_millis(750);

/// Default cooldown before retrying after a failed scheduled apply.
pub const DEFAULT_RETRY_BACKOFF: Duration = Duration::from_secs(5);

#[cfg(test)]
use std::sync::atomic::{AtomicU64, Ordering};
#[cfg(test)]
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

/// Clock abstraction for monotonic intervals and local civil wall-clock time.
pub trait SchedulerClock {
    fn monotonic_now(&self) -> Duration;
    fn local_now(&self) -> jiff::civil::DateTime;
}

/// Production clock backed by `std::time::Instant` and `jiff::Zoned::now()`.
#[derive(Debug, Clone)]
pub struct SystemSchedulerClock {
    origin: Instant,
}

impl Default for SystemSchedulerClock {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemSchedulerClock {
    pub fn new() -> Self {
        Self {
            origin: Instant::now(),
        }
    }
}

impl SchedulerClock for SystemSchedulerClock {
    fn monotonic_now(&self) -> Duration {
        self.origin.elapsed()
    }

    fn local_now(&self) -> jiff::civil::DateTime {
        jiff::Zoned::now().datetime()
    }
}

/// Deterministic fake clock for tests and state-machine simulations.
#[derive(Debug, Clone)]
pub struct FakeClock {
    monotonic: Cell<Duration>,
    local: Cell<jiff::civil::DateTime>,
}

impl FakeClock {
    pub fn new(monotonic: Duration, local: jiff::civil::DateTime) -> Self {
        Self {
            monotonic: Cell::new(monotonic),
            local: Cell::new(local),
        }
    }

    pub fn from_local_ymd_hms(
        year: i16,
        month: i8,
        day: i8,
        hour: i8,
        minute: i8,
        second: i8,
    ) -> Self {
        let local = jiff::civil::date(year, month, day).at(hour, minute, second, 0);
        Self::new(Duration::ZERO, local)
    }

    pub fn set_monotonic(&self, now: Duration) {
        self.monotonic.set(now);
    }

    pub fn set_local(&self, local: jiff::civil::DateTime) {
        self.local.set(local);
    }

    pub fn advance_monotonic(&self, delta: Duration) {
        self.monotonic
            .set(self.monotonic.get().saturating_add(delta));
    }

    pub fn advance_local(&self, delta: Duration) {
        if let Ok(signed) = jiff::SignedDuration::try_from(delta)
            && let Ok(next) = self.local.get().checked_add(signed)
        {
            self.local.set(next);
        }
    }

    /// Advance both the monotonic clock and the local wall-clock time together.
    pub fn advance(&self, delta: Duration) {
        self.advance_monotonic(delta);
        self.advance_local(delta);
    }
}

impl SchedulerClock for FakeClock {
    fn monotonic_now(&self) -> Duration {
        self.monotonic.get()
    }

    fn local_now(&self) -> jiff::civil::DateTime {
        self.local.get()
    }
}

/// Convert a `jiff::civil::DateTime` into [`crate::switching::DateTime`].
pub fn to_switching_datetime(dt: jiff::civil::DateTime) -> switching::DateTime {
    switching::DateTime::from_ymd_hms(
        i32::from(dt.year()),
        dt.month() as u32,
        dt.day() as u32,
        dt.hour() as u32,
        dt.minute() as u32,
        dt.second() as u32,
    )
}

/// File locations used by the scheduler runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchedulePaths {
    pub schedule_file: PathBuf,
    pub week_schedule_file: PathBuf,
    pub scheme_library: PathBuf,
}

impl SchedulePaths {
    pub fn new(
        schedule_file: impl Into<PathBuf>,
        week_schedule_file: impl Into<PathBuf>,
        scheme_library: impl Into<PathBuf>,
    ) -> Self {
        Self {
            schedule_file: schedule_file.into(),
            week_schedule_file: week_schedule_file.into(),
            scheme_library: scheme_library.into(),
        }
    }

    /// Resolve paths relative to an app-data root (reading `settings.json` for `storage_root`).
    pub fn from_app_data(app_data: &Path) -> Self {
        let storage_root =
            read_storage_root(app_data).unwrap_or_else(|| app_data.join("mouse_files"));
        Self {
            schedule_file: app_data.join("schedule.json"),
            week_schedule_file: app_data.join("week_schedule.json"),
            scheme_library: storage_root.join("schemes"),
        }
    }

    /// Resolve paths from `%APPDATA%\MouseCursorThemeBuilder` (falling back to `%USERPROFILE%`).
    pub fn default_from_env() -> io::Result<Self> {
        let base = std::env::var_os("APPDATA")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "找不到用户配置目录"))?;
        Ok(Self::from_app_data(
            &PathBuf::from(base).join("MouseCursorThemeBuilder"),
        ))
    }
}

fn read_storage_root(app_data: &Path) -> Option<PathBuf> {
    let bytes = fs::read(app_data.join("settings.json")).ok()?;
    let value: Value = serde_json::from_slice(strip_utf8_bom(&bytes)).ok()?;
    let raw = value.get("storage_root")?.as_str()?.trim();
    if raw.is_empty() {
        None
    } else {
        Some(PathBuf::from(raw))
    }
}

fn strip_utf8_bom(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes)
}

/// Which config file produced a load diagnostic.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScheduleConfigTarget {
    DailySchedule,
    WeekSchedule,
}

/// Non-fatal diagnostic emitted when reading or parsing a schedule config file fails.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduleLoadIssue {
    pub target: ScheduleConfigTarget,
    pub message: String,
}

/// Adapted entry from `schedule.json`, retaining `input` scheme mappings alongside [`ScheduleItem`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduleEntry {
    pub item: ScheduleItem,
    pub input_schemes: BTreeMap<String, String>,
}

/// Poll cadence profile matching the GUI/tray (`TrayOrGui`) or `--background` daemon (`Background`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PollProfile {
    TrayOrGui,
    Background,
}

/// Normalized configuration loaded from `schedule.json` and `week_schedule.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScheduleConfig {
    pub items: Vec<ScheduleItem>,
    pub entries: Vec<ScheduleEntry>,
    pub week_items: BTreeMap<String, String>,
}

impl ScheduleConfig {
    pub fn is_empty(&self) -> bool {
        self.items.is_empty() && self.week_items.is_empty()
    }

    pub fn has_input_mode(&self) -> bool {
        self.items.iter().any(|item| item.mode == "input")
    }

    pub fn has_timer_mode(&self) -> bool {
        self.items.iter().any(|item| item.mode == "timer")
    }

    /// Format the next scheduled switch summary (`MM-DD HH:MM <scheme>`) via `crate::switching`.
    pub fn next_switch_text(&self, local_now: jiff::civil::DateTime) -> String {
        switching::next_switch_text(
            &self.items,
            &self.week_items,
            to_switching_datetime(local_now),
        )
    }

    /// Recommended poll interval matching `fluent_ui.py` and `main.py::run_background`.
    pub fn recommended_poll_interval(&self, profile: PollProfile) -> Duration {
        match profile {
            PollProfile::TrayOrGui => {
                if self.has_input_mode() {
                    Duration::from_millis(250)
                } else if self.has_timer_mode() {
                    Duration::from_millis(1_000)
                } else {
                    Duration::from_millis(10_000)
                }
            }
            PollProfile::Background => {
                if self.has_input_mode() {
                    Duration::from_millis(120)
                } else if self.has_timer_mode() {
                    Duration::from_millis(250)
                } else {
                    Duration::from_secs(30)
                }
            }
        }
    }
}

/// Load and adapt `schedule.json` and `week_schedule.json` without failing on missing or corrupt files.
pub fn load_schedule_state(
    schedule_file: &Path,
    week_schedule_file: &Path,
    mut on_error: Option<&mut dyn FnMut(&str)>,
) -> ScheduleConfig {
    let (config, issues) = load_schedule_files(schedule_file, week_schedule_file);
    if let Some(cb) = on_error.as_deref_mut() {
        for issue in &issues {
            cb(&issue.message);
        }
    }
    config
}

/// Load and adapt both schedule files for [`SchedulePaths`], returning the config and any load issues.
pub fn load_schedule_config(paths: &SchedulePaths) -> (ScheduleConfig, Vec<ScheduleLoadIssue>) {
    load_schedule_files(&paths.schedule_file, &paths.week_schedule_file)
}

fn load_schedule_files(
    schedule_file: &Path,
    week_schedule_file: &Path,
) -> (ScheduleConfig, Vec<ScheduleLoadIssue>) {
    let mut issues = Vec::new();
    let entries = load_daily_entries(schedule_file, &mut issues);
    let items = entries.iter().map(|entry| entry.item.clone()).collect();
    let week_items = load_week_items(week_schedule_file, &mut issues);
    (
        ScheduleConfig {
            items,
            entries,
            week_items,
        },
        issues,
    )
}

fn load_daily_entries(
    schedule_file: &Path,
    issues: &mut Vec<ScheduleLoadIssue>,
) -> Vec<ScheduleEntry> {
    let bytes = match fs::read(schedule_file) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Vec::new(),
        Err(err) => {
            issues.push(ScheduleLoadIssue {
                target: ScheduleConfigTarget::DailySchedule,
                message: format!("读取时间切换配置失败: {err}"),
            });
            return Vec::new();
        }
    };
    let value: Value = match serde_json::from_slice(strip_utf8_bom(&bytes)) {
        Ok(value) => value,
        Err(err) => {
            issues.push(ScheduleLoadIssue {
                target: ScheduleConfigTarget::DailySchedule,
                message: format!("读取时间切换配置失败: {err}"),
            });
            return Vec::new();
        }
    };
    let Some(array) = value.as_array() else {
        return Vec::new();
    };
    array.iter().filter_map(adapt_schedule_entry).collect()
}

fn load_week_items(
    week_schedule_file: &Path,
    issues: &mut Vec<ScheduleLoadIssue>,
) -> BTreeMap<String, String> {
    let bytes = match fs::read(week_schedule_file) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return BTreeMap::new(),
        Err(err) => {
            issues.push(ScheduleLoadIssue {
                target: ScheduleConfigTarget::WeekSchedule,
                message: format!("读取星期切换配置失败: {err}"),
            });
            return BTreeMap::new();
        }
    };
    let value: Value = match serde_json::from_slice(strip_utf8_bom(&bytes)) {
        Ok(value) => value,
        Err(err) => {
            issues.push(ScheduleLoadIssue {
                target: ScheduleConfigTarget::WeekSchedule,
                message: format!("读取星期切换配置失败: {err}"),
            });
            return BTreeMap::new();
        }
    };
    let Some(object) = value.as_object() else {
        return BTreeMap::new();
    };
    let mut week_items = BTreeMap::new();
    for (day, val) in object {
        if let Some(scheme) = val.as_str() {
            week_items.insert(day.clone(), scheme.to_owned());
        }
    }
    week_items
}

fn adapt_schedule_entry(raw: &Value) -> Option<ScheduleEntry> {
    let obj = raw.as_object()?;
    let mode = json_string(obj.get("mode"));
    let interval_seconds = json_i64(obj.get("interval_seconds")).unwrap_or(0);
    let raw_order = json_string(obj.get("order"));
    let order = if raw_order.is_empty() {
        "顺序".to_owned()
    } else {
        raw_order
    };
    let scheme = json_string(obj.get("scheme"));
    let time = json_string(obj.get("time"));
    let selected_schemes = obj
        .get("selected_schemes")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|val| val.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    let sequential_index = json_usize(obj.get("sequential_index"));

    let mut input_schemes = BTreeMap::new();
    for (key, val) in obj {
        if let Some(state_name) = key.strip_suffix("_scheme")
            && !state_name.is_empty()
            && let Some(scheme_name) = val.as_str()
        {
            input_schemes.insert(state_name.to_owned(), scheme_name.to_owned());
        }
    }

    Some(ScheduleEntry {
        item: ScheduleItem {
            mode,
            interval_seconds,
            order,
            scheme,
            time,
            selected_schemes,
            sequential_index,
        },
        input_schemes,
    })
}

fn json_string(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => text.clone(),
        _ => String::new(),
    }
}

fn json_i64(value: Option<&Value>) -> Option<i64> {
    match value? {
        Value::Number(num) => num
            .as_i64()
            .or_else(|| num.as_u64().and_then(|u| i64::try_from(u).ok()))
            .or_else(|| num.as_f64().map(|f| f as i64)),
        Value::String(text) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                None
            } else {
                trimmed
                    .parse::<i64>()
                    .ok()
                    .or_else(|| trimmed.parse::<f64>().ok().map(|f| f as i64))
            }
        }
        _ => None,
    }
}

fn json_usize(value: Option<&Value>) -> Option<usize> {
    match value? {
        Value::Number(num) => num
            .as_u64()
            .and_then(|u| usize::try_from(u).ok())
            .or_else(|| {
                num.as_i64()
                    .filter(|i| *i >= 0)
                    .and_then(|i| usize::try_from(i).ok())
            })
            .or_else(|| {
                num.as_f64()
                    .filter(|f| f.is_finite() && *f >= 0.0 && f.fract() == 0.0)
                    .map(|f| f as usize)
            }),
        Value::String(text) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                None
            } else {
                trimmed.parse::<usize>().ok()
            }
        }
        _ => None,
    }
}

/// Persist `sequential_index` on the first `timer` object in `schedule.json`, preserving all other
/// entries and unknown fields.
///
/// Returns `Ok(true)` if an entry was updated and written, or `Ok(false)` if `schedule.json` does
/// not exist, is not a JSON array, or contains no `timer` object.
pub fn persist_sequential_index(schedule_file: &Path, next_index: usize) -> io::Result<bool> {
    persist_index(schedule_file, next_index, None)
}

fn persist_index(
    schedule_file: &Path,
    next_index: usize,
    expected: Option<&ScheduleItem>,
) -> io::Result<bool> {
    let lock = schedule_file.with_file_name(SCHEDULE_LOCK_FILE_NAME);
    let _guard = OsFileLock.acquire(&lock, Duration::from_secs(5))?;
    let bytes = match fs::read(schedule_file) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(err) => return Err(err),
    };
    let mut parsed: Value = serde_json::from_slice(strip_utf8_bom(&bytes))
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    let Some(items) = parsed.as_array_mut() else {
        return Ok(false);
    };
    let mut updated = false;
    for item in items {
        if item.get("mode").and_then(Value::as_str) == Some("timer")
            && let Some(expected) = expected
        {
            let Some(mut current) = adapt_schedule_entry(item).map(|entry| entry.item) else {
                return Ok(false);
            };
            current.sequential_index = expected.sequential_index;
            if current != *expected {
                return Ok(false);
            }
        }
        if let Some(obj) = item.as_object_mut()
            && obj.get("mode").and_then(Value::as_str) == Some("timer")
        {
            obj.insert(
                "sequential_index".to_owned(),
                Value::from(next_index as u64),
            );
            updated = true;
            break;
        }
    }
    if !updated {
        return Ok(false);
    }
    write_json_atomic(schedule_file, &parsed)?;
    Ok(true)
}

#[cfg(test)]
#[test]
fn in_flight_timer_does_not_consume_the_replacement_rule() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("schedule.json");
    let old = serde_json::json!({"mode": "timer", "scheme": "顺序", "interval_seconds": 2});
    let new = serde_json::json!({"mode": "timer", "scheme": "顺序", "interval_seconds": 30});
    let expected = adapt_schedule_entry(&old).unwrap().item;
    let current = serde_json::to_vec(&[new]).unwrap();
    fs::write(&file, &current).unwrap();
    assert!(!persist_index(&file, 1, Some(&expected)).unwrap());
    assert_eq!(fs::read(&file).unwrap(), current);
}

use crate::atomic_file::write_json as write_json_atomic;

/// Compute the sort key for a scheme directory, matching `main.py::scheme_order_value`.
pub fn scheme_order_value(scheme_dir: &Path) -> f64 {
    let manifest_path = scheme_dir.join("scheme.json");
    if let Ok(bytes) = fs::read(&manifest_path)
        && let Ok(Value::Object(map)) = serde_json::from_slice::<Value>(strip_utf8_bom(&bytes))
    {
        for key in ["order", "created_at", "saved_at"] {
            if let Some(val) = map.get(key) {
                if let Some(num) = val.as_f64()
                    && num.is_finite()
                {
                    return num;
                }
                if let Some(text) = val.as_str()
                    && let Some(ts) = parse_iso_timestamp_seconds(text)
                {
                    return ts;
                }
            }
        }
    }
    if let Ok(meta) = fs::metadata(scheme_dir) {
        let stamp = meta.created().or_else(|_| meta.modified()).ok();
        if let Some(time) = stamp
            && let Ok(dur) = time.duration_since(UNIX_EPOCH)
        {
            return dur.as_secs_f64();
        }
    }
    0.0
}

fn parse_iso_timestamp_seconds(text: &str) -> Option<f64> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(ts) = trimmed.parse::<jiff::Timestamp>() {
        return Some(ts.as_second() as f64 + (ts.subsec_nanosecond() as f64) / 1_000_000_000.0);
    }
    if let Ok(zoned) = trimmed.parse::<jiff::Zoned>() {
        let ts = zoned.timestamp();
        return Some(ts.as_second() as f64 + (ts.subsec_nanosecond() as f64) / 1_000_000_000.0);
    }
    if let Ok(dt) = trimmed.parse::<jiff::civil::DateTime>() {
        let zoned = dt.to_zoned(jiff::tz::TimeZone::system()).ok()?;
        let ts = zoned.timestamp();
        return Some(ts.as_second() as f64 + (ts.subsec_nanosecond() as f64) / 1_000_000_000.0);
    }
    None
}

/// Discover valid scheme directory names ordered by [`scheme_order_value`], matching
/// `cursor_core/switching.py::available_scheme_names`.
pub fn available_scheme_names(scheme_library: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(scheme_library) else {
        return Vec::new();
    };
    let mut found: Vec<(f64, String)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let manifest_path = path.join("scheme.json");
        let Ok(bytes) = fs::read(&manifest_path) else {
            continue;
        };
        let Ok(Value::Object(manifest)) = serde_json::from_slice::<Value>(strip_utf8_bom(&bytes))
        else {
            continue;
        };
        let Some(Value::Object(files)) = manifest.get("files") else {
            continue;
        };
        let has_cursor = files.values().any(|value| {
            let Some(rel) = value.as_str() else {
                return false;
            };
            !rel.trim().is_empty() && path.join(rel).is_file()
        });
        if !has_cursor {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        found.push((scheme_order_value(&path), name.to_owned()));
    }
    found.sort_by(|(order_a, name_a), (order_b, name_b)| {
        order_a.total_cmp(order_b).then_with(|| name_a.cmp(name_b))
    });
    found.into_iter().map(|(_, name)| name).collect()
}

/// Resolve an input-mode scheme name, mirroring `cursor_core/switching.py::resolve_input_switch_scheme`.
pub fn resolve_input_switch_scheme(
    entry: &ScheduleEntry,
    state: &str,
    all_names: &[String],
) -> Option<String> {
    let raw = entry.input_schemes.get(state)?.trim();
    if raw.is_empty() || raw == RANDOM_SCHEME_VALUE {
        return None;
    }
    all_names
        .iter()
        .any(|name| name == raw)
        .then(|| raw.to_owned())
}

/// File metadata signature `(mtime_ns, size)` mirroring `cursor_core/switching.py::_file_signature`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FileSignature {
    pub mtime_ns: u128,
    pub size: u64,
}

pub fn file_signature(path: &Path) -> FileSignature {
    let Ok(meta) = fs::metadata(path) else {
        return FileSignature::default();
    };
    let mtime_ns = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    FileSignature {
        mtime_ns,
        size: meta.len(),
    }
}

/// Cached loader for `schedule.json` and `week_schedule.json`.
#[derive(Debug, Clone)]
pub struct ScheduleStateCache {
    schedule_file: PathBuf,
    week_schedule_file: PathBuf,
    min_check_interval: Duration,
    checked_at: Option<Duration>,
    signature: Option<(FileSignature, FileSignature)>,
    value: ScheduleConfig,
    issues: Vec<ScheduleLoadIssue>,
    load_count: usize,
}

impl ScheduleStateCache {
    pub fn new(schedule_file: impl Into<PathBuf>, week_schedule_file: impl Into<PathBuf>) -> Self {
        Self {
            schedule_file: schedule_file.into(),
            week_schedule_file: week_schedule_file.into(),
            min_check_interval: DEFAULT_CACHE_CHECK_INTERVAL,
            checked_at: None,
            signature: None,
            value: ScheduleConfig::default(),
            issues: Vec::new(),
            load_count: 0,
        }
    }

    pub fn with_min_check_interval(mut self, interval: Duration) -> Self {
        self.min_check_interval = interval;
        self
    }

    pub fn schedule_file(&self) -> &Path {
        &self.schedule_file
    }

    pub fn week_schedule_file(&self) -> &Path {
        &self.week_schedule_file
    }

    pub fn load_count(&self) -> usize {
        self.load_count
    }

    pub fn last_issues(&self) -> &[ScheduleLoadIssue] {
        &self.issues
    }

    pub fn invalidate(&mut self) {
        self.checked_at = None;
        self.signature = None;
    }

    /// Load schedule config, avoiding stat/JSON parsing when unchanged or checked recently.
    pub fn load(&mut self, clock: &impl SchedulerClock, force: bool) -> &ScheduleConfig {
        self.load_with_diagnostics(clock, force).0
    }

    pub fn load_with_diagnostics(
        &mut self,
        clock: &impl SchedulerClock,
        force: bool,
    ) -> (&ScheduleConfig, &[ScheduleLoadIssue]) {
        let now = clock.monotonic_now();
        if !force
            && self.signature.is_some()
            && self
                .checked_at
                .is_some_and(|prev| now.saturating_sub(prev) < self.min_check_interval)
        {
            return (&self.value, &self.issues);
        }
        self.checked_at = Some(now);
        let signature = (
            file_signature(&self.schedule_file),
            file_signature(&self.week_schedule_file),
        );
        if force || Some(signature) != self.signature {
            let (value, issues) =
                load_schedule_files(&self.schedule_file, &self.week_schedule_file);
            self.value = value;
            self.issues = issues;
            self.signature = Some(signature);
            self.load_count += 1;
        }
        (&self.value, &self.issues)
    }
}

/// Reason an automatic scheduled switch was deferred without evaluating or applying.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeferReason {
    ApplyRunning,
    ManualTaskRunning,
    RetryBackoff { retry_at: Duration },
}

/// Which schedule rule triggered a switch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScheduleRuleKind {
    Input { state: String },
    Timer,
    DailyTime { time: String },
    Week { weekday: u8 },
}

/// Pending scheduled apply plan produced by [`SchedulerRuntime::poll_due_apply`].
///
/// The caller must report the result back via [`SchedulerRuntime::finish_apply`] so keys,
/// timer index/timestamp, and `sequential_index` are consumed only on success.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduledApplyPlan {
    pub scheme: String,
    pub kind: ScheduleRuleKind,
    pub consume_key: Option<String>,
    pub timer_applied: bool,
    pub sequential_step: Option<SequentialStep>,
}

/// Result of polling the scheduler runtime for a due apply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PollOutcome {
    Deferred(DeferReason),
    Idle,
    Apply(ScheduledApplyPlan),
}

/// Result of completing a scheduled apply via [`SchedulerRuntime::finish_apply`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApplyCompletion {
    Applied {
        scheme: String,
        consumed_key: Option<String>,
        timer_index: usize,
        persisted_sequential_index: Option<usize>,
        persist_error: Option<String>,
    },
    Failed {
        scheme: String,
        error: String,
        retry_at: Duration,
    },
}

/// Result of running a single synchronous [`SchedulerRuntime::tick`] cycle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TickOutcome {
    Deferred(DeferReason),
    Idle,
    Completed(ApplyCompletion),
}

/// Stateful scheduler runtime tracking deduplication keys, timer cadence, retry backoff,
/// and sequential index persistence.
#[derive(Debug, Clone)]
pub struct SchedulerRuntime {
    paths: SchedulePaths,
    cache: ScheduleStateCache,
    last_schedule_key: String,
    last_timer_at: Option<Duration>,
    timer_schedule_index: usize,
    apply_running: bool,
    manual_task_running: bool,
    retry_at: Option<Duration>,
    retry_backoff: Duration,
}

impl SchedulerRuntime {
    pub fn new(paths: SchedulePaths) -> Self {
        let cache = ScheduleStateCache::new(&paths.schedule_file, &paths.week_schedule_file);
        Self {
            paths,
            cache,
            last_schedule_key: String::new(),
            last_timer_at: None,
            timer_schedule_index: 0,
            apply_running: false,
            manual_task_running: false,
            retry_at: None,
            retry_backoff: DEFAULT_RETRY_BACKOFF,
        }
    }

    pub fn with_retry_backoff(mut self, backoff: Duration) -> Self {
        self.retry_backoff = backoff;
        self
    }

    pub fn with_min_check_interval(mut self, interval: Duration) -> Self {
        self.cache = self.cache.with_min_check_interval(interval);
        self
    }

    pub fn paths(&self) -> &SchedulePaths {
        &self.paths
    }

    pub fn cache(&self) -> &ScheduleStateCache {
        &self.cache
    }

    pub fn cache_mut(&mut self) -> &mut ScheduleStateCache {
        &mut self.cache
    }

    pub fn last_schedule_key(&self) -> &str {
        &self.last_schedule_key
    }

    pub fn last_timer_at(&self) -> Option<Duration> {
        self.last_timer_at
    }

    pub fn timer_schedule_index(&self) -> usize {
        self.timer_schedule_index
    }

    pub fn apply_running(&self) -> bool {
        self.apply_running
    }

    pub fn manual_task_running(&self) -> bool {
        self.manual_task_running
    }

    pub fn set_manual_task_running(&mut self, running: bool) {
        self.manual_task_running = running;
    }

    pub fn retry_at(&self) -> Option<Duration> {
        self.retry_at
    }

    pub fn clear_retry_backoff(&mut self) {
        self.retry_at = None;
    }

    pub fn refresh_config(&mut self, clock: &impl SchedulerClock) -> &ScheduleConfig {
        self.cache.load(clock, true)
    }

    pub fn next_switch_text(&mut self, clock: &impl SchedulerClock, force: bool) -> String {
        let local_now = clock.local_now();
        self.cache.load(clock, force).next_switch_text(local_now)
    }

    /// Evaluate whether a scheduled apply is due, resolving available schemes from `paths.scheme_library`.
    pub fn poll_due_apply(
        &mut self,
        clock: &impl SchedulerClock,
        input_state: Option<&str>,
        random_index: impl FnMut(usize) -> usize,
    ) -> PollOutcome {
        let names = available_scheme_names(&self.paths.scheme_library);
        self.poll_due_apply_with_names(clock, &names, input_state, random_index)
    }

    /// Evaluate whether a scheduled apply is due against an explicit list of scheme names.
    ///
    /// When [`PollOutcome::Apply`] is returned, `apply_running` is set to `true` until
    /// [`Self::finish_apply`] is called.
    pub fn poll_due_apply_with_names(
        &mut self,
        clock: &impl SchedulerClock,
        all_names: &[String],
        input_state: Option<&str>,
        random_index: impl FnMut(usize) -> usize,
    ) -> PollOutcome {
        let monotonic_now = clock.monotonic_now();
        if self.apply_running {
            return PollOutcome::Deferred(DeferReason::ApplyRunning);
        }
        if self.manual_task_running {
            return PollOutcome::Deferred(DeferReason::ManualTaskRunning);
        }
        if let Some(retry_at) = self.retry_at
            && monotonic_now < retry_at
        {
            return PollOutcome::Deferred(DeferReason::RetryBackoff { retry_at });
        }

        let local_now = clock.local_now();
        self.cache.load(clock, false);
        if self.cache.value.is_empty() {
            return PollOutcome::Idle;
        }

        let plan = evaluate_due_plan(
            &self.cache.value,
            local_now,
            monotonic_now,
            &self.last_schedule_key,
            self.last_timer_at,
            self.timer_schedule_index,
            all_names,
            input_state,
            random_index,
        );
        match plan {
            Some(plan) => {
                self.apply_running = true;
                PollOutcome::Apply(plan)
            }
            None => PollOutcome::Idle,
        }
    }

    /// Commit or roll back runtime state after executing a [`ScheduledApplyPlan`].
    ///
    /// Keys, timer state, and persisted `sequential_index` are updated only when `result` is `Ok(())`.
    /// On `Err`, retry backoff is armed and all scheduling state remains unconsumed.
    pub fn finish_apply(
        &mut self,
        clock: &impl SchedulerClock,
        plan: ScheduledApplyPlan,
        result: Result<(), String>,
    ) -> ApplyCompletion {
        self.apply_running = false;
        let now = clock.monotonic_now();
        match result {
            Ok(()) => {
                self.retry_at = None;
                let consumed_key = plan.consume_key.clone();
                if let Some(key) = plan.consume_key {
                    self.last_schedule_key = key;
                }
                if plan.timer_applied {
                    self.last_timer_at = Some(now);
                    self.timer_schedule_index += 1;
                }
                let mut persisted_sequential_index = None;
                let mut persist_error = None;
                if let Some(step) = plan.sequential_step {
                    if let Some(timer) = step.updated_items.iter().find(|item| item.mode == "timer")
                    {
                        match persist_index(&self.paths.schedule_file, step.next_index, Some(timer))
                        {
                            Ok(true) => {
                                persisted_sequential_index = Some(step.next_index);
                                self.cache.invalidate();
                            }
                            Ok(false) => {}
                            Err(err) => {
                                persist_error = Some(err.to_string());
                            }
                        }
                    }
                }
                ApplyCompletion::Applied {
                    scheme: plan.scheme,
                    consumed_key,
                    timer_index: self.timer_schedule_index,
                    persisted_sequential_index,
                    persist_error,
                }
            }
            Err(error) => {
                let retry_at = now.saturating_add(self.retry_backoff);
                self.retry_at = Some(retry_at);
                ApplyCompletion::Failed {
                    scheme: plan.scheme,
                    error,
                    retry_at,
                }
            }
        }
    }

    /// Run one synchronous poll-and-apply cycle against `paths.scheme_library`.
    pub fn tick(
        &mut self,
        clock: &impl SchedulerClock,
        input_state: Option<&str>,
        random_index: impl FnMut(usize) -> usize,
        apply_fn: impl FnMut(&str) -> Result<(), String>,
    ) -> TickOutcome {
        let names = available_scheme_names(&self.paths.scheme_library);
        self.tick_with_names(clock, &names, input_state, random_index, apply_fn)
    }

    /// Run one synchronous poll-and-apply cycle against an explicit list of scheme names.
    pub fn tick_with_names(
        &mut self,
        clock: &impl SchedulerClock,
        all_names: &[String],
        input_state: Option<&str>,
        random_index: impl FnMut(usize) -> usize,
        mut apply_fn: impl FnMut(&str) -> Result<(), String>,
    ) -> TickOutcome {
        match self.poll_due_apply_with_names(clock, all_names, input_state, random_index) {
            PollOutcome::Deferred(reason) => TickOutcome::Deferred(reason),
            PollOutcome::Idle => TickOutcome::Idle,
            PollOutcome::Apply(plan) => {
                let result = apply_fn(&plan.scheme);
                TickOutcome::Completed(self.finish_apply(clock, plan, result))
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn evaluate_due_plan(
    config: &ScheduleConfig,
    local_now: jiff::civil::DateTime,
    monotonic_now: Duration,
    last_schedule_key: &str,
    last_timer_at: Option<Duration>,
    timer_schedule_index: usize,
    all_names: &[String],
    input_state: Option<&str>,
    mut random_index: impl FnMut(usize) -> usize,
) -> Option<ScheduledApplyPlan> {
    let date_prefix = format!(
        "{:04}-{:02}-{:02}",
        local_now.year(),
        local_now.month(),
        local_now.day()
    );
    let current_hhmm = format!("{:02}:{:02}", local_now.hour(), local_now.minute());

    for entry in &config.entries {
        let item = &entry.item;
        if item.mode == "input" {
            if let Some(state_name) = input_state
                && let Some(raw_scheme) = entry.input_schemes.get(state_name)
                && !raw_scheme.is_empty()
            {
                let key = format!("input|{state_name}|{raw_scheme}");
                if key != last_schedule_key
                    && let Some(picked) = resolve_input_switch_scheme(entry, state_name, all_names)
                {
                    return Some(ScheduledApplyPlan {
                        scheme: picked,
                        kind: ScheduleRuleKind::Input {
                            state: state_name.to_owned(),
                        },
                        consume_key: Some(key),
                        timer_applied: false,
                        sequential_step: None,
                    });
                }
            }
            continue;
        }

        if item.mode == "timer" {
            let interval = Duration::from_secs(item.interval_seconds.max(1) as u64);
            let due =
                last_timer_at.is_none_or(|prev| monotonic_now.saturating_sub(prev) >= interval);
            if due {
                let order = if item.order.is_empty() {
                    "顺序"
                } else {
                    item.order.as_str()
                };
                let picked = switching::pick_scheduled_scheme(
                    &item.scheme,
                    all_names,
                    RANDOM_SCHEME_VALUE,
                    order,
                    timer_schedule_index,
                    &item.selected_schemes,
                    &config.items,
                    &mut random_index,
                );
                if let Some((scheme, sequential_step)) = unwrap_scheduled_scheme(picked) {
                    return Some(ScheduledApplyPlan {
                        scheme,
                        kind: ScheduleRuleKind::Timer,
                        consume_key: None,
                        timer_applied: true,
                        sequential_step,
                    });
                }
            }
            continue;
        }

        if !item.scheme.is_empty() && item.time == current_hhmm {
            let key = format!("{date_prefix}|{}|{}", item.time, item.scheme);
            if key != last_schedule_key {
                let order = if item.order.is_empty() {
                    "顺序"
                } else {
                    item.order.as_str()
                };
                let picked = switching::pick_scheduled_scheme(
                    &item.scheme,
                    all_names,
                    RANDOM_SCHEME_VALUE,
                    order,
                    0,
                    &[],
                    &config.items,
                    &mut random_index,
                );
                return unwrap_scheduled_scheme(picked).map(|(scheme, sequential_step)| {
                    ScheduledApplyPlan {
                        scheme,
                        kind: ScheduleRuleKind::DailyTime {
                            time: item.time.clone(),
                        },
                        consume_key: Some(key),
                        timer_applied: false,
                        sequential_step,
                    }
                });
            }
        }
    }

    let weekday = local_now.weekday().to_monday_zero_offset() as u8;
    let weekday_key = weekday.to_string();
    if let Some(scheme) = config.week_items.get(&weekday_key)
        && !scheme.is_empty()
    {
        let key = format!("{date_prefix}|week|{scheme}");
        if key != last_schedule_key {
            let order = if scheme == RANDOM_SCHEME_VALUE {
                "随机"
            } else {
                "顺序"
            };
            let picked = switching::pick_scheduled_scheme(
                scheme,
                all_names,
                RANDOM_SCHEME_VALUE,
                order,
                0,
                &[],
                &config.items,
                &mut random_index,
            );
            if let Some((resolved, sequential_step)) = unwrap_scheduled_scheme(picked) {
                return Some(ScheduledApplyPlan {
                    scheme: resolved,
                    kind: ScheduleRuleKind::Week { weekday },
                    consume_key: Some(key),
                    timer_applied: false,
                    sequential_step,
                });
            }
        }
    }

    None
}

fn unwrap_scheduled_scheme(picked: ScheduledScheme) -> Option<(String, Option<SequentialStep>)> {
    match picked {
        ScheduledScheme::Empty => None,
        ScheduledScheme::Specific(scheme) | ScheduledScheme::Random(scheme) => Some((scheme, None)),
        ScheduledScheme::Sequential(step) => Some((step.scheme.clone(), Some(step))),
    }
}

/// Serialize a `Map<String, Value>`-friendly helper for tests or diagnostics if needed.
#[allow(dead_code)]
fn _preserve_raw_object(value: &Value) -> Option<&Map<String, Value>> {
    value.as_object()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "mousepointer-sched-{label}-{}-{seq}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self { path: dir }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn write_scheme(library: &Path, name: &str, extra_manifest: Option<&str>) {
        let dir = library.join(name);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("arrow.cur"), b"cur").unwrap();
        let manifest = match extra_manifest {
            Some(extra) => {
                format!(r#"{{"name":"{name}","files":{{"Arrow":"arrow.cur"}},{extra}}}"#)
            }
            None => format!(r#"{{"name":"{name}","files":{{"Arrow":"arrow.cur"}}}}"#),
        };
        fs::write(dir.join("scheme.json"), manifest).unwrap();
    }

    fn test_paths(root: &Path) -> SchedulePaths {
        SchedulePaths::new(
            root.join("schedule.json"),
            root.join("week_schedule.json"),
            root.join("mouse_files").join("schemes"),
        )
    }

    #[test]
    fn missing_and_corrupt_configs_adapt_gracefully() {
        let tmp = TempDir::new("missing_corrupt");
        let paths = test_paths(tmp.path());

        let (empty_cfg, empty_issues) = load_schedule_config(&paths);
        assert!(empty_cfg.is_empty());
        assert!(empty_issues.is_empty());

        fs::write(&paths.schedule_file, b"\xef\xbb\xbf{bad json").unwrap();
        fs::write(&paths.week_schedule_file, b"[]").unwrap();
        let (cfg, issues) = load_schedule_config(&paths);
        assert!(cfg.is_empty());
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].target, ScheduleConfigTarget::DailySchedule);

        // BOM + string interval_seconds + string sequential_index + missing order
        fs::write(
            &paths.schedule_file,
            "\u{feff}[{\"mode\":\"timer\",\"interval_seconds\":\"3600\",\"scheme\":\"顺序\",\"sequential_index\":\"2\"},{\"mode\":\"time\",\"time\":\"09:30\",\"scheme\":\"Morning\"}]",
        )
        .unwrap();
        fs::write(
            &paths.week_schedule_file,
            "\u{feff}{\"0\":\"Monday\",\"1\":null,\"2\":\"\"}",
        )
        .unwrap();
        let (adapted, adapted_issues) = load_schedule_config(&paths);
        assert!(adapted_issues.is_empty());
        assert_eq!(adapted.items.len(), 2);
        assert_eq!(adapted.items[0].interval_seconds, 3600);
        assert_eq!(adapted.items[0].order, "顺序");
        assert_eq!(adapted.items[0].sequential_index, Some(2));
        assert_eq!(adapted.items[1].time, "09:30");
        assert_eq!(
            adapted.week_items.get("0").map(String::as_str),
            Some("Monday")
        );
        assert!(!adapted.week_items.contains_key("1"));
    }

    #[test]
    fn from_app_data_honors_custom_storage_root() {
        let tmp = TempDir::new("app_data");
        let custom_root = tmp.path().join("custom_store");
        fs::write(
            tmp.path().join("settings.json"),
            serde_json::json!({ "storage_root": custom_root }).to_string(),
        )
        .unwrap();
        let paths = SchedulePaths::from_app_data(tmp.path());
        assert_eq!(paths.schedule_file, tmp.path().join("schedule.json"));
        assert_eq!(
            paths.week_schedule_file,
            tmp.path().join("week_schedule.json")
        );
        assert_eq!(paths.scheme_library, custom_root.join("schemes"));
    }

    #[test]
    fn available_scheme_names_filters_invalid_and_orders_with_jiff_timestamps() {
        let tmp = TempDir::new("scheme_order");
        let lib = tmp.path().join("schemes");
        write_scheme(&lib, "Third", Some(r#""order": 30"#));
        write_scheme(
            &lib,
            "First",
            Some(r#""created_at": "2026-01-01T00:00:00Z""#),
        );
        write_scheme(
            &lib,
            "Second",
            Some(r#""saved_at": "2026-06-01T12:00:00+08:00""#),
        );
        // Directory without valid cursor file must be ignored.
        let empty_dir = lib.join("NoFiles");
        fs::create_dir_all(&empty_dir).unwrap();
        fs::write(
            empty_dir.join("scheme.json"),
            r#"{"name":"NoFiles","files":{"Arrow":"missing.cur"}}"#,
        )
        .unwrap();

        let names = available_scheme_names(&lib);
        assert_eq!(names, vec!["Third", "First", "Second"]);
    }

    #[test]
    fn cache_skips_redundant_reads_with_fake_clock() {
        let tmp = TempDir::new("cache_clock");
        let paths = test_paths(tmp.path());
        fs::write(&paths.schedule_file, "[]").unwrap();
        fs::write(&paths.week_schedule_file, "{}").unwrap();

        let clock = FakeClock::from_local_ymd_hms(2026, 7, 7, 9, 0, 0);
        clock.set_monotonic(Duration::from_secs(10));
        let mut cache = ScheduleStateCache::new(&paths.schedule_file, &paths.week_schedule_file)
            .with_min_check_interval(Duration::from_secs(1));

        assert!(cache.load(&clock, false).is_empty());
        assert_eq!(cache.load_count(), 1);

        // Within min_check_interval: skips stat and reload even if file changed.
        fs::write(&paths.schedule_file, r#"[{"mode":"timer"}]"#).unwrap();
        clock.advance(Duration::from_millis(500));
        assert!(cache.load(&clock, false).is_empty());
        assert_eq!(cache.load_count(), 1);

        // Revert back to same length & wait past min_check_interval when unchanged.
        let mut cache_unchanged =
            ScheduleStateCache::new(&paths.schedule_file, &paths.week_schedule_file)
                .with_min_check_interval(Duration::from_secs(1));
        assert_eq!(cache_unchanged.load(&clock, false).items.len(), 1);
        assert_eq!(cache_unchanged.load_count(), 1);
        clock.advance(Duration::from_secs(2));
        assert_eq!(cache_unchanged.load(&clock, false).items.len(), 1);
        assert_eq!(cache_unchanged.load_count(), 1);

        // Modified file after min_check_interval reloads.
        fs::write(
            &paths.schedule_file,
            r#"[{"mode":"timer","interval_seconds":30,"scheme":"A"}]"#,
        )
        .unwrap();
        clock.advance(Duration::from_secs(2));
        assert_eq!(cache_unchanged.load(&clock, false).items[0].scheme, "A");
        assert_eq!(cache_unchanged.load_count(), 2);
    }

    #[test]
    fn timer_runs_two_cycles_and_advances_only_on_interval_with_fake_clock() {
        let tmp = TempDir::new("timer_two_cycles");
        let paths = test_paths(tmp.path());
        write_scheme(&paths.scheme_library, "A", Some(r#""order": 1"#));
        write_scheme(&paths.scheme_library, "B", Some(r#""order": 2"#));
        fs::write(
            &paths.schedule_file,
            serde_json::json!([{
                "mode": "timer",
                "interval_seconds": 10,
                "scheme": "顺序",
                "order": "顺序",
                "selected_schemes": ["A", "B"]
            }])
            .to_string(),
        )
        .unwrap();

        let clock = FakeClock::from_local_ymd_hms(2026, 12, 11, 1, 0, 0);
        let mut runtime = SchedulerRuntime::new(paths);
        let applied: RefCell<Vec<String>> = RefCell::new(Vec::new());

        // First poll at t=0 fires immediately (last_timer_at is None).
        let out1 = runtime.tick(
            &clock,
            None,
            |_| 0,
            |scheme| {
                applied.borrow_mut().push(scheme.to_owned());
                Ok(())
            },
        );
        assert!(matches!(
            out1,
            TickOutcome::Completed(ApplyCompletion::Applied {
                timer_index: 1,
                consumed_key: None,
                ..
            })
        ));
        assert_eq!(*applied.borrow(), vec!["A"]);
        assert_eq!(runtime.last_timer_at(), Some(Duration::ZERO));
        assert_eq!(runtime.timer_schedule_index(), 1);

        // Before 10s elapses, timer stays idle.
        clock.advance(Duration::from_secs(9));
        assert_eq!(
            runtime.tick(&clock, None, |_| 0, |_| Ok(())),
            TickOutcome::Idle
        );
        assert_eq!(runtime.timer_schedule_index(), 1);

        // At t=10s, second cycle fires and picks "B".
        clock.advance(Duration::from_secs(1));
        let out2 = runtime.tick(
            &clock,
            None,
            |_| 0,
            |scheme| {
                applied.borrow_mut().push(scheme.to_owned());
                Ok(())
            },
        );
        assert!(matches!(
            out2,
            TickOutcome::Completed(ApplyCompletion::Applied { timer_index: 2, .. })
        ));
        assert_eq!(*applied.borrow(), vec!["A", "B"]);
        assert_eq!(runtime.last_timer_at(), Some(Duration::from_secs(10)));
        assert_eq!(runtime.timer_schedule_index(), 2);
    }

    #[test]
    fn failed_apply_preserves_key_timer_index_and_sequential_index_until_retry_succeeds() {
        let tmp = TempDir::new("retry_preserves_state");
        let paths = test_paths(tmp.path());
        write_scheme(&paths.scheme_library, "A", Some(r#""order": 1"#));
        write_scheme(&paths.scheme_library, "B", Some(r#""order": 2"#));
        write_scheme(&paths.scheme_library, "C", Some(r#""order": 3"#));
        fs::write(
            &paths.schedule_file,
            serde_json::json!([
                {
                    "mode": "timer",
                    "interval_seconds": 30,
                    "scheme": "顺序",
                    "sequential_index": 0,
                    "custom_note": "keep-me"
                },
                {
                    "mode": "input",
                    "zh_scheme": "A",
                    "en_scheme": "B"
                }
            ])
            .to_string(),
        )
        .unwrap();

        let clock = FakeClock::from_local_ymd_hms(2026, 12, 11, 2, 0, 0);
        clock.set_monotonic(Duration::from_secs(100));
        let mut runtime = SchedulerRuntime::new(paths.clone());

        // Plan first timer step (should select "B", next_index = 1), then fail apply.
        let PollOutcome::Apply(plan) = runtime.poll_due_apply(&clock, None, |_| 0) else {
            panic!("expected due timer plan");
        };
        assert_eq!(plan.scheme, "B");
        assert!(runtime.apply_running());

        // While apply is in flight, concurrent poll is deferred.
        assert_eq!(
            runtime.poll_due_apply(&clock, None, |_| 0),
            PollOutcome::Deferred(DeferReason::ApplyRunning)
        );

        let failed = runtime.finish_apply(&clock, plan, Err("bad file".to_owned()));
        assert_eq!(
            failed,
            ApplyCompletion::Failed {
                scheme: "B".to_owned(),
                error: "bad file".to_owned(),
                retry_at: Duration::from_secs(105),
            }
        );
        assert!(!runtime.apply_running());
        assert_eq!(runtime.last_schedule_key(), "");
        assert_eq!(runtime.timer_schedule_index(), 0);
        assert_eq!(runtime.last_timer_at(), None);

        // Disk sequential_index must remain untouched (0) and custom fields preserved.
        let disk_before: Value =
            serde_json::from_slice(&fs::read(&paths.schedule_file).unwrap()).unwrap();
        assert_eq!(disk_before[0]["sequential_index"], 0);
        assert_eq!(disk_before[0]["custom_note"], "keep-me");

        // During 5s backoff, polls are deferred.
        clock.advance(Duration::from_secs(4));
        assert_eq!(
            runtime.tick(&clock, None, |_| 0, |_| Ok(())),
            TickOutcome::Deferred(DeferReason::RetryBackoff {
                retry_at: Duration::from_secs(105)
            })
        );

        // At t=105s, retry executes the exact same step ("B") and persists sequential_index=1.
        clock.advance(Duration::from_secs(1));
        let succeeded = runtime.tick(
            &clock,
            None,
            |_| 0,
            |scheme| {
                assert_eq!(scheme, "B");
                Ok(())
            },
        );
        assert_eq!(
            succeeded,
            TickOutcome::Completed(ApplyCompletion::Applied {
                scheme: "B".to_owned(),
                consumed_key: None,
                timer_index: 1,
                persisted_sequential_index: Some(1),
                persist_error: None,
            })
        );
        assert_eq!(runtime.timer_schedule_index(), 1);
        assert_eq!(runtime.last_timer_at(), Some(Duration::from_secs(105)));
        assert_eq!(runtime.retry_at(), None);

        let disk_after: Value =
            serde_json::from_slice(&fs::read(&paths.schedule_file).unwrap()).unwrap();
        assert_eq!(disk_after[0]["sequential_index"], 1);
        assert_eq!(disk_after[0]["custom_note"], "keep-me");
        assert_eq!(disk_after[1]["zh_scheme"], "A");

        // Next interval at t=135s advances from persisted index 1 -> 2 ("C").
        clock.advance(Duration::from_secs(30));
        let next = runtime.tick(
            &clock,
            None,
            |_| 0,
            |scheme| {
                assert_eq!(scheme, "C");
                Ok(())
            },
        );
        assert!(matches!(
            next,
            TickOutcome::Completed(ApplyCompletion::Applied {
                persisted_sequential_index: Some(2),
                timer_index: 2,
                ..
            })
        ));
    }

    #[test]
    fn manual_task_defers_automatic_apply() {
        let tmp = TempDir::new("manual_defer");
        let paths = test_paths(tmp.path());
        write_scheme(&paths.scheme_library, "A", None);
        fs::write(
            &paths.schedule_file,
            r#"[{"mode":"timer","interval_seconds":1,"scheme":"A"}]"#,
        )
        .unwrap();

        let clock = FakeClock::from_local_ymd_hms(2026, 12, 11, 3, 0, 0);
        let mut runtime = SchedulerRuntime::new(paths);
        runtime.set_manual_task_running(true);

        let mut called = false;
        let out = runtime.tick(
            &clock,
            None,
            |_| 0,
            |_| {
                called = true;
                Ok(())
            },
        );
        assert_eq!(out, TickOutcome::Deferred(DeferReason::ManualTaskRunning));
        assert!(!called);

        runtime.set_manual_task_running(false);
        let out2 = runtime.tick(
            &clock,
            None,
            |_| 0,
            |_| {
                called = true;
                Ok(())
            },
        );
        assert!(matches!(
            out2,
            TickOutcome::Completed(ApplyCompletion::Applied { .. })
        ));
        assert!(called);
    }

    #[test]
    fn daily_time_consumes_key_only_after_success_and_retriggers_next_day() {
        let tmp = TempDir::new("daily_time");
        let paths = test_paths(tmp.path());
        write_scheme(&paths.scheme_library, "Morning", None);
        write_scheme(&paths.scheme_library, "Evening", None);
        fs::write(
            &paths.schedule_file,
            serde_json::json!([
                {"mode": "light", "time": "08:30", "scheme": "Morning"},
                {"mode": "dark", "time": "20:00", "scheme": "Evening"}
            ])
            .to_string(),
        )
        .unwrap();

        let clock = FakeClock::from_local_ymd_hms(2026, 12, 11, 8, 29, 0);
        let mut runtime = SchedulerRuntime::new(paths);

        // Before 08:30 -> idle.
        assert_eq!(
            runtime.tick(&clock, None, |_| 0, |_| Ok(())),
            TickOutcome::Idle
        );

        // At 08:30, first attempt fails -> key NOT consumed.
        clock.advance(Duration::from_secs(60));
        let fail = runtime.tick(&clock, None, |_| 0, |_| Err("registry busy".to_owned()));
        assert!(matches!(
            fail,
            TickOutcome::Completed(ApplyCompletion::Failed { .. })
        ));
        assert_eq!(runtime.last_schedule_key(), "");

        // After 5s backoff (still 08:30:05), retries and succeeds -> consumes today's key.
        clock.advance(Duration::from_secs(5));
        let ok = runtime.tick(
            &clock,
            None,
            |_| 0,
            |scheme| {
                assert_eq!(scheme, "Morning");
                Ok(())
            },
        );
        assert_eq!(
            ok,
            TickOutcome::Completed(ApplyCompletion::Applied {
                scheme: "Morning".to_owned(),
                consumed_key: Some("2026-12-11|08:30|Morning".to_owned()),
                timer_index: 0,
                persisted_sequential_index: None,
                persist_error: None,
            })
        );
        assert_eq!(runtime.last_schedule_key(), "2026-12-11|08:30|Morning");

        // Same minute again -> deduplicated.
        clock.advance(Duration::from_secs(10));
        assert_eq!(
            runtime.tick(&clock, None, |_| 0, |_| Ok(())),
            TickOutcome::Idle
        );

        // Next day 08:30 -> new date key triggers again.
        clock.advance(Duration::from_secs(86_400 - 15));
        let next_day = runtime.tick(
            &clock,
            None,
            |_| 0,
            |scheme| {
                assert_eq!(scheme, "Morning");
                Ok(())
            },
        );
        assert_eq!(
            next_day,
            TickOutcome::Completed(ApplyCompletion::Applied {
                scheme: "Morning".to_owned(),
                consumed_key: Some("2026-12-12|08:30|Morning".to_owned()),
                timer_index: 0,
                persisted_sequential_index: None,
                persist_error: None,
            })
        );
    }

    #[test]
    fn weekly_schedule_uses_iso_weekday_consumes_on_success_and_supports_random() {
        let tmp = TempDir::new("weekly");
        let paths = test_paths(tmp.path());
        write_scheme(&paths.scheme_library, "MonScheme", Some(r#""order": 1"#));
        write_scheme(&paths.scheme_library, "TueScheme", Some(r#""order": 2"#));
        // 2026-07-06 is Monday (weekday 0), 2026-07-07 is Tuesday (weekday 1).
        fs::write(
            &paths.week_schedule_file,
            serde_json::json!({
                "0": "MonScheme",
                "1": RANDOM_SCHEME_VALUE
            })
            .to_string(),
        )
        .unwrap();

        let clock = FakeClock::from_local_ymd_hms(2026, 7, 6, 9, 0, 0);
        let mut runtime = SchedulerRuntime::new(paths);

        // Monday fail -> does not consume key.
        let fail = runtime.tick(&clock, None, |_| 0, |_| Err("denied".to_owned()));
        assert!(matches!(
            fail,
            TickOutcome::Completed(ApplyCompletion::Failed { .. })
        ));
        assert_eq!(runtime.last_schedule_key(), "");

        // Retry after backoff succeeds -> consumes Monday key.
        clock.advance(Duration::from_secs(5));
        let mon_ok = runtime.tick(
            &clock,
            None,
            |_| 0,
            |scheme| {
                assert_eq!(scheme, "MonScheme");
                Ok(())
            },
        );
        assert_eq!(
            mon_ok,
            TickOutcome::Completed(ApplyCompletion::Applied {
                scheme: "MonScheme".to_owned(),
                consumed_key: Some("2026-07-06|week|MonScheme".to_owned()),
                timer_index: 0,
                persisted_sequential_index: None,
                persist_error: None,
            })
        );

        // Next poll same day -> idle.
        clock.advance(Duration::from_secs(60));
        assert_eq!(
            runtime.tick(&clock, None, |_| 0, |_| Ok(())),
            TickOutcome::Idle
        );

        // Tuesday -> picks random scheme (index 1 -> "TueScheme") and consumes Tuesday key.
        clock.advance(Duration::from_secs(86_400));
        let tue_ok = runtime.tick(
            &clock,
            None,
            |_| 1,
            |scheme| {
                assert_eq!(scheme, "TueScheme");
                Ok(())
            },
        );
        assert_eq!(
            tue_ok,
            TickOutcome::Completed(ApplyCompletion::Applied {
                scheme: "TueScheme".to_owned(),
                consumed_key: Some("2026-07-07|week|__random__".to_owned()),
                timer_index: 0,
                persisted_sequential_index: None,
                persist_error: None,
            })
        );
    }

    #[test]
    fn next_switch_text_and_poll_profile_adapt_config() {
        let tmp = TempDir::new("next_switch_text");
        let paths = test_paths(tmp.path());
        fs::write(
            &paths.schedule_file,
            serde_json::json!([
                {"mode": "timer", "interval_seconds": "3600", "scheme": "Timer"},
                {"mode": "time", "time": "09:30", "scheme": "Morning"}
            ])
            .to_string(),
        )
        .unwrap();
        fs::write(
            &paths.week_schedule_file,
            serde_json::json!({"1": "Tuesday"}).to_string(),
        )
        .unwrap();

        let clock = FakeClock::from_local_ymd_hms(2026, 7, 7, 9, 0, 0);
        let mut runtime = SchedulerRuntime::new(paths);
        assert_eq!(
            runtime.next_switch_text(&clock, true),
            "07-07 09:30 Morning"
        );
        let cfg = runtime.refresh_config(&clock);
        assert_eq!(
            cfg.recommended_poll_interval(PollProfile::TrayOrGui),
            Duration::from_millis(1_000)
        );
        assert_eq!(
            cfg.recommended_poll_interval(PollProfile::Background),
            Duration::from_millis(250)
        );
    }
}
