//! 旧版调度配置（`schedule.json` / `week_schedule.json`）的无损读写与编辑模块。
//!
//! 面向 Rust 桌面 UI，对齐旧版 Python（`ui_pages/switch_page.py`、`ui_pages/time_pages.py`、
//! `ui_pages/week_page.py`、`cursor_core/switching.py`）与 [`crate::scheduler_runtime`] 的配置格式：
//! - 间隔切换（`mode = "timer"`）：顺序（`"顺序"`）/ 随机（`"随机"` + `"__random__"`）、
//!   间隔秒数、方案子集 `selected_schemes` 与 `sequential_index` 保留；
//! - 每日按 `HH:MM` 切换（`mode = "time" | "light" | "dark"` 或自定义非保留模式）；
//! - 星期 `0..=6` 切换（`week_schedule.json`，`"0"`=星期一 .. `"6"`=星期日）；
//! - 输入状态切换（`mode = "input"`）：`zh_scheme`、`en_scheme`、`upper_scheme`；
//! - 任意规则的单条编辑与单条删除，保留条目内及文件内的未知 JSON 字段；
//! - 复用 [`crate::scheduler_runtime::SchedulePaths`]、[`crate::cursor_apply::OsFileLock`]、
//!   `tempfile` 同目录原子写入与 `jiff` 时间/星期校验。
//!
//! # 安全边界
//!
//! - 本模块不会主动读取或写入宿主真实用户配置目录；所有 I/O 均严格限定在调用方显式传入的
//!   [`SchedulePaths`] 中。
//! - 接入主库时只需在 `rust/src/lib.rs` 中声明 `pub mod schedule_editor;`。

use crate::cursor_apply::{ApplyLockProvider, OsFileLock};
use crate::scheduler_runtime::SchedulePaths;
use crate::switching::RANDOM_SCHEME_VALUE;
use serde_json::{Map, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt, fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

/// 间隔切换模式标识。
pub const MODE_TIMER: &str = "timer";
/// 输入状态切换模式标识。
pub const MODE_INPUT: &str = "input";
/// 通用每日定时模式标识。
pub const MODE_TIME: &str = "time";
/// 旧版日间定时模式标识。
pub const MODE_LIGHT: &str = "light";
/// 旧版夜间定时模式标识。
pub const MODE_DARK: &str = "dark";

/// 顺序轮换标识（与旧版 JSON 一致）。
pub const ORDER_SEQUENTIAL: &str = "顺序";
/// 随机轮换标识（与旧版 JSON 一致）。
pub const ORDER_RANDOM: &str = "随机";

/// 默认调度配置文件锁等待超时。
pub const DEFAULT_LOCK_TIMEOUT: Duration = Duration::from_secs(5);

pub(crate) const SCHEDULE_LOCK_FILE_NAME: &str = "schedule.lock";

/// 调度配置编辑与落盘错误。
#[derive(Debug)]
pub enum ScheduleEditError {
    InvalidTime(String),
    InvalidInterval(u64),
    InvalidWeekday(u8),
    InvalidWeekdayKey(String),
    InvalidScheme(String),
    InvalidMode(String),
    InvalidInputState(String),
    IndexOutOfBounds {
        index: usize,
        len: usize,
    },
    RuleKindMismatch {
        index: usize,
        expected: &'static str,
        actual: &'static str,
    },
    InvalidJson {
        path: PathBuf,
        message: String,
    },
    InvalidRootType {
        path: PathBuf,
        expected: &'static str,
    },
    LockTimeout {
        path: PathBuf,
        source: io::Error,
    },
    Io(io::Error),
}

impl fmt::Display for ScheduleEditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidTime(raw) => {
                write!(f, "无效时间格式（需要 24 小时制 HH:MM）：{raw:?}")
            }
            Self::InvalidInterval(seconds) => {
                write!(
                    f,
                    "无效间隔秒数（必须为正整数且不超过 i64::MAX）：{seconds}"
                )
            }
            Self::InvalidWeekday(day) => {
                write!(f, "无效星期索引（仅支持 0..=6）：{day}")
            }
            Self::InvalidWeekdayKey(key) => {
                write!(f, "无效星期键（仅支持 \"0\"..=\"6\"）：{key:?}")
            }
            Self::InvalidScheme(reason) => write!(f, "无效方案配置：{reason}"),
            Self::InvalidMode(mode) => write!(f, "无效每日定时模式：{mode:?}"),
            Self::InvalidInputState(raw) => {
                write!(f, "无效输入状态（仅支持 zh / en / upper）：{raw:?}")
            }
            Self::IndexOutOfBounds { index, len } => {
                write!(f, "调度规则索引越界：index={index}, len={len}")
            }
            Self::RuleKindMismatch {
                index,
                expected,
                actual,
            } => write!(
                f,
                "调度规则类型不匹配（index={index}）：期望 {expected}，实际为 {actual}"
            ),
            Self::InvalidJson { path, message } => {
                write!(f, "解析配置文件失败（{}）：{message}", path.display())
            }
            Self::InvalidRootType { path, expected } => {
                write!(
                    f,
                    "配置文件根节点类型无效（{}）：期望 {expected}",
                    path.display()
                )
            }
            Self::LockTimeout { path, source } => {
                write!(f, "获取调度配置锁超时（{}）：{source}", path.display())
            }
            Self::Io(err) => write!(f, "读写调度配置失败：{err}"),
        }
    }
}

impl std::error::Error for ScheduleEditError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::LockTimeout { source, .. } => Some(source),
            Self::Io(err) => Some(err),
            _ => None,
        }
    }
}

impl From<io::Error> for ScheduleEditError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

/// 间隔切换的轮换顺序。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TimerOrder {
    Sequential,
    Random,
}

impl TimerOrder {
    /// 持久化到 `order` 字段的旧版字符串。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Sequential => ORDER_SEQUENTIAL,
            Self::Random => ORDER_RANDOM,
        }
    }

    /// 持久化到 `scheme` 字段的旧版字符串（`"顺序"` 或 `"__random__"`）。
    pub const fn scheme_value(self) -> &'static str {
        match self {
            Self::Sequential => ORDER_SEQUENTIAL,
            Self::Random => RANDOM_SCHEME_VALUE,
        }
    }

    /// 解析旧版中文或英文轮换顺序标识。
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed == ORDER_SEQUENTIAL || trimmed.eq_ignore_ascii_case("sequential") {
            Some(Self::Sequential)
        } else if trimmed == ORDER_RANDOM
            || trimmed == RANDOM_SCHEME_VALUE
            || trimmed.eq_ignore_ascii_case("random")
        {
            Some(Self::Random)
        } else {
            None
        }
    }
}

/// UI 展示/编辑间隔时长使用的单位。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IntervalUnit {
    Seconds,
    Minutes,
}

impl IntervalUnit {
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Seconds => "秒",
            Self::Minutes => "分钟",
        }
    }

    /// 将 `(value, unit)` 转换为非零秒数。
    pub fn to_seconds(self, value: u64) -> Result<u64, ScheduleEditError> {
        let multiplier = match self {
            Self::Seconds => 1_u64,
            Self::Minutes => 60_u64,
        };
        let seconds = value
            .checked_mul(multiplier)
            .ok_or(ScheduleEditError::InvalidInterval(u64::MAX))?;
        validate_interval_seconds(seconds)?;
        Ok(seconds)
    }
}

/// 定时（`HH:MM`）和星期（`0..=6`）规则允许的目标方案。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SchemeTarget {
    Named(String),
    Random,
}

impl SchemeTarget {
    pub fn named(name: impl Into<String>) -> Self {
        Self::Named(name.into())
    }

    /// 从旧版 JSON 字符串解析目标方案；空字符串返回 `None`。
    pub fn from_legacy_str(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            None
        } else if trimmed == RANDOM_SCHEME_VALUE {
            Some(Self::Random)
        } else {
            Some(Self::Named(trimmed.to_owned()))
        }
    }

    pub fn as_str(&self) -> &str {
        match self {
            Self::Named(name) => name.as_str(),
            Self::Random => RANDOM_SCHEME_VALUE,
        }
    }

    /// 校验并归一化方案目标（去除首尾空白，禁止空名称）。
    pub fn validate(&self) -> Result<Self, ScheduleEditError> {
        match self {
            Self::Random => Ok(Self::Random),
            Self::Named(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    return Err(ScheduleEditError::InvalidScheme(
                        "方案名称不能为空".to_owned(),
                    ));
                }
                if trimmed == RANDOM_SCHEME_VALUE {
                    Ok(Self::Random)
                } else {
                    Ok(Self::Named(trimmed.to_owned()))
                }
            }
        }
    }
}

/// 星期槽位（ISO `0..=6`：`0` = 星期一，...，`6` = 星期日）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum Weekday {
    Monday = 0,
    Tuesday = 1,
    Wednesday = 2,
    Thursday = 3,
    Friday = 4,
    Saturday = 5,
    Sunday = 6,
}

impl Weekday {
    pub const ALL: [Self; 7] = [
        Self::Monday,
        Self::Tuesday,
        Self::Wednesday,
        Self::Thursday,
        Self::Friday,
        Self::Saturday,
        Self::Sunday,
    ];

    pub const fn index(self) -> u8 {
        self as u8
    }

    pub const fn key(self) -> &'static str {
        match self {
            Self::Monday => "0",
            Self::Tuesday => "1",
            Self::Wednesday => "2",
            Self::Thursday => "3",
            Self::Friday => "4",
            Self::Saturday => "5",
            Self::Sunday => "6",
        }
    }

    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Monday => "星期一",
            Self::Tuesday => "星期二",
            Self::Wednesday => "星期三",
            Self::Thursday => "星期四",
            Self::Friday => "星期五",
            Self::Saturday => "星期六",
            Self::Sunday => "星期日",
        }
    }

    pub fn from_index(day: u8) -> Result<Self, ScheduleEditError> {
        match day {
            0 => Ok(Self::Monday),
            1 => Ok(Self::Tuesday),
            2 => Ok(Self::Wednesday),
            3 => Ok(Self::Thursday),
            4 => Ok(Self::Friday),
            5 => Ok(Self::Saturday),
            6 => Ok(Self::Sunday),
            other => Err(ScheduleEditError::InvalidWeekday(other)),
        }
    }

    pub fn from_key(key: &str) -> Result<Self, ScheduleEditError> {
        match key {
            "0" => Ok(Self::Monday),
            "1" => Ok(Self::Tuesday),
            "2" => Ok(Self::Wednesday),
            "3" => Ok(Self::Thursday),
            "4" => Ok(Self::Friday),
            "5" => Ok(Self::Saturday),
            "6" => Ok(Self::Sunday),
            other => Err(ScheduleEditError::InvalidWeekdayKey(other.to_owned())),
        }
    }

    pub const fn to_jiff(self) -> jiff::civil::Weekday {
        match self {
            Self::Monday => jiff::civil::Weekday::Monday,
            Self::Tuesday => jiff::civil::Weekday::Tuesday,
            Self::Wednesday => jiff::civil::Weekday::Wednesday,
            Self::Thursday => jiff::civil::Weekday::Thursday,
            Self::Friday => jiff::civil::Weekday::Friday,
            Self::Saturday => jiff::civil::Weekday::Saturday,
            Self::Sunday => jiff::civil::Weekday::Sunday,
        }
    }

    pub fn from_jiff(weekday: jiff::civil::Weekday) -> Self {
        Self::from_index(weekday.to_monday_zero_offset() as u8)
            .expect("jiff weekday monday-zero offset is always within 0..=6")
    }
}

/// 输入状态切换键（`zh` / `en` / `upper`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum InputStateKind {
    Zh,
    En,
    Upper,
}

impl InputStateKind {
    pub const ALL: [Self; 3] = [Self::Zh, Self::En, Self::Upper];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Zh => "zh",
            Self::En => "en",
            Self::Upper => "upper",
        }
    }

    pub const fn json_key(self) -> &'static str {
        match self {
            Self::Zh => "zh_scheme",
            Self::En => "en_scheme",
            Self::Upper => "upper_scheme",
        }
    }

    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Zh => "中文输入",
            Self::En => "英文输入",
            Self::Upper => "大写锁定",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, ScheduleEditError> {
        let trimmed = raw.trim();
        if trimmed.eq_ignore_ascii_case("zh") {
            Ok(Self::Zh)
        } else if trimmed.eq_ignore_ascii_case("en") {
            Ok(Self::En)
        } else if trimmed.eq_ignore_ascii_case("upper") {
            Ok(Self::Upper)
        } else {
            Err(ScheduleEditError::InvalidInputState(raw.to_owned()))
        }
    }
}

/// 严格校验 24 小时制 `HH:MM`（两位小时 `00..=23` + `:` + 两位分钟 `00..=59`），
/// 并返回 `jiff::civil::Time`。
pub fn parse_hhmm(raw: &str) -> Result<jiff::civil::Time, ScheduleEditError> {
    let trimmed = raw.trim();
    let bytes = trimmed.as_bytes();
    if bytes.len() != 5
        || bytes[2] != b':'
        || !bytes[0].is_ascii_digit()
        || !bytes[1].is_ascii_digit()
        || !bytes[3].is_ascii_digit()
        || !bytes[4].is_ascii_digit()
    {
        return Err(ScheduleEditError::InvalidTime(raw.to_owned()));
    }
    let hour = ((bytes[0] - b'0') * 10 + (bytes[1] - b'0')) as i8;
    let minute = ((bytes[3] - b'0') * 10 + (bytes[4] - b'0')) as i8;
    jiff::civil::Time::new(hour, minute, 0, 0)
        .map_err(|_| ScheduleEditError::InvalidTime(raw.to_owned()))
}

/// 将 `jiff::civil::Time` 格式化为旧版调度所用的 `HH:MM`。
pub fn format_hhmm(time: jiff::civil::Time) -> String {
    format!("{:02}:{:02}", time.hour(), time.minute())
}

/// 间隔切换规则（`mode = "timer"`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimerRule {
    pub interval_seconds: u64,
    pub order: TimerOrder,
    /// 参与轮换的方案列表；为空表示轮换方案库中的全部方案（写入时省略 `selected_schemes`
    /// 以同时兼容旧版 Python `SwitchPage` 与 Rust `scheduler_runtime`）。
    pub selected_schemes: Vec<String>,
    /// 可选的顺序轮换索引；为 `None` 时更新既有 timer 条目会保留原有的 `sequential_index`。
    pub sequential_index: Option<usize>,
}

impl TimerRule {
    pub fn new(interval_seconds: u64, order: TimerOrder, selected_schemes: Vec<String>) -> Self {
        Self {
            interval_seconds,
            order,
            selected_schemes,
            sequential_index: None,
        }
    }

    pub fn from_unit(
        value: u64,
        unit: IntervalUnit,
        order: TimerOrder,
        selected_schemes: Vec<String>,
    ) -> Result<Self, ScheduleEditError> {
        Ok(Self::new(unit.to_seconds(value)?, order, selected_schemes))
    }

    pub fn with_sequential_index(mut self, index: Option<usize>) -> Self {
        self.sequential_index = index;
        self
    }

    /// 拆分为 UI 展示用的 `(数值, 单位)`，与旧版 `SwitchPage` 一致。
    pub fn display_interval(&self) -> (u64, IntervalUnit) {
        if self.interval_seconds >= 60 && self.interval_seconds % 60 == 0 {
            (self.interval_seconds / 60, IntervalUnit::Minutes)
        } else {
            (self.interval_seconds, IntervalUnit::Seconds)
        }
    }

    pub fn validate(&self) -> Result<Self, ScheduleEditError> {
        validate_interval_seconds(self.interval_seconds)?;
        let mut seen = BTreeSet::new();
        let mut cleaned = Vec::with_capacity(self.selected_schemes.len());
        for raw in &self.selected_schemes {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return Err(ScheduleEditError::InvalidScheme(
                    "间隔切换的方案列表中包含空名称".to_owned(),
                ));
            }
            if trimmed == RANDOM_SCHEME_VALUE {
                return Err(ScheduleEditError::InvalidScheme(
                    "间隔切换的方案列表中不能包含 __random__，请改用 TimerOrder::Random".to_owned(),
                ));
            }
            if seen.insert(trimmed.to_owned()) {
                cleaned.push(trimmed.to_owned());
            }
        }
        Ok(Self {
            interval_seconds: self.interval_seconds,
            order: self.order,
            selected_schemes: cleaned,
            sequential_index: self.sequential_index,
        })
    }
}

/// 每日定时规则（按 `HH:MM` 触发）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DailyTimeRule {
    /// 写入 `mode` 字段的值（例如 `"time"`、`"light"`、`"dark"`），不可为 `"timer"` 或 `"input"`。
    pub mode: String,
    /// 规范 `HH:MM`（`00:00`..=`23:59`）。
    pub time: String,
    /// 目标方案或随机方案（`"__random__"`）。
    pub scheme: SchemeTarget,
}

impl DailyTimeRule {
    pub fn new(mode: impl Into<String>, time: impl Into<String>, scheme: SchemeTarget) -> Self {
        Self {
            mode: mode.into(),
            time: time.into(),
            scheme,
        }
    }

    pub fn at_time(time: impl Into<String>, scheme: SchemeTarget) -> Self {
        Self::new(MODE_TIME, time, scheme)
    }

    pub fn from_civil_time(
        mode: impl Into<String>,
        time: jiff::civil::Time,
        scheme: SchemeTarget,
    ) -> Self {
        Self::new(mode, format_hhmm(time), scheme)
    }

    pub fn parsed_time(&self) -> Result<jiff::civil::Time, ScheduleEditError> {
        parse_hhmm(&self.time)
    }

    pub fn validate(&self) -> Result<Self, ScheduleEditError> {
        let mode = validate_daily_mode(&self.mode)?;
        let parsed = parse_hhmm(&self.time)?;
        let scheme = self.scheme.validate()?;
        Ok(Self {
            mode,
            time: format_hhmm(parsed),
            scheme,
        })
    }
}

/// 输入状态切换规则（`mode = "input"`，`zh` / `en` / `upper`）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InputRule {
    pub zh: Option<String>,
    pub en: Option<String>,
    pub upper: Option<String>,
}

impl InputRule {
    pub fn is_empty(&self) -> bool {
        self.zh.is_none() && self.en.is_none() && self.upper.is_none()
    }

    pub fn get(&self, state: InputStateKind) -> Option<&str> {
        match state {
            InputStateKind::Zh => self.zh.as_deref(),
            InputStateKind::En => self.en.as_deref(),
            InputStateKind::Upper => self.upper.as_deref(),
        }
    }

    pub fn set(&mut self, state: InputStateKind, scheme: Option<String>) {
        match state {
            InputStateKind::Zh => self.zh = scheme,
            InputStateKind::En => self.en = scheme,
            InputStateKind::Upper => self.upper = scheme,
        }
    }

    pub fn validate(&self) -> Result<Self, ScheduleEditError> {
        Ok(Self {
            zh: validate_optional_input_scheme(InputStateKind::Zh, self.zh.as_deref())?,
            en: validate_optional_input_scheme(InputStateKind::En, self.en.as_deref())?,
            upper: validate_optional_input_scheme(InputStateKind::Upper, self.upper.as_deref())?,
        })
    }
}

/// 读取 `schedule.json` 时解析出的规则视图。
#[derive(Debug, Clone, PartialEq)]
pub enum ScheduleRule {
    Timer(TimerRule),
    DailyTime(DailyTimeRule),
    Input(InputRule),
    Unknown(Value),
}

impl ScheduleRule {
    pub const fn kind_name(&self) -> &'static str {
        match self {
            Self::Timer(_) => "timer",
            Self::DailyTime(_) => "daily_time",
            Self::Input(_) => "input",
            Self::Unknown(_) => "unknown",
        }
    }
}

/// 可写入/编辑的规则变体。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditableScheduleRule {
    Timer(TimerRule),
    DailyTime(DailyTimeRule),
    Input(InputRule),
}

impl From<TimerRule> for EditableScheduleRule {
    fn from(rule: TimerRule) -> Self {
        Self::Timer(rule)
    }
}

impl From<DailyTimeRule> for EditableScheduleRule {
    fn from(rule: DailyTimeRule) -> Self {
        Self::DailyTime(rule)
    }
}

impl From<InputRule> for EditableScheduleRule {
    fn from(rule: InputRule) -> Self {
        Self::Input(rule)
    }
}

/// `schedule.json` 中的单条记录快照（含数组索引、已解析规则与未知字段）。
#[derive(Debug, Clone, PartialEq)]
pub struct ScheduleRecord {
    pub index: usize,
    pub rule: ScheduleRule,
    pub unknown_fields: Map<String, Value>,
}

/// 无损内存调度文档：保留 `schedule.json` 与 `week_schedule.json` 的原始 JSON 树与未知字段。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ScheduleDocument {
    schedule_entries: Vec<Value>,
    week_object: Map<String, Value>,
    schedule_dirty: bool,
    week_dirty: bool,
}

impl ScheduleDocument {
    pub fn new() -> Self {
        Self::default()
    }

    /// 从 [`SchedulePaths`] 加载文档；文件不存在时视为空配置，JSON 损坏或根节点类型错误时返回错误。
    pub fn load_from_paths(paths: &SchedulePaths) -> Result<Self, ScheduleEditError> {
        let schedule_entries = read_schedule_array(&paths.schedule_file)?;
        let week_object = read_week_object(&paths.week_schedule_file)?;
        Ok(Self {
            schedule_entries,
            week_object,
            schedule_dirty: false,
            week_dirty: false,
        })
    }

    /// 仅将发生修改的文件以同目录原子方式写入 [`SchedulePaths`]。
    pub fn save_to_paths(&mut self, paths: &SchedulePaths) -> Result<(), ScheduleEditError> {
        if self.schedule_dirty {
            let value = Value::Array(self.schedule_entries.clone());
            write_json_atomic(&paths.schedule_file, &value)?;
            self.schedule_dirty = false;
        }
        if self.week_dirty {
            let value = Value::Object(self.week_object.clone());
            write_json_atomic(&paths.week_schedule_file, &value)?;
            self.week_dirty = false;
        }
        Ok(())
    }

    /// 强制以同目录原子方式同时写出两个配置文件。
    pub fn save_all_to_paths(&mut self, paths: &SchedulePaths) -> Result<(), ScheduleEditError> {
        let schedule_value = Value::Array(self.schedule_entries.clone());
        write_json_atomic(&paths.schedule_file, &schedule_value)?;
        let week_value = Value::Object(self.week_object.clone());
        write_json_atomic(&paths.week_schedule_file, &week_value)?;
        self.schedule_dirty = false;
        self.week_dirty = false;
        Ok(())
    }

    pub fn is_schedule_dirty(&self) -> bool {
        self.schedule_dirty
    }

    pub fn is_week_dirty(&self) -> bool {
        self.week_dirty
    }

    /// 返回 `schedule.json` 的原始 JSON 条目切片。
    pub fn raw_schedule_entries(&self) -> &[Value] {
        &self.schedule_entries
    }

    /// 返回 `week_schedule.json` 的原始 JSON 对象映射。
    pub fn raw_week_object(&self) -> &Map<String, Value> {
        &self.week_object
    }

    /// 返回 `schedule.json` 中全部条目的结构化视图（含索引与未知字段）。
    pub fn entries(&self) -> Vec<ScheduleRecord> {
        self.schedule_entries
            .iter()
            .enumerate()
            .map(|(index, raw)| parse_schedule_record(index, raw))
            .collect()
    }

    /// 获取首条间隔切换规则（若存在）。
    pub fn timer_rule(&self) -> Option<(usize, TimerRule)> {
        self.entries()
            .into_iter()
            .find_map(|record| match record.rule {
                ScheduleRule::Timer(rule) => Some((record.index, rule)),
                _ => None,
            })
    }

    /// 获取所有每日 `HH:MM` 规则及其在 `schedule.json` 中的索引。
    pub fn daily_time_rules(&self) -> Vec<(usize, DailyTimeRule)> {
        self.entries()
            .into_iter()
            .filter_map(|record| match record.rule {
                ScheduleRule::DailyTime(rule) => Some((record.index, rule)),
                _ => None,
            })
            .collect()
    }

    /// 获取首条输入状态规则（若存在）。
    pub fn input_rule(&self) -> Option<(usize, InputRule)> {
        self.entries()
            .into_iter()
            .find_map(|record| match record.rule {
                ScheduleRule::Input(rule) => Some((record.index, rule)),
                _ => None,
            })
    }

    /// 获取当前已配置的星期 `0..=6` 映射（忽略未知非 `0..=6` 键）。
    pub fn week_rules(&self) -> BTreeMap<Weekday, SchemeTarget> {
        let mut rules = BTreeMap::new();
        for day in Weekday::ALL {
            if let Some(raw) = self.week_object.get(day.key()).and_then(Value::as_str)
                && let Some(target) = SchemeTarget::from_legacy_str(raw)
            {
                rules.insert(day, target);
            }
        }
        rules
    }

    /// 获取 `week_schedule.json` 中的所有未知字段（非 `"0"`..=`"6"` 的键）。
    pub fn week_unknown_fields(&self) -> Map<String, Value> {
        self.week_object
            .iter()
            .filter(|(k, _)| Weekday::from_key(k).is_err())
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    }

    // -----------------------------------------------------------------------
    // 间隔切换（顺序 / 随机）
    // -----------------------------------------------------------------------

    /// 新增或原地更新首条 `mode = "timer"` 规则；原地更新时保留未知字段以及未显式覆盖的 `sequential_index`。
    pub fn upsert_timer(&mut self, rule: TimerRule) -> Result<usize, ScheduleEditError> {
        let valid = rule.validate()?;
        if let Some(index) = self.find_first_mode_index(MODE_TIMER) {
            let obj = ensure_object_mut(&mut self.schedule_entries[index]);
            apply_timer_fields(obj, &valid);
            self.schedule_dirty = true;
            Ok(index)
        } else {
            let mut obj = Map::new();
            apply_timer_fields(&mut obj, &valid);
            let index = self.schedule_entries.len();
            self.schedule_entries.push(Value::Object(obj));
            self.schedule_dirty = true;
            Ok(index)
        }
    }

    /// 删除 `schedule.json` 中所有 `mode = "timer"` 条目，返回是否删除了条目。
    pub fn delete_timer(&mut self) -> bool {
        let before = self.schedule_entries.len();
        self.schedule_entries
            .retain(|val| entry_mode(val) != Some(MODE_TIMER));
        let removed = self.schedule_entries.len() != before;
        if removed {
            self.schedule_dirty = true;
        }
        removed
    }

    // -----------------------------------------------------------------------
    // 每日按 HH:MM 切换（支持多条、单条新增/编辑/删除与按 mode 原地更新）
    // -----------------------------------------------------------------------

    /// 追加一条每日 `HH:MM` 规则，返回其数组索引。
    pub fn add_daily_time(&mut self, rule: DailyTimeRule) -> Result<usize, ScheduleEditError> {
        let valid = rule.validate()?;
        let mut obj = Map::new();
        apply_daily_time_fields(&mut obj, &valid);
        let index = self.schedule_entries.len();
        self.schedule_entries.push(Value::Object(obj));
        self.schedule_dirty = true;
        Ok(index)
    }

    /// 按 `mode`（如 `"light"` / `"dark"`）原地更新首条匹配的每日定时规则，或不存在时追加。
    /// 原地更新时保留该条目的全部未知 JSON 字段。
    pub fn upsert_daily_time_by_mode(
        &mut self,
        rule: DailyTimeRule,
    ) -> Result<usize, ScheduleEditError> {
        let valid = rule.validate()?;
        if let Some(index) = self.find_first_mode_index(&valid.mode) {
            let obj = ensure_object_mut(&mut self.schedule_entries[index]);
            apply_daily_time_fields(obj, &valid);
            self.schedule_dirty = true;
            Ok(index)
        } else {
            self.add_daily_time(valid)
        }
    }

    /// 编辑指定索引的单条每日 `HH:MM` 规则，保留其全部未知字段与其它条目。
    pub fn update_daily_time(
        &mut self,
        index: usize,
        rule: DailyTimeRule,
    ) -> Result<(), ScheduleEditError> {
        let valid = rule.validate()?;
        let raw = self.get_entry_checked(index)?;
        let parsed = parse_schedule_record(index, raw);
        if !matches!(parsed.rule, ScheduleRule::DailyTime(_)) {
            return Err(ScheduleEditError::RuleKindMismatch {
                index,
                expected: "daily_time",
                actual: parsed.rule.kind_name(),
            });
        }
        let obj = ensure_object_mut(&mut self.schedule_entries[index]);
        apply_daily_time_fields(obj, &valid);
        self.schedule_dirty = true;
        Ok(())
    }

    /// 删除指定索引的单条每日 `HH:MM` 规则，返回被删规则。
    pub fn delete_daily_time(&mut self, index: usize) -> Result<DailyTimeRule, ScheduleEditError> {
        let raw = self.get_entry_checked(index)?;
        let parsed = parse_schedule_record(index, raw);
        let ScheduleRule::DailyTime(removed) = parsed.rule else {
            return Err(ScheduleEditError::RuleKindMismatch {
                index,
                expected: "daily_time",
                actual: parsed.rule.kind_name(),
            });
        };
        self.schedule_entries.remove(index);
        self.schedule_dirty = true;
        Ok(removed)
    }

    /// 删除首条匹配指定 `mode`（如 `"light"` / `"dark"`）的每日定时规则，返回是否删除成功。
    pub fn delete_daily_time_by_mode(&mut self, mode: &str) -> Result<bool, ScheduleEditError> {
        let valid_mode = validate_daily_mode(mode)?;
        if let Some(index) = self.find_first_mode_index(&valid_mode) {
            self.schedule_entries.remove(index);
            self.schedule_dirty = true;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    // -----------------------------------------------------------------------
    // 输入状态切换（zh / en / upper）
    // -----------------------------------------------------------------------

    /// 新增或原地更新 `mode = "input"` 规则，保留未知字段与非 `zh/en/upper` 的扩展 `*_scheme` 键。
    /// 若更新后该条目不再包含任何 `*_scheme` 键，则移除该条目以避免后台高频轮询输入法。
    pub fn set_input_rule(&mut self, rule: InputRule) -> Result<Option<usize>, ScheduleEditError> {
        let valid = rule.validate()?;
        if let Some(index) = self.find_first_mode_index(MODE_INPUT) {
            let obj = ensure_object_mut(&mut self.schedule_entries[index]);
            apply_input_fields(obj, &valid);
            let keep = object_has_any_input_scheme(obj);
            if !keep {
                self.schedule_entries.remove(index);
                self.schedule_dirty = true;
                return Ok(None);
            }
            self.schedule_dirty = true;
            Ok(Some(index))
        } else {
            if valid.is_empty() {
                return Ok(None);
            }
            let mut obj = Map::new();
            apply_input_fields(&mut obj, &valid);
            let index = self.schedule_entries.len();
            self.schedule_entries.push(Value::Object(obj));
            self.schedule_dirty = true;
            Ok(Some(index))
        }
    }

    /// 单条编辑或清除 `zh` / `en` / `upper` 中的某一个输入状态映射，保留其它状态与未知字段。
    pub fn set_input_state(
        &mut self,
        state: InputStateKind,
        scheme: Option<&str>,
    ) -> Result<Option<usize>, ScheduleEditError> {
        let validated = validate_optional_input_scheme(state, scheme)?;
        if let Some(index) = self.find_first_mode_index(MODE_INPUT) {
            let obj = ensure_object_mut(&mut self.schedule_entries[index]);
            obj.insert("mode".to_owned(), Value::String(MODE_INPUT.to_owned()));
            match validated {
                Some(name) => {
                    obj.insert(state.json_key().to_owned(), Value::String(name));
                }
                None => {
                    obj.remove(state.json_key());
                }
            }
            let keep = object_has_any_input_scheme(obj);
            if !keep {
                self.schedule_entries.remove(index);
                self.schedule_dirty = true;
                return Ok(None);
            }
            self.schedule_dirty = true;
            Ok(Some(index))
        } else {
            let Some(name) = validated else {
                return Ok(None);
            };
            let mut obj = Map::new();
            obj.insert("mode".to_owned(), Value::String(MODE_INPUT.to_owned()));
            obj.insert(state.json_key().to_owned(), Value::String(name));
            let index = self.schedule_entries.len();
            self.schedule_entries.push(Value::Object(obj));
            self.schedule_dirty = true;
            Ok(Some(index))
        }
    }

    /// 删除单个输入状态映射（`zh` / `en` / `upper`），返回该键原先是否存在。
    pub fn delete_input_state(&mut self, state: InputStateKind) -> bool {
        let Some(index) = self.find_first_mode_index(MODE_INPUT) else {
            return false;
        };
        let Some(obj) = self.schedule_entries[index].as_object_mut() else {
            return false;
        };
        let removed = obj.remove(state.json_key()).is_some();
        if !removed {
            return false;
        }
        if !object_has_any_input_scheme(obj) {
            self.schedule_entries.remove(index);
        }
        self.schedule_dirty = true;
        true
    }

    /// 删除 `schedule.json` 中所有 `mode = "input"` 条目，返回是否删除了条目。
    pub fn delete_input_rule(&mut self) -> bool {
        let before = self.schedule_entries.len();
        self.schedule_entries
            .retain(|val| entry_mode(val) != Some(MODE_INPUT));
        let removed = self.schedule_entries.len() != before;
        if removed {
            self.schedule_dirty = true;
        }
        removed
    }

    // -----------------------------------------------------------------------
    // 通用单条编辑 / 删除（按 schedule.json 索引）
    // -----------------------------------------------------------------------

    /// 按索引原地更新 `schedule.json` 中的任意单条规则，自动清理旧规则类型的已知键并保留全部未知字段。
    pub fn update_entry(
        &mut self,
        index: usize,
        rule: impl Into<EditableScheduleRule>,
    ) -> Result<(), ScheduleEditError> {
        let _ = self.get_entry_checked(index)?;
        let rule = rule.into();
        match rule {
            EditableScheduleRule::Timer(timer) => {
                let valid = timer.validate()?;
                let obj = ensure_object_mut(&mut self.schedule_entries[index]);
                if entry_mode_obj(obj) != Some(MODE_TIMER) {
                    clear_known_daily_and_input_keys(obj);
                }
                apply_timer_fields(obj, &valid);
                self.schedule_dirty = true;
            }
            EditableScheduleRule::DailyTime(daily) => {
                let valid = daily.validate()?;
                let obj = ensure_object_mut(&mut self.schedule_entries[index]);
                clear_known_timer_and_input_keys(obj);
                apply_daily_time_fields(obj, &valid);
                self.schedule_dirty = true;
            }
            EditableScheduleRule::Input(input) => {
                let valid = input.validate()?;
                let obj = ensure_object_mut(&mut self.schedule_entries[index]);
                clear_known_timer_and_daily_keys(obj);
                apply_input_fields(obj, &valid);
                if !object_has_any_input_scheme(obj) {
                    self.schedule_entries.remove(index);
                }
                self.schedule_dirty = true;
            }
        }
        Ok(())
    }

    /// 按索引删除 `schedule.json` 中的任意单条记录（包括未知条目），返回被删记录。
    pub fn delete_entry(&mut self, index: usize) -> Result<ScheduleRecord, ScheduleEditError> {
        let raw = self.get_entry_checked(index)?;
        let record = parse_schedule_record(index, raw);
        self.schedule_entries.remove(index);
        self.schedule_dirty = true;
        Ok(record)
    }

    // -----------------------------------------------------------------------
    // 星期 0..=6 切换（week_schedule.json）
    // -----------------------------------------------------------------------

    /// 编辑或新增单个星期（`0..=6`）的方案映射，保留其它星期及全部未知 JSON 字段。
    pub fn set_week_day(
        &mut self,
        day: Weekday,
        scheme: SchemeTarget,
    ) -> Result<(), ScheduleEditError> {
        let valid = scheme.validate()?;
        self.week_object.insert(
            day.key().to_owned(),
            Value::String(valid.as_str().to_owned()),
        );
        self.week_dirty = true;
        Ok(())
    }

    /// 删除单个星期（`0..=6`）的方案映射，保留其它星期及全部未知 JSON 字段。
    pub fn delete_week_day(&mut self, day: Weekday) -> Option<SchemeTarget> {
        let removed = self.week_object.remove(day.key())?;
        self.week_dirty = true;
        removed.as_str().and_then(SchemeTarget::from_legacy_str)
    }

    /// 批量更新星期 `0..=6` 映射（未在 `rules` 中出现的 `0..=6` 键将被移除），
    /// 同时保留 `week_schedule.json` 中所有未知非 `0..=6` 字段。
    pub fn set_week_schedule(
        &mut self,
        rules: &BTreeMap<Weekday, SchemeTarget>,
    ) -> Result<(), ScheduleEditError> {
        let mut validated = BTreeMap::new();
        for (&day, target) in rules {
            validated.insert(day, target.validate()?);
        }
        for day in Weekday::ALL {
            if let Some(target) = validated.get(&day) {
                self.week_object.insert(
                    day.key().to_owned(),
                    Value::String(target.as_str().to_owned()),
                );
            } else {
                self.week_object.remove(day.key());
            }
        }
        self.week_dirty = true;
        Ok(())
    }

    /// 清空全部 `0..=6` 星期规则，同时保留未知字段，返回实际移除的天数。
    pub fn clear_week_schedule(&mut self) -> usize {
        let mut removed = 0;
        for day in Weekday::ALL {
            if self.week_object.remove(day.key()).is_some() {
                removed += 1;
            }
        }
        if removed > 0 {
            self.week_dirty = true;
        }
        removed
    }

    // -----------------------------------------------------------------------
    // 内部辅助
    // -----------------------------------------------------------------------

    fn find_first_mode_index(&self, mode: &str) -> Option<usize> {
        self.schedule_entries
            .iter()
            .position(|val| entry_mode(val) == Some(mode))
    }

    fn get_entry_checked(&self, index: usize) -> Result<&Value, ScheduleEditError> {
        self.schedule_entries
            .get(index)
            .ok_or(ScheduleEditError::IndexOutOfBounds {
                index,
                len: self.schedule_entries.len(),
            })
    }
}

/// 基于 [`SchedulePaths`] 与跨进程文件锁的事务性调度配置写入器。
///
/// 默认使用 [`OsFileLock`] 对同目录 `schedule.lock` 加锁，在单次「加锁 → 读取 → 编辑 →
/// 同目录原子落盘 → 释放锁」临界区内完成修改，避免多窗口或后台任务并发覆盖。
#[derive(Debug, Clone)]
pub struct ScheduleStore<L = OsFileLock> {
    paths: SchedulePaths,
    lock_file: PathBuf,
    lock_provider: L,
    lock_timeout: Duration,
}

impl ScheduleStore<OsFileLock> {
    pub fn new(paths: SchedulePaths) -> Self {
        let lock_file = default_lock_file(&paths);
        Self {
            paths,
            lock_file,
            lock_provider: OsFileLock,
            lock_timeout: DEFAULT_LOCK_TIMEOUT,
        }
    }
}

impl<L: ApplyLockProvider> ScheduleStore<L> {
    pub fn with_lock_provider(
        paths: SchedulePaths,
        lock_provider: L,
        lock_timeout: Duration,
    ) -> Self {
        let lock_file = default_lock_file(&paths);
        Self {
            paths,
            lock_file,
            lock_provider,
            lock_timeout,
        }
    }

    pub fn with_lock_file(mut self, lock_file: impl Into<PathBuf>) -> Self {
        self.lock_file = lock_file.into();
        self
    }

    pub fn with_lock_timeout(mut self, timeout: Duration) -> Self {
        self.lock_timeout = timeout;
        self
    }

    pub fn paths(&self) -> &SchedulePaths {
        &self.paths
    }

    pub fn lock_file(&self) -> &Path {
        &self.lock_file
    }

    /// 在文件锁保护下加载当前调度文档。
    pub fn load(&self) -> Result<ScheduleDocument, ScheduleEditError> {
        let _guard = self.acquire_lock()?;
        ScheduleDocument::load_from_paths(&self.paths)
    }

    /// 在文件锁保护下执行「读取 → 修改 → 同目录原子写入」。
    /// 仅当回调返回 `Ok` 时才会落盘，且仅写出发生变动的配置文件。
    pub fn update<T, F>(&self, mutate: F) -> Result<T, ScheduleEditError>
    where
        F: FnOnce(&mut ScheduleDocument) -> Result<T, ScheduleEditError>,
    {
        let _guard = self.acquire_lock()?;
        let mut doc = ScheduleDocument::load_from_paths(&self.paths)?;
        let outcome = mutate(&mut doc)?;
        doc.save_to_paths(&self.paths)?;
        Ok(outcome)
    }

    pub fn upsert_timer(&self, rule: TimerRule) -> Result<usize, ScheduleEditError> {
        self.update(|doc| doc.upsert_timer(rule))
    }

    pub fn delete_timer(&self) -> Result<bool, ScheduleEditError> {
        self.update(|doc| Ok(doc.delete_timer()))
    }

    pub fn add_daily_time(&self, rule: DailyTimeRule) -> Result<usize, ScheduleEditError> {
        self.update(|doc| doc.add_daily_time(rule))
    }

    pub fn upsert_daily_time_by_mode(
        &self,
        rule: DailyTimeRule,
    ) -> Result<usize, ScheduleEditError> {
        self.update(|doc| doc.upsert_daily_time_by_mode(rule))
    }

    pub fn update_daily_time(
        &self,
        index: usize,
        rule: DailyTimeRule,
    ) -> Result<(), ScheduleEditError> {
        self.update(|doc| doc.update_daily_time(index, rule))
    }

    pub fn delete_daily_time(&self, index: usize) -> Result<DailyTimeRule, ScheduleEditError> {
        self.update(|doc| doc.delete_daily_time(index))
    }

    pub fn delete_daily_time_by_mode(&self, mode: &str) -> Result<bool, ScheduleEditError> {
        self.update(|doc| doc.delete_daily_time_by_mode(mode))
    }

    pub fn set_input_rule(&self, rule: InputRule) -> Result<Option<usize>, ScheduleEditError> {
        self.update(|doc| doc.set_input_rule(rule))
    }

    pub fn set_input_state(
        &self,
        state: InputStateKind,
        scheme: Option<&str>,
    ) -> Result<Option<usize>, ScheduleEditError> {
        self.update(|doc| doc.set_input_state(state, scheme))
    }

    pub fn delete_input_state(&self, state: InputStateKind) -> Result<bool, ScheduleEditError> {
        self.update(|doc| Ok(doc.delete_input_state(state)))
    }

    pub fn delete_input_rule(&self) -> Result<bool, ScheduleEditError> {
        self.update(|doc| Ok(doc.delete_input_rule()))
    }

    pub fn update_entry(
        &self,
        index: usize,
        rule: impl Into<EditableScheduleRule>,
    ) -> Result<(), ScheduleEditError> {
        let rule = rule.into();
        self.update(|doc| doc.update_entry(index, rule))
    }

    pub fn delete_entry(&self, index: usize) -> Result<ScheduleRecord, ScheduleEditError> {
        self.update(|doc| doc.delete_entry(index))
    }

    pub fn set_week_day(
        &self,
        day: Weekday,
        scheme: SchemeTarget,
    ) -> Result<(), ScheduleEditError> {
        self.update(|doc| doc.set_week_day(day, scheme))
    }

    pub fn delete_week_day(&self, day: Weekday) -> Result<Option<SchemeTarget>, ScheduleEditError> {
        self.update(|doc| Ok(doc.delete_week_day(day)))
    }

    pub fn set_week_schedule(
        &self,
        rules: &BTreeMap<Weekday, SchemeTarget>,
    ) -> Result<(), ScheduleEditError> {
        self.update(|doc| doc.set_week_schedule(rules))
    }

    pub fn clear_week_schedule(&self) -> Result<usize, ScheduleEditError> {
        self.update(|doc| Ok(doc.clear_week_schedule()))
    }

    fn acquire_lock(&self) -> Result<L::Guard, ScheduleEditError> {
        self.lock_provider
            .acquire(&self.lock_file, self.lock_timeout)
            .map_err(|err| {
                if err.kind() == io::ErrorKind::WouldBlock {
                    ScheduleEditError::LockTimeout {
                        path: self.lock_file.clone(),
                        source: err,
                    }
                } else {
                    ScheduleEditError::Io(err)
                }
            })
    }
}

/// 将 JSON 值通过同目录临时文件 + `flush`/`sync_all` + 原子重命名落盘。
pub fn write_json_atomic(path: &Path, value: &Value) -> io::Result<()> {
    crate::atomic_file::write_json(path, value)
}

fn default_lock_file(paths: &SchedulePaths) -> PathBuf {
    let parent = paths
        .schedule_file
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    parent.join(SCHEDULE_LOCK_FILE_NAME)
}

fn strip_utf8_bom(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes)
}

fn read_schedule_array(path: &Path) -> Result<Vec<Value>, ScheduleEditError> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(ScheduleEditError::Io(err)),
    };
    let parsed: Value = serde_json::from_slice(strip_utf8_bom(&bytes)).map_err(|err| {
        ScheduleEditError::InvalidJson {
            path: path.to_path_buf(),
            message: err.to_string(),
        }
    })?;
    match parsed {
        Value::Array(items) => Ok(items),
        _ => Err(ScheduleEditError::InvalidRootType {
            path: path.to_path_buf(),
            expected: "JSON 数组",
        }),
    }
}

fn read_week_object(path: &Path) -> Result<Map<String, Value>, ScheduleEditError> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Map::new()),
        Err(err) => return Err(ScheduleEditError::Io(err)),
    };
    let parsed: Value = serde_json::from_slice(strip_utf8_bom(&bytes)).map_err(|err| {
        ScheduleEditError::InvalidJson {
            path: path.to_path_buf(),
            message: err.to_string(),
        }
    })?;
    match parsed {
        Value::Object(map) => Ok(map),
        _ => Err(ScheduleEditError::InvalidRootType {
            path: path.to_path_buf(),
            expected: "JSON 对象",
        }),
    }
}

fn validate_interval_seconds(seconds: u64) -> Result<(), ScheduleEditError> {
    if seconds == 0 || seconds > i64::MAX as u64 {
        Err(ScheduleEditError::InvalidInterval(seconds))
    } else {
        Ok(())
    }
}

fn validate_daily_mode(raw: &str) -> Result<String, ScheduleEditError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == MODE_TIMER || trimmed == MODE_INPUT {
        Err(ScheduleEditError::InvalidMode(raw.to_owned()))
    } else {
        Ok(trimmed.to_owned())
    }
}

fn validate_optional_input_scheme(
    state: InputStateKind,
    raw: Option<&str>,
) -> Result<Option<String>, ScheduleEditError> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ScheduleEditError::InvalidScheme(format!(
            "输入状态 {} 的方案名称不能为空（如需清除请传 None）",
            state.as_str()
        )));
    }
    if trimmed == RANDOM_SCHEME_VALUE {
        return Err(ScheduleEditError::InvalidScheme(format!(
            "输入状态 {} 不支持随机方案 ({RANDOM_SCHEME_VALUE})",
            state.as_str()
        )));
    }
    Ok(Some(trimmed.to_owned()))
}

fn entry_mode(val: &Value) -> Option<&str> {
    val.as_object().and_then(entry_mode_obj)
}

fn entry_mode_obj(obj: &Map<String, Value>) -> Option<&str> {
    obj.get("mode").and_then(Value::as_str)
}

fn ensure_object_mut(val: &mut Value) -> &mut Map<String, Value> {
    if !val.is_object() {
        *val = Value::Object(Map::new());
    }
    val.as_object_mut().expect("just ensured JSON object")
}

fn apply_timer_fields(obj: &mut Map<String, Value>, rule: &TimerRule) {
    obj.insert("mode".to_owned(), Value::String(MODE_TIMER.to_owned()));
    obj.insert(
        "interval_seconds".to_owned(),
        Value::from(rule.interval_seconds),
    );
    obj.insert(
        "order".to_owned(),
        Value::String(rule.order.as_str().to_owned()),
    );
    obj.insert(
        "scheme".to_owned(),
        Value::String(rule.order.scheme_value().to_owned()),
    );
    if rule.selected_schemes.is_empty() {
        obj.remove("selected_schemes");
    } else {
        obj.insert(
            "selected_schemes".to_owned(),
            Value::Array(
                rule.selected_schemes
                    .iter()
                    .cloned()
                    .map(Value::String)
                    .collect(),
            ),
        );
    }
    if let Some(seq) = rule.sequential_index {
        obj.insert("sequential_index".to_owned(), Value::from(seq as u64));
    }
}

fn apply_daily_time_fields(obj: &mut Map<String, Value>, rule: &DailyTimeRule) {
    obj.insert("mode".to_owned(), Value::String(rule.mode.clone()));
    obj.insert("time".to_owned(), Value::String(rule.time.clone()));
    obj.insert(
        "scheme".to_owned(),
        Value::String(rule.scheme.as_str().to_owned()),
    );
}

fn apply_input_fields(obj: &mut Map<String, Value>, rule: &InputRule) {
    obj.insert("mode".to_owned(), Value::String(MODE_INPUT.to_owned()));
    for state in InputStateKind::ALL {
        match rule.get(state) {
            Some(name) => {
                obj.insert(state.json_key().to_owned(), Value::String(name.to_owned()));
            }
            None => {
                obj.remove(state.json_key());
            }
        }
    }
}

fn object_has_any_input_scheme(obj: &Map<String, Value>) -> bool {
    obj.iter().any(|(key, value)| {
        key.strip_suffix("_scheme")
            .is_some_and(|prefix| !prefix.is_empty())
            && value
                .as_str()
                .map(str::trim)
                .is_some_and(|s| !s.is_empty() && s != RANDOM_SCHEME_VALUE)
    })
}

fn clear_known_daily_and_input_keys(obj: &mut Map<String, Value>) {
    obj.remove("time");
    for state in InputStateKind::ALL {
        obj.remove(state.json_key());
    }
}

fn clear_known_timer_and_input_keys(obj: &mut Map<String, Value>) {
    obj.remove("interval_seconds");
    obj.remove("order");
    obj.remove("selected_schemes");
    obj.remove("sequential_index");
    for state in InputStateKind::ALL {
        obj.remove(state.json_key());
    }
}

fn clear_known_timer_and_daily_keys(obj: &mut Map<String, Value>) {
    obj.remove("interval_seconds");
    obj.remove("order");
    obj.remove("selected_schemes");
    obj.remove("sequential_index");
    obj.remove("time");
    obj.remove("scheme");
}

fn parse_schedule_record(index: usize, raw: &Value) -> ScheduleRecord {
    let Some(obj) = raw.as_object() else {
        return ScheduleRecord {
            index,
            rule: ScheduleRule::Unknown(raw.clone()),
            unknown_fields: Map::new(),
        };
    };

    let mode = obj.get("mode").and_then(Value::as_str).unwrap_or("");
    if mode == MODE_TIMER {
        let interval_seconds = parse_json_u64(obj.get("interval_seconds")).unwrap_or(0);
        let raw_order = obj.get("order").and_then(Value::as_str).unwrap_or("");
        let raw_scheme = obj.get("scheme").and_then(Value::as_str).unwrap_or("");
        let order = TimerOrder::parse(raw_order)
            .or_else(|| TimerOrder::parse(raw_scheme))
            .unwrap_or(TimerOrder::Sequential);
        let selected_schemes = obj
            .get("selected_schemes")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        let sequential_index = parse_json_usize(obj.get("sequential_index"));
        let unknown_fields = collect_unknown_fields(
            obj,
            &[
                "mode",
                "interval_seconds",
                "order",
                "scheme",
                "selected_schemes",
                "sequential_index",
            ],
        );
        return ScheduleRecord {
            index,
            rule: ScheduleRule::Timer(TimerRule {
                interval_seconds,
                order,
                selected_schemes,
                sequential_index,
            }),
            unknown_fields,
        };
    }

    if mode == MODE_INPUT {
        let read_state = |state: InputStateKind| {
            obj.get(state.json_key())
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty() && *s != RANDOM_SCHEME_VALUE)
                .map(str::to_owned)
        };
        let unknown_fields =
            collect_unknown_fields(obj, &["mode", "zh_scheme", "en_scheme", "upper_scheme"]);
        return ScheduleRecord {
            index,
            rule: ScheduleRule::Input(InputRule {
                zh: read_state(InputStateKind::Zh),
                en: read_state(InputStateKind::En),
                upper: read_state(InputStateKind::Upper),
            }),
            unknown_fields,
        };
    }

    let has_time_key = obj.get("time").and_then(Value::as_str).is_some();
    let is_known_time_mode = matches!(mode, MODE_TIME | MODE_LIGHT | MODE_DARK);
    if (has_time_key || is_known_time_mode)
        && let Some(raw_scheme) = obj.get("scheme").and_then(Value::as_str)
        && let Some(scheme) = SchemeTarget::from_legacy_str(raw_scheme)
    {
        let time = obj
            .get("time")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let normalized_mode = if mode.trim().is_empty() {
            MODE_TIME.to_owned()
        } else {
            mode.to_owned()
        };
        let unknown_fields = collect_unknown_fields(obj, &["mode", "time", "scheme"]);
        return ScheduleRecord {
            index,
            rule: ScheduleRule::DailyTime(DailyTimeRule {
                mode: normalized_mode,
                time,
                scheme,
            }),
            unknown_fields,
        };
    }

    ScheduleRecord {
        index,
        rule: ScheduleRule::Unknown(raw.clone()),
        unknown_fields: obj.clone(),
    }
}

fn collect_unknown_fields(obj: &Map<String, Value>, known: &[&str]) -> Map<String, Value> {
    obj.iter()
        .filter(|(key, _)| !known.contains(&key.as_str()))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

fn parse_json_u64(value: Option<&Value>) -> Option<u64> {
    match value? {
        Value::Number(num) => num
            .as_u64()
            .or_else(|| num.as_i64().filter(|i| *i >= 0).map(|i| i as u64))
            .or_else(|| {
                num.as_f64()
                    .filter(|f| f.is_finite() && *f >= 0.0)
                    .map(|f| f as u64)
            }),
        Value::String(text) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                None
            } else {
                trimmed.parse::<u64>().ok().or_else(|| {
                    trimmed
                        .parse::<f64>()
                        .ok()
                        .filter(|f| f.is_finite() && *f >= 0.0)
                        .map(|f| f as u64)
                })
            }
        }
        _ => None,
    }
}

fn parse_json_usize(value: Option<&Value>) -> Option<usize> {
    parse_json_u64(value).and_then(|u| usize::try_from(u).ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scheduler_runtime::{
        ApplyCompletion, FakeClock, ScheduleRuleKind, SchedulerRuntime, TickOutcome,
        load_schedule_config, persist_sequential_index,
    };
    use serde_json::json;
    use tempfile::TempDir;

    fn test_paths(dir: &TempDir) -> SchedulePaths {
        let root = dir.path();
        SchedulePaths::new(
            root.join("schedule.json"),
            root.join("week_schedule.json"),
            root.join("schemes"),
        )
    }

    fn read_json(path: &Path) -> Value {
        let bytes = fs::read(path).expect("read json file");
        serde_json::from_slice(strip_utf8_bom(&bytes)).expect("parse json file")
    }

    fn count_tmp_files(dir: &Path) -> usize {
        fs::read_dir(dir)
            .expect("read dir")
            .filter_map(Result::ok)
            .filter(|entry| {
                entry
                    .file_name()
                    .to_str()
                    .is_some_and(|name| name.ends_with(".tmp"))
            })
            .count()
    }

    #[test]
    fn hhmm_validation_and_jiff_roundtrip() {
        let morning = parse_hhmm("08:30").unwrap();
        assert_eq!(morning.hour(), 8);
        assert_eq!(morning.minute(), 30);
        assert_eq!(format_hhmm(morning), "08:30");

        assert_eq!(format_hhmm(parse_hhmm(" 00:00 ").unwrap()), "00:00");
        assert_eq!(format_hhmm(parse_hhmm("23:59").unwrap()), "23:59");

        for invalid in [
            "", "9:30", "09:5", "24:00", "23:60", "-1:00", "08:30:00", "ab:cd", "08：30",
        ] {
            assert!(
                matches!(parse_hhmm(invalid), Err(ScheduleEditError::InvalidTime(_))),
                "expected InvalidTime for {invalid:?}"
            );
        }
    }

    #[test]
    fn weekday_0_to_6_matches_jiff_and_rejects_out_of_range() {
        for index in 0..=6_u8 {
            let day = Weekday::from_index(index).unwrap();
            assert_eq!(day.index(), index);
            assert_eq!(day.key(), index.to_string());
            assert_eq!(Weekday::from_key(day.key()).unwrap(), day);
            assert_eq!(Weekday::from_jiff(day.to_jiff()), day);
        }
        assert_eq!(Weekday::Monday.to_jiff(), jiff::civil::Weekday::Monday);
        assert_eq!(Weekday::Sunday.to_jiff(), jiff::civil::Weekday::Sunday);
        assert!(matches!(
            Weekday::from_index(7),
            Err(ScheduleEditError::InvalidWeekday(7))
        ));
        assert!(matches!(
            Weekday::from_key("7"),
            Err(ScheduleEditError::InvalidWeekdayKey(_))
        ));
        assert!(matches!(
            Weekday::from_key("00"),
            Err(ScheduleEditError::InvalidWeekdayKey(_))
        ));
    }

    #[test]
    fn timer_sequential_and_random_preserve_unknown_fields_and_sequential_index() {
        let dir = TempDir::new().unwrap();
        let paths = test_paths(&dir);
        let store = ScheduleStore::new(paths.clone());

        // 预置带 BOM 与未知字段的旧版 schedule.json
        let initial = json!([
            {
                "mode": "timer",
                "interval_seconds": 120,
                "order": "顺序",
                "scheme": "顺序",
                "sequential_index": 3,
                "legacy_tag": "keep-timer-meta",
                "nested": { "v": 1 }
            },
            {
                "mode": "custom_plugin",
                "payload": [1, 2, 3]
            }
        ]);
        let mut raw = b"\xef\xbb\xbf".to_vec();
        raw.extend_from_slice(&serde_json::to_vec_pretty(&initial).unwrap());
        fs::write(&paths.schedule_file, raw).unwrap();

        // 更新为随机 + 指定子集（去重、去空白），验证未知字段和 sequential_index 均保留
        let idx = store
            .upsert_timer(TimerRule::new(
                300,
                TimerOrder::Random,
                vec![" A ".into(), "B".into(), "A".into()],
            ))
            .unwrap();
        assert_eq!(idx, 0);

        let saved = read_json(&paths.schedule_file);
        let arr = saved.as_array().unwrap();
        assert_eq!(arr.len(), 2);
        assert_eq!(arr[0]["mode"], "timer");
        assert_eq!(arr[0]["interval_seconds"], 300);
        assert_eq!(arr[0]["order"], "随机");
        assert_eq!(arr[0]["scheme"], RANDOM_SCHEME_VALUE);
        assert_eq!(arr[0]["selected_schemes"], json!(["A", "B"]));
        assert_eq!(arr[0]["sequential_index"], 3);
        assert_eq!(arr[0]["legacy_tag"], "keep-timer-meta");
        assert_eq!(arr[0]["nested"], json!({ "v": 1 }));
        assert_eq!(
            arr[1],
            json!({ "mode": "custom_plugin", "payload": [1, 2, 3] })
        );

        // 切回顺序 + 全部方案（空 selected_schemes 应省略该键以兼容旧版 SwitchPage）
        // 同时测试与 scheduler_runtime::persist_sequential_index 的互操作
        assert!(persist_sequential_index(&paths.schedule_file, 7).unwrap());
        store
            .upsert_timer(
                TimerRule::from_unit(10, IntervalUnit::Minutes, TimerOrder::Sequential, vec![])
                    .unwrap(),
            )
            .unwrap();

        let saved2 = read_json(&paths.schedule_file);
        let obj = saved2[0].as_object().unwrap();
        assert_eq!(obj["interval_seconds"], 600);
        assert_eq!(obj["order"], "顺序");
        assert_eq!(obj["scheme"], "顺序");
        assert!(!obj.contains_key("selected_schemes"));
        assert_eq!(obj["sequential_index"], 7);
        assert_eq!(obj["legacy_tag"], "keep-timer-meta");

        // 删除 timer 不影响未知条目，也不触碰 week_schedule.json
        assert!(store.delete_timer().unwrap());
        assert!(!store.delete_timer().unwrap());
        assert!(!paths.week_schedule_file.exists());
        assert_eq!(
            read_json(&paths.schedule_file),
            json!([{ "mode": "custom_plugin", "payload": [1, 2, 3] }])
        );
        assert_eq!(count_tmp_files(dir.path()), 0);
    }

    #[test]
    fn daily_hhmm_single_item_edit_and_delete_preserve_unknown_fields() {
        let dir = TempDir::new().unwrap();
        let paths = test_paths(&dir);
        let store = ScheduleStore::new(paths.clone());

        write_json_atomic(
            &paths.schedule_file,
            &json!([
                {
                    "mode": "light",
                    "time": "08:00",
                    "scheme": "DayOld",
                    "custom_id": "row-light"
                },
                {
                    "mode": "dark",
                    "time": "20:00",
                    "scheme": "NightOld",
                    "custom_id": "row-dark"
                }
            ]),
        )
        .unwrap();

        // 新增第三条通用 HH:MM 规则（随机）
        let added = store
            .add_daily_time(DailyTimeRule::at_time("12:30", SchemeTarget::Random))
            .unwrap();
        assert_eq!(added, 2);

        // 按索引单条编辑第 0 条，保留 custom_id 与其它行
        store
            .update_daily_time(
                0,
                DailyTimeRule::from_civil_time(
                    MODE_LIGHT,
                    parse_hhmm("07:45").unwrap(),
                    SchemeTarget::named("DayNew"),
                ),
            )
            .unwrap();

        // 按 mode 原地更新 dark，保留 custom_id
        let dark_idx = store
            .upsert_daily_time_by_mode(DailyTimeRule::new(
                MODE_DARK,
                "21:15",
                SchemeTarget::named("NightNew"),
            ))
            .unwrap();
        assert_eq!(dark_idx, 1);

        let after_edit = read_json(&paths.schedule_file);
        assert_eq!(after_edit[0]["time"], "07:45");
        assert_eq!(after_edit[0]["scheme"], "DayNew");
        assert_eq!(after_edit[0]["custom_id"], "row-light");
        assert_eq!(after_edit[1]["time"], "21:15");
        assert_eq!(after_edit[1]["scheme"], "NightNew");
        assert_eq!(after_edit[1]["custom_id"], "row-dark");
        assert_eq!(after_edit[2]["mode"], "time");
        assert_eq!(after_edit[2]["time"], "12:30");
        assert_eq!(after_edit[2]["scheme"], RANDOM_SCHEME_VALUE);

        // 单条删除索引 1（dark）
        let removed = store.delete_daily_time(1).unwrap();
        assert_eq!(removed.mode, MODE_DARK);
        assert_eq!(removed.time, "21:15");
        assert_eq!(removed.scheme, SchemeTarget::named("NightNew"));

        let doc = store.load().unwrap();
        let daily = doc.daily_time_rules();
        assert_eq!(daily.len(), 2);
        assert_eq!(daily[0].1.mode, MODE_LIGHT);
        assert_eq!(daily[1].1.time, "12:30");
        assert_eq!(doc.entries()[0].unknown_fields["custom_id"], "row-light");
    }

    #[test]
    fn week_schedule_0_to_6_single_edit_delete_and_bulk_preserve_unknown_fields() {
        let dir = TempDir::new().unwrap();
        let paths = test_paths(&dir);
        let store = ScheduleStore::new(paths.clone());

        write_json_atomic(
            &paths.week_schedule_file,
            &json!({
                "0": "MonOld",
                "6": "__random__",
                "_schema_version": 2,
                "custom_note": "keep me",
                "9": "out-of-range-legacy"
            }),
        )
        .unwrap();

        // 单条新增星期三（2）与修改星期一（0）
        store
            .set_week_day(Weekday::Wednesday, SchemeTarget::named("WedScheme"))
            .unwrap();
        store
            .set_week_day(Weekday::Monday, SchemeTarget::Random)
            .unwrap();

        // 单条删除星期日（6）
        let removed = store.delete_week_day(Weekday::Sunday).unwrap();
        assert_eq!(removed, Some(SchemeTarget::Random));
        assert_eq!(store.delete_week_day(Weekday::Sunday).unwrap(), None);

        let saved = read_json(&paths.week_schedule_file);
        assert_eq!(saved["0"], RANDOM_SCHEME_VALUE);
        assert_eq!(saved["2"], "WedScheme");
        assert!(saved.get("6").is_none());
        assert_eq!(saved["_schema_version"], 2);
        assert_eq!(saved["custom_note"], "keep me");
        assert_eq!(saved["9"], "out-of-range-legacy");
        assert!(!paths.schedule_file.exists());

        // 批量更新 0..=6 仍保留未知键
        let mut bulk = BTreeMap::new();
        bulk.insert(Weekday::Friday, SchemeTarget::named("FriScheme"));
        store.set_week_schedule(&bulk).unwrap();

        let saved2 = read_json(&paths.week_schedule_file);
        assert!(saved2.get("0").is_none());
        assert!(saved2.get("2").is_none());
        assert_eq!(saved2["4"], "FriScheme");
        assert_eq!(saved2["_schema_version"], 2);
        assert_eq!(saved2["custom_note"], "keep me");
        assert_eq!(saved2["9"], "out-of-range-legacy");

        let doc = store.load().unwrap();
        assert_eq!(doc.week_rules(), bulk);
        assert_eq!(doc.week_unknown_fields()["_schema_version"], 2);
        assert_eq!(count_tmp_files(dir.path()), 0);
    }

    #[test]
    fn input_zh_en_upper_single_state_edit_delete_and_unknown_preservation() {
        let dir = TempDir::new().unwrap();
        let paths = test_paths(&dir);
        let store = ScheduleStore::new(paths.clone());

        write_json_atomic(
            &paths.schedule_file,
            &json!([
                {
                    "mode": "input",
                    "zh_scheme": "ZhOld",
                    "en_scheme": "EnOld",
                    "author": "legacy-ui"
                }
            ]),
        )
        .unwrap();

        // 单条设置 upper，保留 zh/en 与 author
        let idx = store
            .set_input_state(InputStateKind::Upper, Some("CapsScheme"))
            .unwrap();
        assert_eq!(idx, Some(0));

        // 单条修改 zh
        store
            .set_input_state(InputStateKind::Zh, Some("ZhNew"))
            .unwrap();

        // 拒绝 __random__ 与空字符串
        assert!(matches!(
            store.set_input_state(InputStateKind::En, Some(RANDOM_SCHEME_VALUE)),
            Err(ScheduleEditError::InvalidScheme(_))
        ));
        assert!(matches!(
            store.set_input_state(InputStateKind::En, Some("   ")),
            Err(ScheduleEditError::InvalidScheme(_))
        ));

        let saved = read_json(&paths.schedule_file);
        assert_eq!(saved[0]["zh_scheme"], "ZhNew");
        assert_eq!(saved[0]["en_scheme"], "EnOld");
        assert_eq!(saved[0]["upper_scheme"], "CapsScheme");
        assert_eq!(saved[0]["author"], "legacy-ui");

        // 逐个删除 en、upper、zh；删完最后一个状态后自动移除空的 mode=input 条目
        assert!(store.delete_input_state(InputStateKind::En).unwrap());
        assert!(!store.delete_input_state(InputStateKind::En).unwrap());
        assert!(store.delete_input_state(InputStateKind::Upper).unwrap());
        assert_eq!(read_json(&paths.schedule_file)[0]["author"], "legacy-ui");

        assert!(store.delete_input_state(InputStateKind::Zh).unwrap());
        assert_eq!(read_json(&paths.schedule_file), json!([]));

        // 若存在扩展 *_scheme（如 ja_scheme），清空 zh/en/upper 仍保留该条目
        write_json_atomic(
            &paths.schedule_file,
            &json!([
                {
                    "mode": "input",
                    "zh_scheme": "ZhOnly",
                    "ja_scheme": "JaCustom",
                    "extra": true
                }
            ]),
        )
        .unwrap();
        assert!(store.delete_input_state(InputStateKind::Zh).unwrap());
        let preserved = read_json(&paths.schedule_file);
        assert_eq!(preserved.as_array().unwrap().len(), 1);
        assert!(preserved[0].get("zh_scheme").is_none());
        assert_eq!(preserved[0]["ja_scheme"], "JaCustom");
        assert_eq!(preserved[0]["extra"], true);
    }

    #[test]
    fn generic_update_entry_switches_variant_without_losing_unknown_fields() {
        let dir = TempDir::new().unwrap();
        let paths = test_paths(&dir);
        let store = ScheduleStore::new(paths.clone());

        write_json_atomic(
            &paths.schedule_file,
            &json!([
                {
                    "mode": "light",
                    "time": "08:00",
                    "scheme": "Day",
                    "keep_me": "yes"
                }
            ]),
        )
        .unwrap();

        // 将索引 0 从 daily_time 改为 timer：清理旧 time 字段，保留 keep_me
        store
            .update_entry(
                0,
                TimerRule::new(45, TimerOrder::Sequential, vec!["S1".into(), "S2".into()]),
            )
            .unwrap();
        let saved = read_json(&paths.schedule_file);
        let obj = saved[0].as_object().unwrap();
        assert_eq!(obj["mode"], "timer");
        assert!(!obj.contains_key("time"));
        assert_eq!(obj["interval_seconds"], 45);
        assert_eq!(obj["keep_me"], "yes");

        // 删除索引 0
        let deleted = store.delete_entry(0).unwrap();
        assert!(matches!(deleted.rule, ScheduleRule::Timer(_)));
        assert_eq!(deleted.unknown_fields["keep_me"], "yes");
        assert_eq!(read_json(&paths.schedule_file), json!([]));
    }

    #[test]
    fn corrupt_json_and_wrong_root_do_not_clobber_existing_files() {
        let dir = TempDir::new().unwrap();
        let paths = test_paths(&dir);
        let store = ScheduleStore::new(paths.clone());

        fs::write(&paths.schedule_file, "{not valid json").unwrap();
        let err = store
            .add_daily_time(DailyTimeRule::at_time("09:00", SchemeTarget::named("A")))
            .unwrap_err();
        assert!(matches!(err, ScheduleEditError::InvalidJson { .. }));
        assert_eq!(
            fs::read_to_string(&paths.schedule_file).unwrap(),
            "{not valid json"
        );

        fs::write(&paths.schedule_file, r#"{"mode":"timer"}"#).unwrap();
        let err = store.load().unwrap_err();
        assert!(matches!(err, ScheduleEditError::InvalidRootType { .. }));

        fs::write(&paths.schedule_file, "[]").unwrap();
        fs::write(&paths.week_schedule_file, "[1, 2]").unwrap();
        let err = store
            .set_week_day(Weekday::Monday, SchemeTarget::named("A"))
            .unwrap_err();
        assert!(matches!(err, ScheduleEditError::InvalidRootType { .. }));
        assert_eq!(
            fs::read_to_string(&paths.week_schedule_file).unwrap(),
            "[1, 2]"
        );
    }

    #[test]
    fn os_file_lock_blocks_concurrent_writer_until_released() {
        let dir = TempDir::new().unwrap();
        let paths = test_paths(&dir);
        let store = ScheduleStore::new(paths.clone()).with_lock_timeout(Duration::from_millis(80));

        let guard = OsFileLock
            .acquire(store.lock_file(), Duration::from_secs(1))
            .unwrap();
        let err = store
            .set_week_day(Weekday::Tuesday, SchemeTarget::named("LockedOut"))
            .unwrap_err();
        assert!(matches!(err, ScheduleEditError::LockTimeout { .. }));
        assert!(!paths.week_schedule_file.exists());

        drop(guard);

        store
            .set_week_day(Weekday::Tuesday, SchemeTarget::named("Unlocked"))
            .unwrap();
        assert_eq!(read_json(&paths.week_schedule_file)["1"], "Unlocked");
    }

    #[test]
    fn roundtrip_with_scheduler_runtime_for_all_four_modes() {
        let dir = TempDir::new().unwrap();
        let paths = test_paths(&dir);
        let store = ScheduleStore::new(paths.clone());
        let all_names = vec![
            "Alpha".to_owned(),
            "Beta".to_owned(),
            "Gamma".to_owned(),
            "ZhScheme".to_owned(),
            "EnScheme".to_owned(),
            "UpperScheme".to_owned(),
        ];

        // 1. 写入 input (zh / en / upper) + timer (顺序) + daily HH:MM + week (0..=6)
        store
            .set_input_rule(InputRule {
                zh: Some("ZhScheme".into()),
                en: Some("EnScheme".into()),
                upper: Some("UpperScheme".into()),
            })
            .unwrap();
        store
            .upsert_timer(TimerRule::new(
                60,
                TimerOrder::Sequential,
                vec!["Alpha".into(), "Beta".into()],
            ))
            .unwrap();
        store
            .add_daily_time(DailyTimeRule::at_time(
                "09:30",
                SchemeTarget::named("Gamma"),
            ))
            .unwrap();
        // 2026-07-06 是星期一（index 0）
        store
            .set_week_day(Weekday::Monday, SchemeTarget::named("Beta"))
            .unwrap();

        let (config, issues) = load_schedule_config(&paths);
        assert!(issues.is_empty(), "unexpected load issues: {issues:?}");
        assert!(config.has_input_mode());
        assert!(config.has_timer_mode());
        assert_eq!(config.items.len(), 3);
        assert_eq!(config.week_items.get("0").map(String::as_str), Some("Beta"));

        // 验证 SchedulerRuntime 实际消费：input -> 删除 input 后 timer -> 删除 timer 后 daily HH:MM -> week
        let clock = FakeClock::from_local_ymd_hms(2026, 7, 6, 9, 30, 0);
        let mut runtime = SchedulerRuntime::new(paths.clone());

        let outcome = runtime.tick_with_names(&clock, &all_names, Some("upper"), |_| 0, |_| Ok(()));
        assert!(matches!(
            outcome,
            TickOutcome::Completed(ApplyCompletion::Applied { ref scheme, .. })
                if scheme == "UpperScheme"
        ));

        assert!(store.delete_input_rule().unwrap());
        runtime.cache_mut().invalidate();
        let outcome = runtime.tick_with_names(&clock, &all_names, None, |_| 0, |_| Ok(()));
        assert!(matches!(
            outcome,
            TickOutcome::Completed(ApplyCompletion::Applied { ref scheme, .. })
                if scheme == "Alpha"
        ));

        assert!(store.delete_timer().unwrap());
        runtime.cache_mut().invalidate();
        let plan = runtime.poll_due_apply_with_names(&clock, &all_names, None, |_| 0);
        match plan {
            crate::scheduler_runtime::PollOutcome::Apply(p) => {
                assert_eq!(p.scheme, "Gamma");
                assert_eq!(
                    p.kind,
                    ScheduleRuleKind::DailyTime {
                        time: "09:30".to_owned()
                    }
                );
                runtime.finish_apply(&clock, p, Ok(()));
            }
            other => panic!("expected DailyTime apply, got {other:?}"),
        }

        // 删除该 daily 条目后，星期一规则生效
        let doc = store.load().unwrap();
        let daily_index = doc.daily_time_rules()[0].0;
        store.delete_daily_time(daily_index).unwrap();
        runtime.cache_mut().invalidate();
        let plan = runtime.poll_due_apply_with_names(&clock, &all_names, None, |_| 0);
        match plan {
            crate::scheduler_runtime::PollOutcome::Apply(p) => {
                assert_eq!(p.scheme, "Beta");
                assert_eq!(p.kind, ScheduleRuleKind::Week { weekday: 0 });
                runtime.finish_apply(&clock, p, Ok(()));
            }
            other => panic!("expected Week apply, got {other:?}"),
        }
        assert_eq!(count_tmp_files(dir.path()), 0);
    }

    #[test]
    fn atomic_write_creates_missing_nested_parent_and_leaves_no_temp_files() {
        let dir = TempDir::new().unwrap();
        let nested = dir.path().join("a").join("b").join("c");
        let paths = SchedulePaths::new(
            nested.join("schedule.json"),
            nested.join("week_schedule.json"),
            nested.join("schemes"),
        );
        let store = ScheduleStore::new(paths.clone());

        store
            .add_daily_time(DailyTimeRule::at_time(
                "18:00",
                SchemeTarget::named("Evening"),
            ))
            .unwrap();
        assert!(paths.schedule_file.is_file());
        assert!(!paths.week_schedule_file.exists());
        assert_eq!(count_tmp_files(&nested), 0);

        // 覆盖写现有文件同样不残留临时文件
        store
            .update_daily_time(
                0,
                DailyTimeRule::at_time("18:30", SchemeTarget::named("Evening2")),
            )
            .unwrap();
        assert_eq!(read_json(&paths.schedule_file)[0]["time"], "18:30");
        assert_eq!(count_tmp_files(&nested), 0);
    }
}
