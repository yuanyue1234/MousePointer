//! Win32 鼠标方案应用、实时尺寸调整与恢复事务。
//!
//! 参考实现：`cursor_core/windows.py` 与 `rust/src/apply_model.rs`。
//!
//! # 架构与事务边界
//!
//! 一次方案应用 / 恢复分为三个严格阶段：
//! 1. **Pre（预检）**：角色合法性校验、获取跨进程共享锁、读取既有不确定状态、
//!    生成不可变内容寻址副本、读取当前注册表快照、写入/读取持久化备份。
//!    任意预检步骤失败均**不改动**注册表、系统鼠标句柄或不确定标志。
//! 2. **Mutation（变更）**：
//!    - **耐久顺序栅栏（Write-Ahead Uncertain）**：在首次写入任何注册表键之前，先原子持久化
//!      `cursor_state_uncertain = "true"`（`flush` + `sync_all` + 原子替换）；若栅栏落盘失败，
//!      在触碰注册表前直接安全中止。若随后在注册表半写入期间发生进程崩溃，重启后即可可靠识别
//!      不确定状态，不会误判为干净状态。
//!    - 写 `HKCU\Control Panel\Cursors`、通过 `SPI_SETCURSORS`（失败时回退至 `LoadImageW` +
//!      `SetSystemCursor`）刷新系统句柄、更新实时尺寸与广播 `WM_SETTINGCHANGE`、原子落盘
//!      `current_applied.json`。
//!    - 仅在全部变更与方案元数据提交完成后，才最后将 `cursor_state_uncertain` 清为 `"false"`。
//! 3. **Rollback（回滚）**：Mutation 任一步失败即用 `before` 快照写回注册表并刷新。
//!    - **关键不变量**：回滚成功仅恢复到执行前的系统状态，**绝不清除**先前已经存在的
//!      `cursor_state_uncertain = "true"`；仅当 `prior_uncertain == false` 且回滚完整成功时，
//!      才将本次预置的不确定标志清回 `"false"`（若清除写盘失败仍保守回报 `state_uncertain = true`）。
//!    - 仅当一次完整的方案应用或方案恢复**全部成功**时，才允许清除先前的 `cursor_state_uncertain`；
//!      仅改尺寸的 `set_system_cursor_size` 成功也不会清除方案级不确定状态。
//!    - 回滚自身任一步失败即保持 `cursor_state_uncertain = "true"` 并记录回滚错误。
//!
//! # 已知边界与注意事项
//!
//! ## 1. 共享锁（`cursor-apply.lock`）
//! - 锁文件路径与 Python 版本一致：`%APPDATA%\MouseCursorThemeBuilder\cursor-apply.lock`。
//! - Windows 下使用 `LockFileEx` 对字节区间 `[0, 1)` 加非阻塞排他锁（默认轮询超时 10s），
//!   与 Python `msvcrt.locking(fd, LK_NBLCK, 1)` 锁定的字节偏移和长度完全一致，支持
//!   Python/Rust 双端跨进程互斥。
//! - 局限：
//!   - 锁仅覆盖鼠标方案/备份/尺寸事务；若其他模块在锁外直接读写 `settings.json`，仍可能发生
//!     读-改-写竞争（与 Python `storage.update_setting` 行为一致）。
//!   - 进程异常崩溃时 OS 会自动释放句柄锁，但不会自动回滚半写入的注册表，因此必须依赖
//!     `cursor_state_uncertain` 与持久化 `cursor_backup.json` 进行后续显式恢复。
//!
//! ## 2. 不可变资源（`applied_cursors/files/{sha256}{ext}`）
//! - 应用或备份时，所有存在的鼠标文件均按 SHA-256 内容寻址复制到
//!   `applied_cursors/files/{sha256}{ext}`（扩展名统一小写，无扩展名默认 `.cur`）。
//! - 先流式写入同目录临时文件并计算摘要，再回读临时文件二次校验摘要，最后原子替换；
//!   若目标已存在则校验其字节大小与 SHA-256，发现篡改/损坏即在 Pre 阶段安全失败。
//! - 局限：
//!   - 不自动垃圾回收未引用副本（与 Python 一致，避免误删仍被 Windows、旧备份或其它
//!     配置引用的文件）。
//!   - 本模块将 `.cur`/`.ani` 视为不可变字节流，不重复做格式语义校验（应由 `cursor_codec`
//!     在上游校验）。
//!
//! ## 3. 持续备份兼容（`cursor_backup.json` & `current_applied.json`）
//! - 完整兼容 Python 落盘格式：`saved_at`、`values[name] = { value, type, original_value? }`，
//!   数值类型沿用 Win32 常量（`REG_SZ=1`, `REG_EXPAND_SZ=2`, `REG_DWORD=4`），容忍 UTF-8 BOM、
//!   缺省 `type`（按 `REG_EXPAND_SZ` 处理）、缺省 `saved_at` 及未来扩展字段。
//! - 写备份时按 Python 语义稳定化：存在的文件复制到不可变目录并保留 `original_value`；
//!   失效/缺失路径回退到 Windows 默认指针文件并记录 `original_value`。
//! - `apply_cursor_scheme(..., backup = false)`（如重置为 Windows 默认）在备份文件已存在时
//!   **不会**覆盖用户原始备份；仅在备份不存在或 `backup = true` 时才写入。
//!
//! ## 4. 尺寸不足之处（Cursor Size Limitations）
//! - **未公开 SPI 常量**：实时改尺寸依赖 Windows 10 1903+ 未公开动作
//!   `SPI_SETCURSORBASESIZE = 0x2029`（将像素值直接按指针值传入 `pvParam`），旧系统或非标
//!   Shell 可能不响应或返回失败。
//! - **离散步进与 DPI 限制**：尺寸被钳位在 `[32, 256]` 且按 16px 步进四舍五入（ties-to-even，
//!   共 15 档 `Accessibility\CursorSize = 1..=15`）。`CursorBaseSize` 为 96 DPI 逻辑基准，
//!   实际屏幕像素还会叠加显示器缩放；本模块不会为低分辨率 `.cur`/`.ani` 重新栅格化高分帧。
//! - **辅助功能键未纳入 `cursor_backup.json` Schema**：为保持与 Python `cursor_backup.json`
//!   格式兼容，备份文件仅记录 `HKCU\Control Panel\Cursors`；虽然事务内回滚会尽量还原
//!   `HKCU\Software\Microsoft\Accessibility\CursorSize`，但跨重启从旧备份恢复时仍需按
//!   `CursorBaseSize` 推算 `CursorSize` 档位。
//! - **多步写入非原子**：实时尺寸涉及注册表双键 + `SPI_SETCURSORBASESIZE` + 双区域广播，
//!   若 SPI 在写键后失败，只能靠回滚补偿；且 `SPI_SETCURSORS` 失败回退到 `SetSystemCursor`
//!   时若中途失败，前序已替换句柄无法原子撤销，必须依赖回滚或标记 `Uncertain`。

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::env;
use std::error::Error;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

// ---------------------------------------------------------------------------
// 常量与 17 个受管鼠标角色
// ---------------------------------------------------------------------------

pub const CURSORS_REG_PATH: &str = r"Control Panel\Cursors";
pub const ACCESSIBILITY_REG_PATH: &str = r"Software\Microsoft\Accessibility";
pub const ACCESSIBILITY_BROADCAST_AREA: &str = r"SOFTWARE\Microsoft\Accessibility";

pub const REG_SZ: u32 = 1;
pub const REG_EXPAND_SZ: u32 = 2;
pub const REG_DWORD: u32 = 4;

pub const MIN_CURSOR_SIZE: u32 = 1;
pub const MAX_CURSOR_SIZE: u32 = 256;
pub const CURSOR_SIZE_STEP: u32 = 16;
const CURSOR_SIZE_LEVEL_BASE: u32 = 32;
pub const DEFAULT_CURSOR_SIZE: u32 = 48;
pub const DEFAULT_BROADCAST_TIMEOUT_MS: u32 = 120;
pub const DEFAULT_LOCK_TIMEOUT: Duration = Duration::from_secs(10);

pub const SETTING_CURRENT_SCHEME: &str = "current_scheme";
pub const SETTING_CURRENT_APPLIED_ROOT: &str = "current_applied_root";
pub const SETTING_CURSOR_STATE_UNCERTAIN: &str = "cursor_state_uncertain";

/// 单个 Windows 鼠标指针角色的完整元数据。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CursorRole {
    pub reg_name: &'static str,
    pub label: &'static str,
    pub file_stem: &'static str,
    pub default_file: &'static str,
    pub system_cursor_id: u32,
}

impl CursorRole {
    const fn new(
        reg_name: &'static str,
        label: &'static str,
        file_stem: &'static str,
        default_file: &'static str,
        system_cursor_id: u32,
    ) -> Self {
        Self {
            reg_name,
            label,
            file_stem,
            default_file,
            system_cursor_id,
        }
    }
}

/// 与 `cursor_core/cursors.py::CURSOR_ROLES` 及 `windows.py::SYSTEM_CURSOR_IDS` 严格一致的 17 个角色。
pub const CURSOR_ROLES: [CursorRole; 17] = [
    CursorRole::new("Arrow", "正常选择", "arrow", "aero_arrow.cur", 32512),
    CursorRole::new("Help", "帮助选择", "help", "aero_helpsel.cur", 32651),
    CursorRole::new(
        "AppStarting",
        "后台运行",
        "app_starting",
        "aero_working.ani",
        32650,
    ),
    CursorRole::new("Wait", "忙", "wait", "aero_busy.ani", 32514),
    CursorRole::new("Crosshair", "精确选择", "crosshair", "cross_r.cur", 32515),
    CursorRole::new("IBeam", "文本选择", "ibeam", "beam_r.cur", 32513),
    CursorRole::new("NWPen", "手写", "nw_pen", "aero_pen.cur", 32631),
    CursorRole::new("No", "不可用", "no", "aero_unavail.cur", 32648),
    CursorRole::new("SizeNS", "垂直调整大小", "size_ns", "aero_ns.cur", 32645),
    CursorRole::new("SizeWE", "水平调整大小", "size_we", "aero_ew.cur", 32644),
    CursorRole::new(
        "SizeNWSE",
        "沿对角线调整大小 1",
        "size_nwse",
        "aero_nwse.cur",
        32642,
    ),
    CursorRole::new(
        "SizeNESW",
        "沿对角线调整大小 2",
        "size_nesw",
        "aero_nesw.cur",
        32643,
    ),
    CursorRole::new("SizeAll", "移动", "size_all", "aero_move.cur", 32646),
    CursorRole::new("UpArrow", "候选", "up_arrow", "aero_up.cur", 32516),
    CursorRole::new("Hand", "链接选择", "hand", "aero_link.cur", 32649),
    CursorRole::new("Pin", "位置选择", "pin", "aero_pin.cur", 32671),
    CursorRole::new("Person", "个人选择", "person", "aero_person.cur", 32672),
];

pub fn find_role(reg_name: &str) -> Option<&'static CursorRole> {
    CURSOR_ROLES.iter().find(|role| role.reg_name == reg_name)
}

pub fn is_known_role(reg_name: &str) -> bool {
    find_role(reg_name).is_some()
}

/// 返回受管的全部 `Control Panel\Cursors` 值名（方案名、Scheme Source、CursorBaseSize + 17 角色）。
pub fn managed_registry_names() -> Vec<&'static str> {
    let mut names = Vec::with_capacity(3 + CURSOR_ROLES.len());
    names.push("");
    names.push("Scheme Source");
    names.push("CursorBaseSize");
    for role in &CURSOR_ROLES {
        names.push(role.reg_name);
    }
    names
}

/// 保留 `CursorBaseSize` 的实际像素值，只限制到 Windows 支持的范围。
pub fn normalize_cursor_size(pixels: Option<u32>, fallback: u32) -> u32 {
    let raw = pixels.unwrap_or(fallback);
    raw.clamp(MIN_CURSOR_SIZE, MAX_CURSOR_SIZE)
}

/// 将像素尺寸映射为 `Software\Microsoft\Accessibility\CursorSize` 的 1..=15 档位。
pub fn cursor_size_level(pixels: Option<u32>) -> u32 {
    let size = normalize_cursor_size(pixels, DEFAULT_CURSOR_SIZE);
    if size <= CURSOR_SIZE_LEVEL_BASE {
        1
    } else if size >= MAX_CURSOR_SIZE {
        15
    } else {
        (((size - CURSOR_SIZE_LEVEL_BASE + CURSOR_SIZE_STEP / 2) / CURSOR_SIZE_STEP) + 1)
            .clamp(1, 15)
    }
}

// ---------------------------------------------------------------------------
// 路径配置与持久化 Schema（与 Python 100% 兼容）
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CursorStoragePaths {
    pub app_data: PathBuf,
    pub backup_file: PathBuf,
    pub applied_cursor_root: PathBuf,
    pub applied_state_file: PathBuf,
    pub lock_file: PathBuf,
    pub settings_file: PathBuf,
}

impl CursorStoragePaths {
    pub fn from_app_data(app_data: impl Into<PathBuf>) -> Self {
        let app_data = app_data.into();
        Self {
            backup_file: app_data.join("cursor_backup.json"),
            applied_cursor_root: app_data.join("applied_cursors"),
            applied_state_file: app_data.join("current_applied.json"),
            lock_file: app_data.join("cursor-apply.lock"),
            settings_file: app_data.join("settings.json"),
            app_data,
        }
    }

    pub fn default_from_env() -> io::Result<Self> {
        let base = env::var_os("APPDATA")
            .or_else(|| env::var_os("USERPROFILE"))
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "找不到用户配置目录"))?;
        Ok(Self::from_app_data(
            PathBuf::from(base).join("MouseCursorThemeBuilder"),
        ))
    }

    pub fn immutable_files_dir(&self) -> PathBuf {
        self.applied_cursor_root.join("files")
    }
}

/// 注册表值载荷（兼容 `cursor_backup.json` 中字符串与 DWORD 整数混合结构）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum RegValueData {
    Dword(u32),
    String(String),
}

impl RegValueData {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            RegValueData::String(s) => Some(s.as_str()),
            RegValueData::Dword(_) => None,
        }
    }

    pub fn as_u32(&self) -> Option<u32> {
        match self {
            RegValueData::Dword(n) => Some(*n),
            RegValueData::String(s) => s.trim().parse::<u32>().ok(),
        }
    }
}

fn default_reg_expand_sz() -> u32 {
    REG_EXPAND_SZ
}

fn deserialize_reg_value_data<'de, D>(deserializer: D) -> Result<RegValueData, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let val = serde_json::Value::deserialize(deserializer)?;
    match val {
        serde_json::Value::Null => Ok(RegValueData::String(String::new())),
        serde_json::Value::String(s) => Ok(RegValueData::String(s)),
        serde_json::Value::Number(num) => {
            if let Some(n) = num.as_u64().and_then(|v| u32::try_from(v).ok()) {
                Ok(RegValueData::Dword(n))
            } else {
                Err(serde::de::Error::custom(format!(
                    "注册表数值超出 u32 范围：{num}"
                )))
            }
        }
        other => Err(serde::de::Error::custom(format!(
            "不支持的注册表值类型：{other}"
        ))),
    }
}

fn default_empty_reg_value() -> RegValueData {
    RegValueData::String(String::new())
}

/// `cursor_backup.json` 中单个 `values[name]` 条目。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegValueEntry {
    #[serde(
        default = "default_empty_reg_value",
        deserialize_with = "deserialize_reg_value_data"
    )]
    pub value: RegValueData,
    #[serde(rename = "type", default = "default_reg_expand_sz")]
    pub reg_type: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_value: Option<String>,
}

impl RegValueEntry {
    pub fn sz(value: impl Into<String>) -> Self {
        Self {
            value: RegValueData::String(value.into()),
            reg_type: REG_SZ,
            original_value: None,
        }
    }

    pub fn expand_sz(value: impl Into<String>) -> Self {
        Self {
            value: RegValueData::String(value.into()),
            reg_type: REG_EXPAND_SZ,
            original_value: None,
        }
    }

    pub fn dword(value: u32) -> Self {
        Self {
            value: RegValueData::Dword(value),
            reg_type: REG_DWORD,
            original_value: None,
        }
    }

    /// 预检条目值与 `reg_type` 是否匹配，避免写注册表写到一半才报错。
    pub fn validate(&self, name: &str) -> Result<(), String> {
        match self.reg_type {
            REG_DWORD => {
                if self.value.as_u32().is_none() {
                    return Err(format!(
                        "备份项 `{name}` 声明为 REG_DWORD，但值无法解析为 u32"
                    ));
                }
            }
            REG_SZ | REG_EXPAND_SZ => {
                if self.value.as_str().is_none() {
                    return Err(format!(
                        "备份项 `{name}` 声明为字符串类型({})，但值不是字符串",
                        self.reg_type
                    ));
                }
            }
            other => {
                return Err(format!(
                    "备份项 `{name}` 使用了不受支持的注册表类型：{other}"
                ));
            }
        }
        Ok(())
    }
}

/// 持久化备份文件 `cursor_backup.json` 的 Schema。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CursorSchemeBackup {
    #[serde(default)]
    pub saved_at: String,
    pub values: BTreeMap<String, RegValueEntry>,
}

/// 当前已应用状态文件 `current_applied.json` 的 Schema。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppliedCursorState {
    #[serde(default)]
    pub theme: String,
    #[serde(default)]
    pub files: BTreeMap<String, String>,
    #[serde(default = "default_cursor_size_fn")]
    pub cursor_size_pixels: u32,
    #[serde(default)]
    pub applied_at: String,
    #[serde(default)]
    pub apply_generation: String,
    #[serde(default)]
    pub restored: bool,
}

fn default_cursor_size_fn() -> u32 {
    DEFAULT_CURSOR_SIZE
}

// ---------------------------------------------------------------------------
// 事务选项、结果与结构化错误
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ApplyOptions {
    pub backup: bool,
    pub cursor_size_pixels: Option<u32>,
    pub lock_timeout: Duration,
}

impl Default for ApplyOptions {
    fn default() -> Self {
        Self {
            backup: true,
            cursor_size_pixels: None,
            lock_timeout: DEFAULT_LOCK_TIMEOUT,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RestoreOptions {
    pub preserve_global_size: bool,
    pub lock_timeout: Duration,
}

impl Default for RestoreOptions {
    fn default() -> Self {
        Self {
            preserve_global_size: false,
            lock_timeout: DEFAULT_LOCK_TIMEOUT,
        }
    }
}

pub struct SetSizeOptions<'a> {
    pub expected_token: Option<&'a str>,
    pub cancel: Option<&'a AtomicBool>,
    pub lock_timeout: Duration,
}

impl Default for SetSizeOptions<'_> {
    fn default() -> Self {
        Self {
            expected_token: None,
            cancel: None,
            lock_timeout: DEFAULT_LOCK_TIMEOUT,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApplyReport {
    pub theme_name: String,
    pub cursor_size_pixels: u32,
    pub effective_files: BTreeMap<String, String>,
    pub backup_written: bool,
    pub apply_generation: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoreReport {
    pub theme_name: String,
    pub cursor_size_pixels: u32,
    pub restored_files: BTreeMap<String, String>,
    pub apply_generation: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApplyPhase {
    Validate,
    Lock,
    LoadState,
    StageAssets,
    Snapshot,
    LoadBackup,
    WriteBackup,
    MarkUncertain,
    WriteRegistry,
    RefreshSystem,
    WriteAppliedState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RollbackOutcome {
    NotNeeded,
    Succeeded,
    Failed(String),
}

#[derive(Debug)]
pub struct ApplyError {
    pub phase: ApplyPhase,
    pub message: String,
    pub rollback: RollbackOutcome,
    pub state_uncertain: bool,
    pub source: Option<io::Error>,
}

impl ApplyError {
    fn pre(
        phase: ApplyPhase,
        message: impl Into<String>,
        state_uncertain: bool,
        source: Option<io::Error>,
    ) -> Self {
        Self {
            phase,
            message: message.into(),
            rollback: RollbackOutcome::NotNeeded,
            state_uncertain,
            source,
        }
    }

    fn mutation(
        phase: ApplyPhase,
        message: impl Into<String>,
        rollback: RollbackOutcome,
        state_uncertain: bool,
        source: Option<io::Error>,
    ) -> Self {
        Self {
            phase,
            message: message.into(),
            rollback,
            state_uncertain,
            source,
        }
    }
}

impl fmt::Display for ApplyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{:?}] {}", self.phase, self.message)?;
        match &self.rollback {
            RollbackOutcome::NotNeeded => {}
            RollbackOutcome::Succeeded => {
                write!(f, "（已回滚，uncertain={}）", self.state_uncertain)?
            }
            RollbackOutcome::Failed(err) => {
                write!(f, "（回滚失败：{err}；状态已标记为不确定）")?;
            }
        }
        Ok(())
    }
}

impl Error for ApplyError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.source
            .as_ref()
            .map(|err| err as &(dyn Error + 'static))
    }
}

// ---------------------------------------------------------------------------
// 平台抽象 Trait（生产走 Win32，测试全走 Mock，绝不触碰宿主注册表/鼠标）
// ---------------------------------------------------------------------------

pub trait CursorRegistry {
    fn read_cursor_scheme(&self) -> io::Result<BTreeMap<String, RegValueEntry>>;
    fn write_cursor_values(
        &self,
        values: &BTreeMap<String, RegValueEntry>,
        clear_missing: bool,
    ) -> io::Result<()>;
    fn read_cursor_base_size(&self) -> io::Result<Option<u32>>;
    fn write_cursor_base_size(&self, pixels: u32) -> io::Result<()>;
    fn delete_cursor_base_size(&self) -> io::Result<()>;
    fn read_accessibility_cursor_size(&self) -> io::Result<Option<u32>>;
    fn write_accessibility_cursor_size(&self, level: u32) -> io::Result<()>;
    fn delete_accessibility_cursor_size(&self) -> io::Result<()>;
}

pub trait CursorSystemApi {
    /// 调用 `SystemParametersInfoW(SPI_SETCURSORS, ...)`，返回 `true` 表示系统已直接重载。
    fn reload_cursors_with_spi(&self) -> io::Result<bool>;
    /// 仅在 Windows 无法重载时，按系统默认尺寸加载角色。
    fn set_system_cursors_from_paths(
        &self,
        role_paths: &[(&'static CursorRole, PathBuf)],
        target_size: Option<u32>,
    ) -> io::Result<()>;
    /// 调用 `SystemParametersInfoW(SPI_SETCURSORBASESIZE, 0, pixels, ...)` 实时生效逻辑像素尺寸。
    fn set_cursor_base_size_spi(&self, pixels: u32) -> io::Result<()>;
    /// 广播 `WM_SETTINGCHANGE`（允许超时忽略，与 `windows.py` 一致）。
    fn broadcast_setting_change(&self, area: &str, timeout_ms: u32);
    /// 展开 Windows 环境变量（如 `%SystemRoot%\Cursors\aero_arrow.cur`）。
    fn expand_env_vars(&self, raw: &str) -> String;
    /// 返回指定角色的 Windows 默认指针文件路径（若文件存在）。
    fn default_cursor_path(&self, role: &'static CursorRole) -> Option<PathBuf>;
}

pub trait ApplyLockProvider {
    type Guard;
    fn acquire(&self, lock_path: &Path, timeout: Duration) -> io::Result<Self::Guard>;
}

pub trait CursorStateStore {
    fn is_cursor_state_uncertain(&self) -> io::Result<bool>;
    fn set_setting(&self, key: &str, value: &str) -> io::Result<()>;
    fn log_error(&self, context: &str, detail: &str);
}

// ---------------------------------------------------------------------------
// 内部快照（用于回滚）
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct SystemSnapshot {
    scheme_values: BTreeMap<String, RegValueEntry>,
    accessibility_cursor_size: Option<u32>,
}

impl SystemSnapshot {
    fn had_cursor_base_size(&self) -> bool {
        self.scheme_values.contains_key("CursorBaseSize")
    }

    fn normalized_cursor_size(&self) -> u32 {
        let raw = self
            .scheme_values
            .get("CursorBaseSize")
            .and_then(|entry| entry.value.as_u32());
        normalize_cursor_size(raw, DEFAULT_CURSOR_SIZE)
    }
}

// ---------------------------------------------------------------------------
// 核心事务服务
// ---------------------------------------------------------------------------

pub struct CursorApplyService<R, A, L, S> {
    paths: CursorStoragePaths,
    registry: R,
    system: A,
    lock: L,
    state: S,
}

impl<R, A, L, S> CursorApplyService<R, A, L, S>
where
    R: CursorRegistry,
    A: CursorSystemApi,
    L: ApplyLockProvider,
    S: CursorStateStore,
{
    pub fn new(paths: CursorStoragePaths, registry: R, system: A, lock: L, state: S) -> Self {
        Self {
            paths,
            registry,
            system,
            lock,
            state,
        }
    }

    pub fn paths(&self) -> &CursorStoragePaths {
        &self.paths
    }

    pub fn registry(&self) -> &R {
        &self.registry
    }

    pub fn system(&self) -> &A {
        &self.system
    }

    pub fn state(&self) -> &S {
        &self.state
    }

    /// 获取当前受管角色对应的 Windows 默认指针文件映射。
    pub fn default_cursor_scheme_files(&self) -> BTreeMap<String, PathBuf> {
        let mut files = BTreeMap::new();
        for role in &CURSOR_ROLES {
            if let Some(path) = self.system.default_cursor_path(role)
                && path.is_file()
            {
                files.insert(role.reg_name.to_owned(), path);
            }
        }
        files
    }

    /// 读取当前系统鼠标基准大小；不存在或读取失败时返回 `DEFAULT_CURSOR_SIZE`（48）。
    pub fn get_current_cursor_size(&self) -> u32 {
        match self.registry.read_cursor_base_size() {
            Ok(Some(size)) => normalize_cursor_size(Some(size), DEFAULT_CURSOR_SIZE),
            _ => DEFAULT_CURSOR_SIZE,
        }
    }

    /// 读取当前 `HKCU\Control Panel\Cursors` 快照（兼容 Python `current_cursor_scheme_data`）。
    pub fn current_cursor_scheme_data(&self) -> io::Result<CursorSchemeBackup> {
        let values = self.registry.read_cursor_scheme()?;
        Ok(CursorSchemeBackup {
            saved_at: current_iso_timestamp(),
            values,
        })
    }

    /// 计算当前方案身份令牌：排除 `CursorBaseSize`，叠加 `current_applied.json` 中的 `apply_generation`。
    /// 仅改尺寸会保留该令牌；任何整套方案应用/恢复都会更换 `apply_generation`。
    pub fn cursor_scheme_token(&self) -> io::Result<String> {
        let mut values = self.registry.read_cursor_scheme()?;
        values.remove("CursorBaseSize");
        let generation = self
            .read_applied_state_opt()?
            .map(|state| state.apply_generation)
            .unwrap_or_default();

        #[derive(Serialize)]
        struct TokenIdentity<'a> {
            generation: &'a str,
            values: &'a BTreeMap<String, RegValueEntry>,
        }

        let canonical = serde_json::to_vec(&TokenIdentity {
            generation: &generation,
            values: &values,
        })
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
        Ok(sha256_hex(&canonical))
    }

    /// 在共享锁保护下备份当前系统鼠标方案。
    pub fn backup_current_cursor_scheme(&self, lock_timeout: Duration) -> Result<(), ApplyError> {
        let _guard = self.acquire_lock(lock_timeout, self.peek_prior_uncertain())?;
        let prior_uncertain = self.read_prior_uncertain_pre()?;
        if prior_uncertain {
            return Err(ApplyError::pre(
                ApplyPhase::WriteBackup,
                "请先恢复 Windows 鼠标方案再创建备份",
                true,
                None,
            ));
        }
        let current = self.current_cursor_scheme_data().map_err(|err| {
            ApplyError::pre(
                ApplyPhase::Snapshot,
                format!("读取当前鼠标方案失败：{err}"),
                prior_uncertain,
                Some(err),
            )
        })?;
        self.write_backup(&current, prior_uncertain)
    }

    /// 将指定鼠标方案应用到 Windows 注册表并刷新系统指针。
    ///
    /// - Pre 阶段任意失败均不改动注册表，也不修改先前的 `cursor_state_uncertain`。
    /// - Mutation 阶段失败触发自动回滚；回滚成功保留 `prior_uncertain`，回滚失败强制标为不确定。
    /// - 仅在完整成功时将 `cursor_state_uncertain` 清为 `"false"` 并提交 `current_scheme`。
    pub fn apply_cursor_scheme(
        &self,
        theme_name: &str,
        cursor_files: &BTreeMap<String, PathBuf>,
        options: ApplyOptions,
    ) -> Result<ApplyReport, ApplyError> {
        // Pre 1: 校验未知角色（无需持锁）
        let unknown: Vec<&str> = cursor_files
            .keys()
            .map(String::as_str)
            .filter(|name| !is_known_role(name))
            .collect();
        if !unknown.is_empty() {
            let prior_uncertain = self.peek_prior_uncertain();
            return Err(ApplyError::pre(
                ApplyPhase::Validate,
                format!("鼠标方案包含未知角色：{}", unknown.join(", ")),
                prior_uncertain,
                None,
            ));
        }

        // Pre 2: 获取跨进程共享锁
        let prior_uncertain_hint = self.peek_prior_uncertain();
        let _guard = self.acquire_lock(options.lock_timeout, prior_uncertain_hint)?;

        // Pre 3: 在锁内准确读取既有不确定状态（读取失败则安全中止）
        let prior_uncertain = self.read_prior_uncertain_pre()?;

        // Pre 4: 生成不可变内容寻址副本（任一文件缺失或缓存副本校验失败均在此安全失败）
        let mut stable_files = BTreeMap::new();
        for (reg_name, source_path) in cursor_files {
            let stable = self.stable_cursor_copy(source_path).map_err(|err| {
                ApplyError::pre(
                    ApplyPhase::StageAssets,
                    format!("准备不可变鼠标副本失败（{reg_name}）：{err}"),
                    prior_uncertain,
                    Some(err),
                )
            })?;
            stable_files.insert(reg_name.clone(), stable.to_string_lossy().into_owned());
        }

        // Pre 5: 读取变更前系统快照
        let before = self.capture_snapshot(prior_uncertain)?;

        // Pre 6: 按需写入持久化备份（不覆盖已有备份，除非显式要求 backup=true）
        let backup_written =
            if !prior_uncertain && (options.backup || !self.paths.backup_file.exists()) {
                let backup_data = CursorSchemeBackup {
                    saved_at: current_iso_timestamp(),
                    values: before.scheme_values.clone(),
                };
                self.write_backup(&backup_data, prior_uncertain)?;
                true
            } else {
                false
            };

        let size_to_apply =
            normalize_cursor_size(options.cursor_size_pixels, before.normalized_cursor_size());

        let mut effective_files = BTreeMap::new();
        for role in &CURSOR_ROLES {
            let target = if let Some(path) = stable_files.get(role.reg_name) {
                path.clone()
            } else if let Some(default_path) = self.system.default_cursor_path(role) {
                default_path.to_string_lossy().into_owned()
            } else {
                String::new()
            };
            effective_files.insert(role.reg_name.to_owned(), target);
        }

        let mut target_values = BTreeMap::new();
        target_values.insert(String::new(), RegValueEntry::sz(theme_name));
        target_values.insert("Scheme Source".to_owned(), RegValueEntry::dword(2));
        target_values.insert(
            "CursorBaseSize".to_owned(),
            RegValueEntry::dword(size_to_apply),
        );
        for role in &CURSOR_ROLES {
            target_values.insert(
                role.reg_name.to_owned(),
                RegValueEntry::expand_sz(effective_files[role.reg_name].clone()),
            );
        }

        // Mutation 阶段：先持久化 uncertain=true 栅栏，再写注册表/刷新/落盘状态；任一步失败立即回滚
        let generation = self.execute_scheme_mutation(
            &before,
            prior_uncertain,
            &target_values,
            (size_to_apply, true),
            theme_name,
            &effective_files,
            false,
            "应用鼠标方案失败且回滚未完成",
        )?;

        // 完整成功：先提交方案元数据，最后才清除 uncertain 标志作为提交点
        self.set_setting_best_effort(SETTING_CURRENT_SCHEME, theme_name);
        self.set_setting_best_effort(
            SETTING_CURRENT_APPLIED_ROOT,
            &self.paths.immutable_files_dir().to_string_lossy(),
        );
        self.set_uncertain_best_effort(false);

        Ok(ApplyReport {
            theme_name: theme_name.to_owned(),
            cursor_size_pixels: size_to_apply,
            effective_files,
            backup_written,
            apply_generation: generation,
        })
    }

    /// 从持久化备份 `cursor_backup.json` 恢复鼠标方案。
    pub fn restore_cursor_backup(
        &self,
        options: RestoreOptions,
    ) -> Result<RestoreReport, ApplyError> {
        let prior_uncertain_hint = self.peek_prior_uncertain();
        if !self.paths.backup_file.exists() {
            return Err(ApplyError::pre(
                ApplyPhase::LoadBackup,
                "还没有可恢复的鼠标方案备份。",
                prior_uncertain_hint,
                None,
            ));
        }

        let _guard = self.acquire_lock(options.lock_timeout, prior_uncertain_hint)?;
        let prior_uncertain = self.read_prior_uncertain_pre()?;

        // Pre: 锁内重新读取并完整校验备份文件
        let mut backup = self.load_and_validate_backup(prior_uncertain)?;

        // Pre: 读取当前系统快照（用于失败回滚）
        let before = self.capture_snapshot(prior_uncertain)?;

        if options.preserve_global_size {
            backup.values.insert(
                "CursorBaseSize".into(),
                RegValueEntry::dword(before.normalized_cursor_size()),
            );
        }
        let mut restored_files = BTreeMap::new();
        for role in &CURSOR_ROLES {
            if let Some(entry) = backup.values.get(role.reg_name)
                && let Some(path) = entry.value.as_str()
                && !path.is_empty()
            {
                restored_files.insert(role.reg_name.to_owned(), path.to_owned());
            }
        }

        let restored_size = normalize_cursor_size(
            backup
                .values
                .get("CursorBaseSize")
                .and_then(|entry| entry.value.as_u32()),
            before.normalized_cursor_size(),
        );
        let restored_name = backup
            .values
            .get("")
            .and_then(|entry| entry.value.as_str())
            .unwrap_or("")
            .to_owned();
        let write_cursor_key = backup.values.contains_key("CursorBaseSize");

        // Mutation 阶段：先落盘 uncertain=true 栅栏，再写注册表/刷新/落盘状态
        let generation = self.execute_scheme_mutation(
            &before,
            prior_uncertain,
            &backup.values,
            (restored_size, write_cursor_key),
            &restored_name,
            &restored_files,
            true,
            "恢复鼠标方案失败且回滚未完成",
        )?;

        // 完整恢复成功：先提交方案名，最后才清除 uncertain 标志
        self.set_setting_best_effort(SETTING_CURRENT_SCHEME, &restored_name);
        self.set_uncertain_best_effort(false);

        Ok(RestoreReport {
            theme_name: restored_name,
            cursor_size_pixels: restored_size,
            restored_files,
            apply_generation: generation,
        })
    }

    /// 重置为 Windows 默认指针方案，保留用户原有的 `cursor_backup.json`（`backup = false`）。
    pub fn reset_to_default_cursor_scheme(
        &self,
        lock_timeout: Duration,
    ) -> Result<ApplyReport, ApplyError> {
        let defaults = self.default_cursor_scheme_files();
        if defaults.is_empty() {
            return Err(ApplyError::pre(
                ApplyPhase::Validate,
                "未找到 Windows 默认鼠标指针文件。",
                self.peek_prior_uncertain(),
                None,
            ));
        }
        self.apply_cursor_scheme(
            "Windows 默认",
            &defaults,
            ApplyOptions {
                backup: false,
                cursor_size_pixels: None,
                lock_timeout,
            },
        )
    }

    /// 实时调整系统鼠标大小。
    ///
    /// - 持锁前与持锁后双重检查 `cancel` 与 `expected_token`，避免过时请求覆盖新方案。
    /// - 失败时回滚到之前的尺寸；若回滚也失败则标为不确定。
    /// - **注意**：仅调整尺寸并未重放 17 个鼠标角色，因此即便成功也不会清除先前已存在的
    ///   `cursor_state_uncertain = "true"`。
    pub fn set_system_cursor_size(
        &self,
        pixels: u32,
        options: SetSizeOptions<'_>,
    ) -> Result<bool, ApplyError> {
        if options
            .cancel
            .is_some_and(|flag| flag.load(Ordering::Acquire))
        {
            return Ok(false);
        }

        let prior_uncertain_hint = self.peek_prior_uncertain();
        let _guard = self.acquire_lock(options.lock_timeout, prior_uncertain_hint)?;

        if let Some(expected) = options.expected_token {
            let current = self.cursor_scheme_token().map_err(|err| {
                ApplyError::pre(
                    ApplyPhase::Snapshot,
                    format!("计算当前鼠标方案令牌失败：{err}"),
                    prior_uncertain_hint,
                    Some(err),
                )
            })?;
            if current != expected {
                return Ok(false);
            }
        }
        if options
            .cancel
            .is_some_and(|flag| flag.load(Ordering::Acquire))
        {
            return Ok(false);
        }

        let prior_uncertain = self.read_prior_uncertain_pre()?;
        let previous_base_size = self.registry.read_cursor_base_size().ok().flatten();
        let previous_size = normalize_cursor_size(previous_base_size, DEFAULT_CURSOR_SIZE);
        let previous_accessibility = self
            .registry
            .read_accessibility_cursor_size()
            .ok()
            .flatten();

        // 耐久顺序栅栏：修改 CursorBaseSize / Accessibility\CursorSize 前先持久化 uncertain=true
        self.arm_uncertain_before_mutation(prior_uncertain)?;

        let applied_size = match self.apply_cursor_size_live(pixels, true) {
            Ok(applied) => applied,
            Err(err) => {
                let rollback_res = self.rollback_size(
                    previous_size,
                    previous_base_size.is_some(),
                    previous_accessibility,
                );
                return match rollback_res {
                    Ok(()) => {
                        // 不变量：回滚成功绝不清除先前不确定状态；清除失败时保守回报 uncertain=true
                        let final_uncertain =
                            self.finalize_uncertain_after_rollback(prior_uncertain);
                        Err(ApplyError::mutation(
                            ApplyPhase::RefreshSystem,
                            format!("实时调整鼠标大小失败：{err}"),
                            RollbackOutcome::Succeeded,
                            final_uncertain,
                            Some(err),
                        ))
                    }
                    Err(rb_err) => {
                        self.set_uncertain_best_effort(true);
                        self.state
                            .log_error("实时调整鼠标大小失败且回滚未完成", &rb_err.to_string());
                        Err(ApplyError::mutation(
                            ApplyPhase::RefreshSystem,
                            format!("实时调整鼠标大小失败：{err}"),
                            RollbackOutcome::Failed(rb_err.to_string()),
                            true,
                            Some(err),
                        ))
                    }
                };
            }
        };

        self.update_applied_state_size_best_effort(applied_size);
        // 仅改尺寸不会修复半写入的方案角色，因此若先前为 uncertain 必须保持 true
        if !prior_uncertain {
            self.set_uncertain_best_effort(false);
        }
        Ok(true)
    }

    /// 刷新系统鼠标参数：先 `SPI_SETCURSORS`，失败则回退到 `SetSystemCursor`，最后应用尺寸或广播。
    pub fn refresh_mouse_parameters(&self, cursor_size_pixels: Option<u32>) -> io::Result<()> {
        self.refresh_mouse_parameters_internal(cursor_size_pixels.map(|px| (px, true)))
    }

    /// 将快照中的鼠标文件稳定化到不可变目录（供测试和外部迁移工具复用）。
    pub fn stabilize_scheme_data(
        &self,
        data: &CursorSchemeBackup,
    ) -> io::Result<CursorSchemeBackup> {
        let mut stable = data.clone();
        for role in &CURSOR_ROLES {
            let Some(item) = stable.values.get_mut(role.reg_name) else {
                continue;
            };
            let raw_value = item.value.as_str().unwrap_or("").to_owned();
            let expanded = if raw_value.is_empty() {
                None
            } else {
                Some(PathBuf::from(self.system.expand_env_vars(&raw_value)))
            };
            if let Some(source) = expanded.filter(|p| p.is_file()) {
                let copy = self.stable_cursor_copy(&source)?;
                item.original_value = Some(raw_value);
                item.value = RegValueData::String(copy.to_string_lossy().into_owned());
            } else if let Some(default_path) = self.system.default_cursor_path(role) {
                item.original_value = Some(raw_value);
                item.value = RegValueData::String(default_path.to_string_lossy().into_owned());
            }
        }
        Ok(stable)
    }

    // -----------------------------------------------------------------------
    // 内部辅助
    // -----------------------------------------------------------------------

    fn peek_prior_uncertain(&self) -> bool {
        self.state.is_cursor_state_uncertain().unwrap_or(true)
    }

    fn read_prior_uncertain_pre(&self) -> Result<bool, ApplyError> {
        self.state.is_cursor_state_uncertain().map_err(|err| {
            ApplyError::pre(
                ApplyPhase::LoadState,
                format!("无法安全读取鼠标状态标志：{err}"),
                true,
                Some(err),
            )
        })
    }

    fn acquire_lock(
        &self,
        timeout: Duration,
        prior_uncertain: bool,
    ) -> Result<L::Guard, ApplyError> {
        self.lock
            .acquire(&self.paths.lock_file, timeout)
            .map_err(|err| {
                ApplyError::pre(
                    ApplyPhase::Lock,
                    format!("获取鼠标方案共享锁失败：{err}"),
                    prior_uncertain,
                    Some(err),
                )
            })
    }

    fn capture_snapshot(&self, prior_uncertain: bool) -> Result<SystemSnapshot, ApplyError> {
        let scheme_values = self.registry.read_cursor_scheme().map_err(|err| {
            ApplyError::pre(
                ApplyPhase::Snapshot,
                format!("读取当前注册表鼠标方案快照失败：{err}"),
                prior_uncertain,
                Some(err),
            )
        })?;
        let accessibility_cursor_size = self
            .registry
            .read_accessibility_cursor_size()
            .ok()
            .flatten();
        Ok(SystemSnapshot {
            scheme_values,
            accessibility_cursor_size,
        })
    }

    fn write_backup(
        &self,
        data: &CursorSchemeBackup,
        prior_uncertain: bool,
    ) -> Result<(), ApplyError> {
        let stable = self.stabilize_scheme_data(data).map_err(|err| {
            ApplyError::pre(
                ApplyPhase::WriteBackup,
                format!("稳定化鼠标方案备份资源失败：{err}"),
                prior_uncertain,
                Some(err),
            )
        })?;
        write_json_atomic(&self.paths.backup_file, &stable).map_err(|err| {
            ApplyError::pre(
                ApplyPhase::WriteBackup,
                format!("写入鼠标方案备份文件失败：{err}"),
                prior_uncertain,
                Some(err),
            )
        })
    }

    fn load_and_validate_backup(
        &self,
        prior_uncertain: bool,
    ) -> Result<CursorSchemeBackup, ApplyError> {
        let raw = fs::read(&self.paths.backup_file).map_err(|err| {
            ApplyError::pre(
                ApplyPhase::LoadBackup,
                format!("读取鼠标方案备份失败：{err}"),
                prior_uncertain,
                Some(err),
            )
        })?;
        let backup: CursorSchemeBackup =
            serde_json::from_slice(strip_utf8_bom(&raw)).map_err(|err| {
                ApplyError::pre(
                    ApplyPhase::LoadBackup,
                    format!("鼠标方案备份 JSON 格式无效：{err}"),
                    prior_uncertain,
                    Some(io::Error::new(io::ErrorKind::InvalidData, err)),
                )
            })?;
        for (name, entry) in &backup.values {
            entry.validate(name).map_err(|msg| {
                ApplyError::pre(ApplyPhase::LoadBackup, msg, prior_uncertain, None)
            })?;
        }
        Ok(backup)
    }

    /// 内容寻址不可变副本：流式复制 + 落盘后二次 SHA-256 校验 + 原子替换。
    fn stable_cursor_copy(&self, source: &Path) -> io::Result<PathBuf> {
        if !source.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("鼠标指针文件不存在：{}", source.display()),
            ));
        }
        let target_dir = self.paths.immutable_files_dir();
        fs::create_dir_all(&target_dir)?;

        let suffix = source
            .extension()
            .and_then(|ext| ext.to_str())
            .filter(|ext| !ext.is_empty())
            .map(|ext| format!(".{}", ext.to_ascii_lowercase()))
            .unwrap_or_else(|| ".cur".to_owned());

        // 流式复制到同目录临时文件并同步计算 SHA-256，避免读-拷分离的 TOCTOU
        let temp_path = unique_temp_path(&target_dir, "cursor", ".tmp");
        let copy_result: io::Result<(String, u64)> = (|| {
            let mut reader = File::open(source)?;
            let mut writer = OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&temp_path)?;
            let mut hasher = Sha256::new();
            let mut buf = [0u8; 64 * 1024];
            let mut total_bytes = 0u64;
            loop {
                let n = reader.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                hasher.update(&buf[..n]);
                writer.write_all(&buf[..n])?;
                total_bytes += n as u64;
            }
            writer.flush()?;
            writer.sync_all()?;
            let digest = encode_hex(hasher.finalize().as_ref());
            Ok((digest, total_bytes))
        })();

        let (digest, expected_len) = match copy_result {
            Ok(pair) => pair,
            Err(err) => {
                let _ = fs::remove_file(&temp_path);
                return Err(err);
            }
        };

        // 回读落盘临时文件校验摘要
        let verified_temp = sha256_file(&temp_path);
        match verified_temp {
            Ok((disk_digest, disk_len)) if disk_digest == digest && disk_len == expected_len => {}
            Ok(_) => {
                let _ = fs::remove_file(&temp_path);
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("鼠标指针复制校验失败：{}", source.display()),
                ));
            }
            Err(err) => {
                let _ = fs::remove_file(&temp_path);
                return Err(err);
            }
        }

        let target = target_dir.join(format!("{digest}{suffix}"));
        if target.exists() {
            let _ = fs::remove_file(&temp_path);
            let (existing_digest, existing_len) = sha256_file(&target)?;
            if existing_len != expected_len || existing_digest != digest {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("稳定鼠标副本校验失败：{}", target.display()),
                ));
            }
            return Ok(target);
        }

        if let Err(err) = fs::rename(&temp_path, &target) {
            let _ = fs::remove_file(&temp_path);
            // 并发场景下另一个进程可能刚创建同名内容寻址文件：若已存在且摘要一致则复用
            if target.exists() {
                let (existing_digest, existing_len) = sha256_file(&target)?;
                if existing_len == expected_len && existing_digest == digest {
                    return Ok(target);
                }
            }
            return Err(err);
        }

        Ok(target)
    }

    fn refresh_mouse_parameters_internal(&self, size_spec: Option<(u32, bool)>) -> io::Result<()> {
        if let Some((pixels, write_cursor_key)) = size_spec {
            self.apply_cursor_size_live(pixels, write_cursor_key)?;
        } else {
            self.reload_native_cursors()?;
            self.system
                .broadcast_setting_change(CURSORS_REG_PATH, DEFAULT_BROADCAST_TIMEOUT_MS);
        }
        Ok(())
    }

    fn reload_native_cursors(&self) -> io::Result<()> {
        // Let Windows scale from its native cursor canvas exactly once. A
        // pre-scaled SetSystemCursor handle can be magnified again by Windows.
        if self.system.reload_cursors_with_spi()? {
            return Ok(());
        }
        let values = self.registry.read_cursor_scheme()?;
        let mut resolved = Vec::with_capacity(CURSOR_ROLES.len());
        for role in &CURSOR_ROLES {
            let raw = values
                .get(role.reg_name)
                .and_then(|entry| entry.value.as_str())
                .unwrap_or("");
            let candidate = if raw.is_empty() {
                None
            } else {
                Some(PathBuf::from(self.system.expand_env_vars(raw)))
            };
            let chosen = match candidate {
                Some(path) if path.is_file() => path,
                fallback_candidate => {
                    if let Some(default_path) = self.system.default_cursor_path(role) {
                        if default_path.is_file() {
                            default_path
                        } else {
                            return Err(io::Error::new(
                                io::ErrorKind::NotFound,
                                format!("无法刷新鼠标指针，文件不存在：{}", default_path.display()),
                            ));
                        }
                    } else {
                        let missing = fallback_candidate.unwrap_or_default();
                        return Err(io::Error::new(
                            io::ErrorKind::NotFound,
                            format!("无法刷新鼠标指针，文件不存在：{}", missing.display()),
                        ));
                    }
                }
            };
            resolved.push((role, chosen));
        }
        self.system.set_system_cursors_from_paths(&resolved, None)
    }

    fn apply_cursor_size_live(&self, pixels: u32, write_cursor_key: bool) -> io::Result<u32> {
        let normalized = normalize_cursor_size(Some(pixels), DEFAULT_CURSOR_SIZE);
        if write_cursor_key {
            self.registry.write_cursor_base_size(normalized)?;
        }
        self.registry
            .write_accessibility_cursor_size(cursor_size_level(Some(normalized)))?;
        self.system.set_cursor_base_size_spi(normalized)?;
        self.reload_native_cursors()?;
        self.system
            .broadcast_setting_change(CURSORS_REG_PATH, DEFAULT_BROADCAST_TIMEOUT_MS);
        self.system
            .broadcast_setting_change(ACCESSIBILITY_BROADCAST_AREA, DEFAULT_BROADCAST_TIMEOUT_MS);
        Ok(normalized)
    }

    fn rollback_size(
        &self,
        previous_size: u32,
        had_base_size: bool,
        previous_accessibility: Option<u32>,
    ) -> io::Result<()> {
        if had_base_size {
            self.registry.write_cursor_base_size(previous_size)?;
        } else {
            self.registry.delete_cursor_base_size()?;
        }
        match previous_accessibility {
            Some(level) => self.registry.write_accessibility_cursor_size(level)?,
            None => {
                // 若先前无 Accessibility\CursorSize，尽量删除；即便删不掉仍以 SPI 回滚为主
                let _ = self.registry.delete_accessibility_cursor_size();
            }
        }
        self.system.set_cursor_base_size_spi(previous_size)?;
        self.reload_native_cursors()?;
        self.system
            .broadcast_setting_change(CURSORS_REG_PATH, DEFAULT_BROADCAST_TIMEOUT_MS);
        self.system
            .broadcast_setting_change(ACCESSIBILITY_BROADCAST_AREA, DEFAULT_BROADCAST_TIMEOUT_MS);
        Ok(())
    }

    /// 耐久顺序栅栏：首次写注册表前先将 `cursor_state_uncertain = "true"` 持久化落盘。
    /// 若栅栏自身失败则在触碰注册表前直接中止，确保无未受保护的半写窗口。
    fn arm_uncertain_before_mutation(&self, prior_uncertain: bool) -> Result<(), ApplyError> {
        self.state
            .set_setting(SETTING_CURSOR_STATE_UNCERTAIN, "true")
            .map_err(|err| {
                ApplyError::pre(
                    ApplyPhase::MarkUncertain,
                    format!("变更注册表前持久化不确定状态标志失败：{err}"),
                    prior_uncertain,
                    Some(err),
                )
            })
    }

    #[allow(clippy::too_many_arguments)]
    fn execute_scheme_mutation(
        &self,
        before: &SystemSnapshot,
        prior_uncertain: bool,
        target_values: &BTreeMap<String, RegValueEntry>,
        size_spec: (u32, bool),
        theme_name: &str,
        applied_files: &BTreeMap<String, String>,
        restored: bool,
        rollback_log_context: &str,
    ) -> Result<String, ApplyError> {
        self.arm_uncertain_before_mutation(prior_uncertain)?;

        let generation = generate_apply_generation();
        let mutation_result: Result<(), (ApplyPhase, io::Error)> = (|| {
            self.registry
                .write_cursor_values(target_values, true)
                .map_err(|err| (ApplyPhase::WriteRegistry, err))?;

            self.refresh_mouse_parameters_internal(Some(size_spec))
                .map_err(|err| (ApplyPhase::RefreshSystem, err))?;

            self.write_applied_state(
                theme_name,
                applied_files,
                size_spec.0,
                &generation,
                restored,
            )
            .map_err(|err| (ApplyPhase::WriteAppliedState, err))?;

            Ok(())
        })();

        if let Err((failed_phase, err)) = mutation_result {
            return Err(self.rollback_scheme_and_build_error(
                before,
                prior_uncertain,
                failed_phase,
                err,
                rollback_log_context,
            ));
        }

        Ok(generation)
    }

    fn rollback_scheme_and_build_error(
        &self,
        before: &SystemSnapshot,
        prior_uncertain: bool,
        failed_phase: ApplyPhase,
        err: io::Error,
        log_context: &str,
    ) -> ApplyError {
        let rollback_res: io::Result<()> = (|| {
            self.registry
                .write_cursor_values(&before.scheme_values, true)?;
            let rollback_size = before.normalized_cursor_size();
            self.refresh_mouse_parameters_internal(Some((
                rollback_size,
                before.had_cursor_base_size(),
            )))?;
            match before.accessibility_cursor_size {
                Some(level) => self.registry.write_accessibility_cursor_size(level)?,
                None => {
                    let _ = self.registry.delete_accessibility_cursor_size();
                }
            }
            Ok(())
        })();

        match rollback_res {
            Ok(()) => {
                // 核心不变量：回滚只能恢复到执行前的状态；若先前已 Uncertain，绝不清除！
                let final_uncertain = self.finalize_uncertain_after_rollback(prior_uncertain);
                ApplyError::mutation(
                    failed_phase,
                    err.to_string(),
                    RollbackOutcome::Succeeded,
                    final_uncertain,
                    Some(err),
                )
            }
            Err(rb_err) => {
                self.set_uncertain_best_effort(true);
                self.state.log_error(log_context, &rb_err.to_string());
                ApplyError::mutation(
                    failed_phase,
                    err.to_string(),
                    RollbackOutcome::Failed(rb_err.to_string()),
                    true,
                    Some(err),
                )
            }
        }
    }

    fn finalize_uncertain_after_rollback(&self, prior_uncertain: bool) -> bool {
        if prior_uncertain {
            self.set_uncertain_best_effort(true);
            true
        } else {
            match self
                .state
                .set_setting(SETTING_CURSOR_STATE_UNCERTAIN, "false")
            {
                Ok(()) => false,
                Err(err) => {
                    self.state
                        .log_error("回滚后清除不确定状态标志失败", &err.to_string());
                    true
                }
            }
        }
    }

    fn write_applied_state(
        &self,
        theme_name: &str,
        files: &BTreeMap<String, String>,
        cursor_size_pixels: u32,
        generation: &str,
        restored: bool,
    ) -> io::Result<()> {
        let state = AppliedCursorState {
            theme: theme_name.to_owned(),
            files: files.clone(),
            cursor_size_pixels,
            applied_at: current_iso_timestamp(),
            apply_generation: generation.to_owned(),
            restored,
        };
        write_json_atomic(&self.paths.applied_state_file, &state)
    }

    fn read_applied_state_opt(&self) -> io::Result<Option<AppliedCursorState>> {
        if !self.paths.applied_state_file.is_file() {
            return Ok(None);
        }
        let raw = fs::read(&self.paths.applied_state_file)?;
        let parsed: AppliedCursorState = serde_json::from_slice(strip_utf8_bom(&raw))
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
        Ok(Some(parsed))
    }

    fn update_applied_state_size_best_effort(&self, pixels: u32) {
        if !self.paths.applied_state_file.is_file() {
            return;
        }
        let result: io::Result<()> = (|| {
            let Some(mut state) = self.read_applied_state_opt()? else {
                return Ok(());
            };
            state.cursor_size_pixels = pixels;
            state.applied_at = current_iso_timestamp();
            write_json_atomic(&self.paths.applied_state_file, &state)
        })();
        if let Err(err) = result {
            self.state
                .log_error("记录实时鼠标大小失败", &err.to_string());
        }
    }

    fn set_uncertain_best_effort(&self, uncertain: bool) {
        self.set_setting_best_effort(
            SETTING_CURSOR_STATE_UNCERTAIN,
            if uncertain { "true" } else { "false" },
        );
    }

    fn set_setting_best_effort(&self, key: &str, value: &str) {
        if let Err(err) = self.state.set_setting(key, value) {
            self.state
                .log_error("记录鼠标应用状态失败", &err.to_string());
        }
    }
}

#[cfg(windows)]
impl CursorApplyService<Win32Registry, Win32SystemApi, OsFileLock, JsonSettingsStateStore> {
    pub fn new_win32(paths: CursorStoragePaths) -> Self {
        let state = JsonSettingsStateStore::new(paths.settings_file.clone());
        Self::new(paths, Win32Registry, Win32SystemApi, OsFileLock, state)
    }
}

// ---------------------------------------------------------------------------
// 持久化状态存储（兼容 settings.json）
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct JsonSettingsStateStore {
    settings_file: PathBuf,
}

impl JsonSettingsStateStore {
    pub fn new(settings_file: impl Into<PathBuf>) -> Self {
        Self {
            settings_file: settings_file.into(),
        }
    }

    fn load_map(&self) -> io::Result<serde_json::Map<String, serde_json::Value>> {
        if !self.settings_file.exists() {
            return Ok(serde_json::Map::new());
        }
        let raw = fs::read(&self.settings_file)?;
        let value: serde_json::Value = serde_json::from_slice(strip_utf8_bom(&raw))
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
        match value {
            serde_json::Value::Object(map) => Ok(map),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "settings.json 顶层必须是 JSON 对象",
            )),
        }
    }
}

impl CursorStateStore for JsonSettingsStateStore {
    fn is_cursor_state_uncertain(&self) -> io::Result<bool> {
        let map = self.load_map()?;
        Ok(match map.get(SETTING_CURSOR_STATE_UNCERTAIN) {
            Some(serde_json::Value::Bool(flag)) => *flag,
            Some(serde_json::Value::String(s)) => s.eq_ignore_ascii_case("true") || s == "1",
            None => false,
            _ => true, // 遇到意外类型按保守（不确定）处理
        })
    }

    fn set_setting(&self, key: &str, value: &str) -> io::Result<()> {
        let mut map = self.load_map()?;
        map.insert(key.to_owned(), serde_json::Value::String(value.to_owned()));
        write_json_atomic(&self.settings_file, &serde_json::Value::Object(map))
    }

    fn log_error(&self, _context: &str, _detail: &str) {}
}

// ---------------------------------------------------------------------------
// 跨进程文件锁（与 Python msvcrt.locking 兼容）
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone, Copy)]
pub struct OsFileLock;

pub struct OsFileLockGuard {
    file: File,
}

impl Drop for OsFileLockGuard {
    fn drop(&mut self) {
        #[cfg(windows)]
        {
            let _ = win32_unlock_first_byte(&self.file);
        }
        #[cfg(not(windows))]
        {
            let _ = self.file.unlock();
        }
    }
}

impl ApplyLockProvider for OsFileLock {
    type Guard = OsFileLockGuard;

    fn acquire(&self, lock_path: &Path, timeout: Duration) -> io::Result<Self::Guard> {
        if let Some(parent) = lock_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(lock_path)?;
        let deadline = Instant::now() + timeout;
        loop {
            match try_lock_first_byte(&file) {
                Ok(true) => {
                    let mut guard = OsFileLockGuard { file };
                    if guard.file.metadata()?.len() == 0 {
                        guard.file.write_all(&[0u8])?;
                        guard.file.flush()?;
                    }
                    return Ok(guard);
                }
                Ok(false) => {
                    if Instant::now() >= deadline {
                        return Err(io::Error::new(
                            io::ErrorKind::WouldBlock,
                            "另一个鼠标方案切换仍在进行，请稍后重试",
                        ));
                    }
                    thread::sleep(Duration::from_millis(50));
                }
                Err(err) => return Err(err),
            }
        }
    }
}

#[cfg(windows)]
fn try_lock_first_byte(file: &File) -> io::Result<bool> {
    use std::os::windows::io::AsRawHandle;

    const LOCKFILE_FAIL_IMMEDIATELY: u32 = 0x0000_0001;
    const LOCKFILE_EXCLUSIVE_LOCK: u32 = 0x0000_0002;
    const ERROR_LOCK_VIOLATION: i32 = 33;

    let mut overlapped = win32_ffi::Overlapped::zeroed();
    let ok = unsafe {
        win32_ffi::LockFileEx(
            file.as_raw_handle(),
            LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY,
            0,
            1,
            0,
            &mut overlapped,
        )
    };
    if ok != 0 {
        return Ok(true);
    }
    let err = io::Error::last_os_error();
    if err.raw_os_error() == Some(ERROR_LOCK_VIOLATION) {
        Ok(false)
    } else {
        Err(err)
    }
}

#[cfg(windows)]
fn win32_unlock_first_byte(file: &File) -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;

    let mut overlapped = win32_ffi::Overlapped::zeroed();
    let ok = unsafe { win32_ffi::UnlockFileEx(file.as_raw_handle(), 0, 1, 0, &mut overlapped) };
    if ok != 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(not(windows))]
fn try_lock_first_byte(file: &File) -> io::Result<bool> {
    match file.try_lock() {
        Ok(()) => Ok(true),
        Err(fs::TryLockError::WouldBlock) => Ok(false),
        Err(fs::TryLockError::Error(err)) => Err(err),
    }
}

// ---------------------------------------------------------------------------
// 注册表二进制编解码辅助（UTF-16LE / DWORD，可在无宿主注册表下纯单测）
// ---------------------------------------------------------------------------

pub fn encode_utf16le_nul(text: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity((text.len() + 1) * 2);
    for unit in text.encode_utf16().chain(std::iter::once(0u16)) {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes
}

pub fn decode_utf16le_nul(bytes: &[u8]) -> String {
    let mut units = Vec::with_capacity(bytes.len() / 2);
    for chunk in bytes.chunks_exact(2) {
        units.push(u16::from_le_bytes([chunk[0], chunk[1]]));
    }
    while units.last() == Some(&0) {
        units.pop();
    }
    String::from_utf16_lossy(&units)
}

pub fn encode_dword_le(value: u32) -> Vec<u8> {
    value.to_le_bytes().to_vec()
}

pub fn decode_dword_le(bytes: &[u8]) -> io::Result<u32> {
    let array: [u8; 4] = bytes.try_into().map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("REG_DWORD 字节长度非法：{}", bytes.len()),
        )
    })?;
    Ok(u32::from_le_bytes(array))
}

// ---------------------------------------------------------------------------
// Windows 生产实现（Win32 注册表 + User32/Kernel32 FFI）
// ---------------------------------------------------------------------------

#[cfg(windows)]
mod win32_ffi {
    use std::ffi::c_void;

    #[repr(C)]
    pub struct Overlapped {
        pub internal: usize,
        pub internal_high: usize,
        pub offset: u32,
        pub offset_high: u32,
        pub h_event: *mut c_void,
    }

    impl Overlapped {
        pub const fn zeroed() -> Self {
            Self {
                internal: 0,
                internal_high: 0,
                offset: 0,
                offset_high: 0,
                h_event: std::ptr::null_mut(),
            }
        }
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        pub fn SystemParametersInfoW(
            ui_action: u32,
            ui_param: u32,
            pv_param: *mut c_void,
            f_win_ini: u32,
        ) -> i32;
        pub fn SendMessageTimeoutW(
            h_wnd: *mut c_void,
            msg: u32,
            w_param: usize,
            l_param: isize,
            fu_flags: u32,
            u_timeout: u32,
            lpdw_result: *mut usize,
        ) -> isize;
        pub fn LoadImageW(
            h_inst: *mut c_void,
            name: *const u16,
            image_type: u32,
            cx: i32,
            cy: i32,
            fu_load: u32,
        ) -> *mut c_void;
        pub fn SetSystemCursor(hcur: *mut c_void, id: u32) -> i32;
        pub fn DestroyCursor(h_cursor: *mut c_void) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub fn LockFileEx(
            h_file: *mut c_void,
            dw_flags: u32,
            dw_reserved: u32,
            n_number_of_bytes_to_lock_low: u32,
            n_number_of_bytes_to_lock_high: u32,
            lp_overlapped: *mut Overlapped,
        ) -> i32;
        pub fn UnlockFileEx(
            h_file: *mut c_void,
            dw_reserved: u32,
            n_number_of_bytes_to_unlock_low: u32,
            n_number_of_bytes_to_unlock_high: u32,
            lp_overlapped: *mut Overlapped,
        ) -> i32;
        pub fn ExpandEnvironmentStringsW(lp_src: *const u16, lp_dst: *mut u16, n_size: u32) -> u32;
    }
}

#[cfg(windows)]
#[derive(Debug, Default, Clone, Copy)]
pub struct Win32Registry;

#[cfg(windows)]
impl Win32Registry {
    fn reg_type_to_u32(vtype: &winreg::enums::RegType) -> Option<u32> {
        use winreg::enums::RegType;
        match vtype {
            RegType::REG_SZ => Some(REG_SZ),
            RegType::REG_EXPAND_SZ => Some(REG_EXPAND_SZ),
            RegType::REG_DWORD => Some(REG_DWORD),
            _ => None,
        }
    }

    fn u32_to_reg_type(code: u32) -> io::Result<winreg::enums::RegType> {
        use winreg::enums::RegType;
        match code {
            REG_SZ => Ok(RegType::REG_SZ),
            REG_EXPAND_SZ => Ok(RegType::REG_EXPAND_SZ),
            REG_DWORD => Ok(RegType::REG_DWORD),
            other => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("不支持写入的注册表值类型：{other}"),
            )),
        }
    }

    fn encode_entry(entry: &RegValueEntry) -> io::Result<winreg::RegValue> {
        let vtype = Self::u32_to_reg_type(entry.reg_type)?;
        let bytes = match entry.reg_type {
            REG_DWORD => {
                let n = entry.value.as_u32().ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidInput, "REG_DWORD 值必须是整数")
                })?;
                encode_dword_le(n)
            }
            REG_SZ | REG_EXPAND_SZ => {
                let s = entry.value.as_str().ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidInput, "字符串注册表值必须是文本")
                })?;
                encode_utf16le_nul(s)
            }
            _ => unreachable!(),
        };
        Ok(winreg::RegValue { bytes, vtype })
    }

    fn decode_raw(raw: &winreg::RegValue) -> io::Result<Option<RegValueEntry>> {
        let Some(code) = Self::reg_type_to_u32(&raw.vtype) else {
            return Ok(None);
        };
        let value = match code {
            REG_DWORD => RegValueData::Dword(decode_dword_le(&raw.bytes)?),
            REG_SZ | REG_EXPAND_SZ => RegValueData::String(decode_utf16le_nul(&raw.bytes)),
            _ => unreachable!(),
        };
        Ok(Some(RegValueEntry {
            value,
            reg_type: code,
            original_value: None,
        }))
    }
    fn read_hkcu_dword(
        subkey: &str,
        name: &str,
        allow_missing_subkey: bool,
    ) -> io::Result<Option<u32>> {
        use winreg::RegKey;
        use winreg::enums::{HKEY_CURRENT_USER, KEY_QUERY_VALUE};

        let key = match RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey_with_flags(subkey, KEY_QUERY_VALUE)
        {
            Ok(key) => key,
            Err(err) if allow_missing_subkey && err.kind() == io::ErrorKind::NotFound => {
                return Ok(None);
            }
            Err(err) => return Err(err),
        };
        match key.get_value::<u32, _>(name) {
            Ok(val) => Ok(Some(val)),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(err),
        }
    }

    fn write_hkcu_dword(subkey: &str, name: &str, value: u32) -> io::Result<()> {
        use winreg::RegKey;
        use winreg::enums::{HKEY_CURRENT_USER, KEY_SET_VALUE};

        let (key, _) =
            RegKey::predef(HKEY_CURRENT_USER).create_subkey_with_flags(subkey, KEY_SET_VALUE)?;
        key.set_value(name, &value)
    }

    fn delete_hkcu_value(subkey: &str, name: &str) -> io::Result<()> {
        use winreg::RegKey;
        use winreg::enums::{HKEY_CURRENT_USER, KEY_SET_VALUE};

        let key =
            match RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(subkey, KEY_SET_VALUE) {
                Ok(key) => key,
                Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
                Err(err) => return Err(err),
            };
        match key.delete_value(name) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(err),
        }
    }
}

#[cfg(windows)]
impl CursorRegistry for Win32Registry {
    fn read_cursor_scheme(&self) -> io::Result<BTreeMap<String, RegValueEntry>> {
        use winreg::RegKey;
        use winreg::enums::{HKEY_CURRENT_USER, KEY_QUERY_VALUE};

        let key = RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey_with_flags(CURSORS_REG_PATH, KEY_QUERY_VALUE)?;
        let mut values = BTreeMap::new();
        for name in managed_registry_names() {
            match key.get_raw_value(name) {
                Ok(raw) => {
                    if let Some(entry) = Self::decode_raw(&raw)? {
                        values.insert(name.to_owned(), entry);
                    }
                }
                Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
                Err(err) => return Err(err),
            }
        }
        Ok(values)
    }

    fn write_cursor_values(
        &self,
        values: &BTreeMap<String, RegValueEntry>,
        clear_missing: bool,
    ) -> io::Result<()> {
        use winreg::RegKey;
        use winreg::enums::{HKEY_CURRENT_USER, KEY_SET_VALUE};

        // 写注册表前先编码全部条目，避免编码错误导致注册表写到一半中止
        let encoded_entries: Vec<(&str, winreg::RegValue)> = values
            .iter()
            .map(|(name, entry)| Ok((name.as_str(), Self::encode_entry(entry)?)))
            .collect::<io::Result<_>>()?;

        let (key, _) = RegKey::predef(HKEY_CURRENT_USER)
            .create_subkey_with_flags(CURSORS_REG_PATH, KEY_SET_VALUE)?;

        if clear_missing {
            for name in managed_registry_names() {
                if values.contains_key(name) {
                    continue;
                }
                match key.delete_value(name) {
                    Ok(()) => {}
                    Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                    Err(err) => return Err(err),
                }
            }
        }

        for (name, encoded) in &encoded_entries {
            key.set_raw_value(name, encoded)?;
        }
        Ok(())
    }

    fn read_cursor_base_size(&self) -> io::Result<Option<u32>> {
        Self::read_hkcu_dword(CURSORS_REG_PATH, "CursorBaseSize", false)
    }

    fn write_cursor_base_size(&self, pixels: u32) -> io::Result<()> {
        Self::write_hkcu_dword(CURSORS_REG_PATH, "CursorBaseSize", pixels)
    }

    fn delete_cursor_base_size(&self) -> io::Result<()> {
        Self::delete_hkcu_value(CURSORS_REG_PATH, "CursorBaseSize")
    }

    fn read_accessibility_cursor_size(&self) -> io::Result<Option<u32>> {
        Self::read_hkcu_dword(ACCESSIBILITY_REG_PATH, "CursorSize", true)
    }

    fn write_accessibility_cursor_size(&self, level: u32) -> io::Result<()> {
        Self::write_hkcu_dword(ACCESSIBILITY_REG_PATH, "CursorSize", level)
    }

    fn delete_accessibility_cursor_size(&self) -> io::Result<()> {
        Self::delete_hkcu_value(ACCESSIBILITY_REG_PATH, "CursorSize")
    }
}

#[cfg(windows)]
#[derive(Debug, Default, Clone, Copy)]
pub struct Win32SystemApi;

#[cfg(windows)]
impl CursorSystemApi for Win32SystemApi {
    fn reload_cursors_with_spi(&self) -> io::Result<bool> {
        const SPI_SETCURSORS: u32 = 0x0057;

        let ok =
            unsafe { win32_ffi::SystemParametersInfoW(SPI_SETCURSORS, 0, std::ptr::null_mut(), 0) };
        Ok(ok != 0)
    }

    fn set_system_cursors_from_paths(
        &self,
        role_paths: &[(&'static CursorRole, PathBuf)],
        _target_size: Option<u32>,
    ) -> io::Result<()> {
        use std::os::windows::ffi::OsStrExt;

        const IMAGE_CURSOR: u32 = 2;
        const LR_LOADFROMFILE: u32 = 0x0010;

        const LR_DEFAULTSIZE: u32 = 0x0040;
        let mut loaded: Vec<(&'static CursorRole, *mut std::ffi::c_void)> =
            Vec::with_capacity(role_paths.len());

        // 第一阶段：全部 LoadImageW；任一失败即销毁已加载句柄，不部分修改系统指针
        for (role, path) in role_paths {
            if !path.is_file() {
                for &(_, handle) in &loaded {
                    unsafe {
                        win32_ffi::DestroyCursor(handle);
                    }
                }
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("无法刷新鼠标指针，文件不存在：{}", path.display()),
                ));
            }
            let wide: Vec<u16> = path
                .as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let handle = unsafe {
                win32_ffi::LoadImageW(
                    std::ptr::null_mut(),
                    wide.as_ptr(),
                    IMAGE_CURSOR,
                    0,
                    0,
                    LR_LOADFROMFILE | LR_DEFAULTSIZE,
                )
            };
            if handle.is_null() {
                let err = io::Error::last_os_error();
                for &(_, loaded_handle) in &loaded {
                    unsafe {
                        win32_ffi::DestroyCursor(loaded_handle);
                    }
                }
                return Err(io::Error::new(
                    err.kind(),
                    format!("Windows 无法载入鼠标指针：{}（{err}）", path.display()),
                ));
            }
            loaded.push((*role, handle));
        }

        // 第二阶段：逐个 SetSystemCursor；成功后由系统接管句柄，失败则销毁当前与剩余句柄
        for (idx, &(role, handle)) in loaded.iter().enumerate() {
            let ok = unsafe { win32_ffi::SetSystemCursor(handle, role.system_cursor_id) };
            if ok != 0 {
                continue;
            }
            let err = io::Error::last_os_error();
            for &(_, remaining) in &loaded[idx..] {
                unsafe {
                    win32_ffi::DestroyCursor(remaining);
                }
            }
            return Err(io::Error::new(
                err.kind(),
                format!("Windows 无法替换系统鼠标角色：{}（{err}）", role.reg_name),
            ));
        }
        Ok(())
    }

    fn set_cursor_base_size_spi(&self, pixels: u32) -> io::Result<()> {
        const SPI_SETCURSORBASESIZE: u32 = 0x2029;
        const SPIF_UPDATEINIFILE: u32 = 0x01;

        let ok = unsafe {
            win32_ffi::SystemParametersInfoW(
                SPI_SETCURSORBASESIZE,
                0,
                pixels as usize as *mut std::ffi::c_void,
                SPIF_UPDATEINIFILE,
            )
        };
        if ok != 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    fn broadcast_setting_change(&self, area: &str, timeout_ms: u32) {
        const HWND_BROADCAST: *mut std::ffi::c_void = 0xFFFF as *mut std::ffi::c_void;
        const WM_SETTINGCHANGE: u32 = 0x001A;
        const SMTO_ABORTIFHUNG: u32 = 0x0002;

        let wide: Vec<u16> = area.encode_utf16().chain(std::iter::once(0)).collect();
        let mut result: usize = 0;
        unsafe {
            win32_ffi::SendMessageTimeoutW(
                HWND_BROADCAST,
                WM_SETTINGCHANGE,
                0,
                wide.as_ptr() as isize,
                SMTO_ABORTIFHUNG,
                timeout_ms,
                &mut result,
            );
        }
    }

    fn expand_env_vars(&self, raw: &str) -> String {
        if !raw.contains('%') {
            return raw.to_owned();
        }
        let src: Vec<u16> = raw.encode_utf16().chain(std::iter::once(0)).collect();
        let needed =
            unsafe { win32_ffi::ExpandEnvironmentStringsW(src.as_ptr(), std::ptr::null_mut(), 0) };
        if needed == 0 {
            return raw.to_owned();
        }
        let mut buf = vec![0u16; needed as usize];
        let written =
            unsafe { win32_ffi::ExpandEnvironmentStringsW(src.as_ptr(), buf.as_mut_ptr(), needed) };
        if written == 0 || written > needed {
            return raw.to_owned();
        }
        let len = (written as usize).saturating_sub(1);
        String::from_utf16_lossy(&buf[..len])
    }

    fn default_cursor_path(&self, role: &'static CursorRole) -> Option<PathBuf> {
        let root = env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
        let path = PathBuf::from(root).join("Cursors").join(role.default_file);
        path.is_file().then_some(path)
    }
}

// ---------------------------------------------------------------------------
// 通用文件/环境变量/JSON/时间（jiff）/SHA-256（sha2）辅助
// ---------------------------------------------------------------------------

/// 跨平台 `%VAR%` 环境变量展开（大小写不敏感，未知变量保持原样）。
pub fn expand_windows_env_vars(raw: &str, lookup: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after_start = &rest[start + 1..];
        if let Some(end) = after_start.find('%') {
            let var_name = &after_start[..end];
            if !var_name.is_empty()
                && let Some(val) = lookup(var_name)
            {
                out.push_str(&val);
                rest = &after_start[end + 1..];
                continue;
            }
            out.push('%');
            out.push_str(var_name);
            out.push('%');
            rest = &after_start[end + 1..];
        } else {
            out.push('%');
            rest = after_start;
        }
    }
    out.push_str(rest);
    out
}

fn strip_utf8_bom(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes)
}

use crate::atomic_file::write_json as write_json_atomic;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn unique_temp_path(dir: &Path, prefix: &str, suffix: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let nanos = Timestamp::now().as_nanosecond();
    dir.join(format!(".{prefix}.{pid}.{seq}.{nanos}{suffix}"))
}

fn generate_apply_generation() -> String {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let nanos = Timestamp::now().as_nanosecond();
    let seed = format!("{pid}:{seq}:{nanos}");
    sha256_hex(seed.as_bytes())[..32].to_owned()
}

/// 生成 UTC ISO-8601 时间戳（`YYYY-MM-DDTHH:MM:SS.fffZ`）。
fn current_iso_timestamp() -> String {
    format!("{:.3}", Timestamp::now())
}

fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut hex = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        hex.push(HEX[(byte >> 4) as usize] as char);
        hex.push(HEX[(byte & 0x0f) as usize] as char);
    }
    hex
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    encode_hex(Sha256::digest(bytes).as_ref())
}

fn sha256_file(path: &Path) -> io::Result<(String, u64)> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total += n as u64;
    }
    Ok((encode_hex(hasher.finalize().as_ref()), total))
}

// ---------------------------------------------------------------------------
// 全 Mock 单元测试（绝不访问宿主注册表，绝不调用真实 Win32 鼠标 API）
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};
    use tempfile::TempDir;

    type TraceLog = Arc<Mutex<Vec<String>>>;
    type FallbackCall = (Vec<(&'static str, PathBuf)>, Option<u32>);

    fn temp_dir(label: &str) -> TempDir {
        tempfile::Builder::new()
            .prefix(&format!("cursor_apply_{label}_"))
            .tempdir()
            .expect("create temp dir")
    }

    fn record_trace(trace: &Option<TraceLog>, event: impl Into<String>) {
        if let Some(log) = trace {
            log.lock().unwrap().push(event.into());
        }
    }

    #[derive(Default)]
    struct MockRegistryState {
        values: BTreeMap<String, RegValueEntry>,
        accessibility_size: Option<u32>,
        write_ops: Vec<BTreeMap<String, RegValueEntry>>,
        fail_read_scheme: VecDeque<Option<String>>,
        fail_write_values: VecDeque<Option<String>>,
        fail_write_base_size: VecDeque<Option<String>>,
        fail_write_accessibility: VecDeque<Option<String>>,
        crash_after_partial_write: bool,
        crash_after_base_size: bool,
        trace: Option<TraceLog>,
    }

    #[derive(Clone, Default)]
    struct MockRegistry {
        inner: Arc<Mutex<MockRegistryState>>,
    }

    impl MockRegistry {
        fn with_initial(
            values: BTreeMap<String, RegValueEntry>,
            accessibility: Option<u32>,
        ) -> Self {
            Self {
                inner: Arc::new(Mutex::new(MockRegistryState {
                    values,
                    accessibility_size: accessibility,
                    ..Default::default()
                })),
            }
        }

        fn snapshot_values(&self) -> BTreeMap<String, RegValueEntry> {
            self.inner.lock().unwrap().values.clone()
        }

        fn accessibility_size(&self) -> Option<u32> {
            self.inner.lock().unwrap().accessibility_size
        }

        fn write_count(&self) -> usize {
            self.inner.lock().unwrap().write_ops.len()
        }
    }

    fn pop_error(queue: &mut VecDeque<Option<String>>) -> io::Result<()> {
        if let Some(Some(msg)) = queue.pop_front() {
            Err(io::Error::other(msg))
        } else {
            Ok(())
        }
    }

    impl CursorRegistry for MockRegistry {
        fn read_cursor_scheme(&self) -> io::Result<BTreeMap<String, RegValueEntry>> {
            let mut st = self.inner.lock().unwrap();
            pop_error(&mut st.fail_read_scheme)?;
            Ok(st.values.clone())
        }

        fn write_cursor_values(
            &self,
            values: &BTreeMap<String, RegValueEntry>,
            clear_missing: bool,
        ) -> io::Result<()> {
            let mut st = self.inner.lock().unwrap();
            record_trace(&st.trace, "reg:write_cursor_values");
            pop_error(&mut st.fail_write_values)?;
            if st.crash_after_partial_write {
                st.crash_after_partial_write = false;
                // 模拟只写入前两个值（如方案名与 Arrow）后进程突然崩溃，留下半写注册表
                for (k, v) in values.iter().take(2) {
                    st.values.insert(k.clone(), v.clone());
                }
                drop(st);
                panic!("simulated process crash during partial registry write");
            }
            if clear_missing {
                for name in managed_registry_names() {
                    if !values.contains_key(name) {
                        st.values.remove(name);
                    }
                }
            }
            for (k, v) in values {
                st.values.insert(k.clone(), v.clone());
            }
            st.write_ops.push(values.clone());
            Ok(())
        }

        fn read_cursor_base_size(&self) -> io::Result<Option<u32>> {
            let st = self.inner.lock().unwrap();
            Ok(st
                .values
                .get("CursorBaseSize")
                .and_then(|e| e.value.as_u32()))
        }

        fn write_cursor_base_size(&self, pixels: u32) -> io::Result<()> {
            let mut st = self.inner.lock().unwrap();
            record_trace(&st.trace, format!("reg:write_cursor_base_size={pixels}"));
            pop_error(&mut st.fail_write_base_size)?;
            st.values
                .insert("CursorBaseSize".to_owned(), RegValueEntry::dword(pixels));
            if st.crash_after_base_size {
                st.crash_after_base_size = false;
                drop(st);
                panic!("simulated process crash after writing CursorBaseSize");
            }
            Ok(())
        }

        fn delete_cursor_base_size(&self) -> io::Result<()> {
            let mut st = self.inner.lock().unwrap();
            st.values.remove("CursorBaseSize");
            Ok(())
        }

        fn read_accessibility_cursor_size(&self) -> io::Result<Option<u32>> {
            Ok(self.inner.lock().unwrap().accessibility_size)
        }

        fn write_accessibility_cursor_size(&self, level: u32) -> io::Result<()> {
            let mut st = self.inner.lock().unwrap();
            record_trace(
                &st.trace,
                format!("reg:write_accessibility_cursor_size={level}"),
            );
            pop_error(&mut st.fail_write_accessibility)?;
            st.accessibility_size = Some(level);
            Ok(())
        }

        fn delete_accessibility_cursor_size(&self) -> io::Result<()> {
            self.inner.lock().unwrap().accessibility_size = None;
            Ok(())
        }
    }

    #[derive(Default)]
    struct MockSystemState {
        spi_reload_results: VecDeque<io::Result<bool>>,
        fallback_results: VecDeque<io::Result<()>>,
        spi_size_results: VecDeque<io::Result<()>>,
        spi_reload_calls: usize,
        fallback_calls: Vec<FallbackCall>,
        spi_size_calls: Vec<u32>,
        broadcasts: Vec<(String, u32)>,
        default_cursor: Option<PathBuf>,
        env_vars: BTreeMap<String, String>,
        trace: Option<TraceLog>,
    }

    #[derive(Clone, Default)]
    struct MockSystem {
        inner: Arc<Mutex<MockSystemState>>,
    }

    impl MockSystem {
        fn with_default(default_cursor: PathBuf) -> Self {
            Self {
                inner: Arc::new(Mutex::new(MockSystemState {
                    default_cursor: Some(default_cursor),
                    ..Default::default()
                })),
            }
        }
    }

    impl CursorSystemApi for MockSystem {
        fn reload_cursors_with_spi(&self) -> io::Result<bool> {
            let mut st = self.inner.lock().unwrap();
            record_trace(&st.trace, "sys:reload_cursors_with_spi");
            st.spi_reload_calls += 1;
            st.spi_reload_results.pop_front().unwrap_or(Ok(true))
        }

        fn set_system_cursors_from_paths(
            &self,
            role_paths: &[(&'static CursorRole, PathBuf)],
            target_size: Option<u32>,
        ) -> io::Result<()> {
            let mut st = self.inner.lock().unwrap();
            record_trace(&st.trace, "sys:set_system_cursors_from_paths");
            let snapshot: Vec<_> = role_paths
                .iter()
                .map(|(r, p)| (r.reg_name, p.clone()))
                .collect();
            st.fallback_calls.push((snapshot, target_size));
            st.fallback_results.pop_front().unwrap_or(Ok(()))
        }

        fn set_cursor_base_size_spi(&self, pixels: u32) -> io::Result<()> {
            let mut st = self.inner.lock().unwrap();
            record_trace(&st.trace, format!("sys:set_cursor_base_size_spi={pixels}"));
            st.spi_size_calls.push(pixels);
            st.spi_size_results.pop_front().unwrap_or(Ok(()))
        }

        fn broadcast_setting_change(&self, area: &str, timeout_ms: u32) {
            self.inner
                .lock()
                .unwrap()
                .broadcasts
                .push((area.to_owned(), timeout_ms));
        }

        fn expand_env_vars(&self, raw: &str) -> String {
            let vars = self.inner.lock().unwrap().env_vars.clone();
            expand_windows_env_vars(raw, |name| {
                vars.iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(name))
                    .map(|(_, v)| v.clone())
            })
        }

        fn default_cursor_path(&self, _role: &'static CursorRole) -> Option<PathBuf> {
            self.inner
                .lock()
                .unwrap()
                .default_cursor
                .clone()
                .filter(|p| p.is_file())
        }
    }

    #[derive(Clone, Default)]
    struct MockLock {
        inner: Arc<Mutex<MockLockState>>,
    }

    #[derive(Default)]
    struct MockLockState {
        acquire_count: usize,
        fail_next: Option<String>,
        on_acquire: Option<Arc<dyn Fn() + Send + Sync>>,
    }

    struct MockLockGuard;

    impl ApplyLockProvider for MockLock {
        type Guard = MockLockGuard;

        fn acquire(&self, _lock_path: &Path, _timeout: Duration) -> io::Result<Self::Guard> {
            let hook = {
                let mut st = self.inner.lock().unwrap();
                st.acquire_count += 1;
                if let Some(msg) = st.fail_next.take() {
                    return Err(io::Error::new(io::ErrorKind::WouldBlock, msg));
                }
                st.on_acquire.clone()
            };
            if let Some(cb) = hook {
                cb();
            }
            Ok(MockLockGuard)
        }
    }

    #[derive(Default)]
    struct MockStateInner {
        settings: BTreeMap<String, String>,
        logs: Vec<(String, String)>,
        fail_read_uncertain: Option<String>,
        fail_set_setting: VecDeque<Option<String>>,
        trace: Option<TraceLog>,
    }

    #[derive(Clone, Default)]
    struct MockStateStore {
        inner: Arc<Mutex<MockStateInner>>,
    }

    impl MockStateStore {
        fn set_uncertain(&self, uncertain: bool) {
            self.inner.lock().unwrap().settings.insert(
                SETTING_CURSOR_STATE_UNCERTAIN.to_owned(),
                if uncertain { "true" } else { "false" }.to_owned(),
            );
        }

        fn uncertain_flag(&self) -> bool {
            self.inner
                .lock()
                .unwrap()
                .settings
                .get(SETTING_CURSOR_STATE_UNCERTAIN)
                .is_some_and(|v| v == "true")
        }

        fn setting(&self, key: &str) -> Option<String> {
            self.inner.lock().unwrap().settings.get(key).cloned()
        }

        fn logs(&self) -> Vec<(String, String)> {
            self.inner.lock().unwrap().logs.clone()
        }
    }

    impl CursorStateStore for MockStateStore {
        fn is_cursor_state_uncertain(&self) -> io::Result<bool> {
            let st = self.inner.lock().unwrap();
            if let Some(msg) = &st.fail_read_uncertain {
                return Err(io::Error::new(io::ErrorKind::InvalidData, msg.clone()));
            }
            Ok(st
                .settings
                .get(SETTING_CURSOR_STATE_UNCERTAIN)
                .is_some_and(|v| v == "true"))
        }

        fn set_setting(&self, key: &str, value: &str) -> io::Result<()> {
            let mut st = self.inner.lock().unwrap();
            record_trace(&st.trace, format!("state:{key}={value}"));
            pop_error(&mut st.fail_set_setting)?;
            st.settings.insert(key.to_owned(), value.to_owned());
            Ok(())
        }

        fn log_error(&self, context: &str, detail: &str) {
            self.inner
                .lock()
                .unwrap()
                .logs
                .push((context.to_owned(), detail.to_owned()));
        }
    }

    fn make_service(
        dir: &TempDir,
        initial_reg: BTreeMap<String, RegValueEntry>,
        default_cursor: PathBuf,
    ) -> (
        CursorApplyService<MockRegistry, MockSystem, MockLock, MockStateStore>,
        MockRegistry,
        MockSystem,
        MockLock,
        MockStateStore,
    ) {
        let paths = CursorStoragePaths::from_app_data(dir.path().join("appdata"));
        let reg = MockRegistry::with_initial(initial_reg, Some(2));
        let sys = MockSystem::with_default(default_cursor);
        let lock = MockLock::default();
        let state = MockStateStore::default();
        let svc =
            CursorApplyService::new(paths, reg.clone(), sys.clone(), lock.clone(), state.clone());
        (svc, reg, sys, lock, state)
    }

    fn attach_trace(reg: &MockRegistry, sys: &MockSystem, state: &MockStateStore) -> TraceLog {
        let trace: TraceLog = Arc::new(Mutex::new(Vec::new()));
        reg.inner.lock().unwrap().trace = Some(trace.clone());
        sys.inner.lock().unwrap().trace = Some(trace.clone());
        state.inner.lock().unwrap().trace = Some(trace.clone());
        trace
    }

    #[test]
    fn all_17_roles_have_unique_names_and_system_cursor_ids() {
        assert_eq!(CURSOR_ROLES.len(), 17);
        let mut names = std::collections::HashSet::new();
        let mut ids = std::collections::HashSet::new();
        for role in &CURSOR_ROLES {
            assert!(names.insert(role.reg_name));
            assert!(ids.insert(role.system_cursor_id));
            assert!(is_known_role(role.reg_name));
            assert!(!role.default_file.is_empty());
        }
        assert_eq!(find_role("Arrow").unwrap().system_cursor_id, 32512);
        assert_eq!(find_role("Pin").unwrap().system_cursor_id, 32671);
        assert_eq!(find_role("Person").unwrap().system_cursor_id, 32672);
        assert!(!is_known_role("NotARole"));
    }

    #[test]
    fn cursor_size_preserves_pixels_and_maps_settings_level() {
        assert_eq!(normalize_cursor_size(None, DEFAULT_CURSOR_SIZE), 48);
        assert_eq!(normalize_cursor_size(Some(1), DEFAULT_CURSOR_SIZE), 1);
        assert_eq!(normalize_cursor_size(Some(40), DEFAULT_CURSOR_SIZE), 40);
        assert_eq!(normalize_cursor_size(Some(56), DEFAULT_CURSOR_SIZE), 56);
        assert_eq!(normalize_cursor_size(Some(70), DEFAULT_CURSOR_SIZE), 70);
        assert_eq!(normalize_cursor_size(Some(72), DEFAULT_CURSOR_SIZE), 72);
        assert_eq!(normalize_cursor_size(Some(88), DEFAULT_CURSOR_SIZE), 88);
        assert_eq!(normalize_cursor_size(Some(999), DEFAULT_CURSOR_SIZE), 256);

        assert_eq!(cursor_size_level(Some(1)), 1);
        assert_eq!(cursor_size_level(Some(16)), 1);
        assert_eq!(cursor_size_level(Some(17)), 1);
        assert_eq!(cursor_size_level(Some(32)), 1);
        assert_eq!(cursor_size_level(Some(39)), 1);
        assert_eq!(cursor_size_level(Some(40)), 2);
        assert_eq!(cursor_size_level(Some(48)), 2);
        assert_eq!(cursor_size_level(Some(64)), 3);
        assert_eq!(cursor_size_level(Some(255)), 15);
        assert_eq!(cursor_size_level(Some(256)), 15);
    }

    #[test]
    fn sha256_matches_nist_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[test]
    fn utf16_and_dword_encoding_helpers_roundtrip() {
        let encoded = encode_utf16le_nul(r"%SystemRoot%\Cursors\中文.cur");
        assert!(encoded.ends_with(&[0, 0]));
        assert_eq!(
            decode_utf16le_nul(&encoded),
            r"%SystemRoot%\Cursors\中文.cur"
        );

        let dword_bytes = encode_dword_le(0x1234_5678);
        assert_eq!(decode_dword_le(&dword_bytes).unwrap(), 0x1234_5678);
        assert!(decode_dword_le(&[1, 2, 3]).is_err());
    }

    #[test]
    fn python_backup_json_with_bom_and_future_fields_deserializes_cleanly() {
        let legacy_json = concat!(
            "\u{feff}",
            r#"{
                "saved_at": "2026-01-01T12:00:00",
                "future_meta": {"v": 2},
                "values": {
                    "": {"value": "Windows Default", "type": 1},
                    "Scheme Source": {"value": 2, "type": 4},
                    "CursorBaseSize": {"value": 64, "type": 4},
                    "Arrow": {
                        "value": "C:\\Users\\Demo\\applied\\abc.cur",
                        "type": 2,
                        "original_value": "%SystemRoot%\\Cursors\\aero_arrow.cur"
                    },
                    "Help": {"value": "C:\\Users\\Demo\\help.cur"}
                }
            }"#
        );
        let parsed: CursorSchemeBackup =
            serde_json::from_slice(strip_utf8_bom(legacy_json.as_bytes())).unwrap();
        assert_eq!(parsed.saved_at, "2026-01-01T12:00:00");
        assert_eq!(parsed.values[""].reg_type, REG_SZ);
        assert_eq!(parsed.values["Scheme Source"].value, RegValueData::Dword(2));
        assert_eq!(
            parsed.values["CursorBaseSize"].value,
            RegValueData::Dword(64)
        );
        assert_eq!(
            parsed.values["Arrow"].original_value.as_deref(),
            Some(r"%SystemRoot%\Cursors\aero_arrow.cur")
        );
        // 缺少 type 字段时与 Python 一致默认 REG_EXPAND_SZ
        assert_eq!(parsed.values["Help"].reg_type, REG_EXPAND_SZ);
        for (name, entry) in &parsed.values {
            entry.validate(name).unwrap();
        }
    }

    #[test]
    fn backup_replaces_stale_cursor_path_with_windows_default() {
        let dir = temp_dir("stale_backup");
        let missing = dir.path().join("missing.cur");
        let default = dir.path().join("default.cur");
        fs::write(&default, b"default").unwrap();

        let (svc, _, _, _, _) = make_service(&dir, BTreeMap::new(), default.clone());
        let mut values = BTreeMap::new();
        values.insert(
            "Arrow".to_owned(),
            RegValueEntry::expand_sz(missing.to_string_lossy().into_owned()),
        );
        let stable = svc
            .stabilize_scheme_data(&CursorSchemeBackup {
                saved_at: "now".to_owned(),
                values,
            })
            .unwrap();

        assert_eq!(
            stable.values["Arrow"].original_value.as_deref(),
            Some(missing.to_string_lossy().as_ref())
        );
        assert_eq!(
            stable.values["Arrow"].value.as_str(),
            Some(default.to_string_lossy().as_ref())
        );
    }

    #[test]
    fn refresh_falls_back_only_when_spi_returns_false() {
        let dir = temp_dir("refresh_fallback");
        let default = dir.path().join("default.cur");
        fs::write(&default, b"default").unwrap();

        let (svc, _, sys, _, _) = make_service(&dir, BTreeMap::new(), default);
        sys.inner
            .lock()
            .unwrap()
            .spi_reload_results
            .push_back(Ok(false));
        svc.refresh_mouse_parameters(None).unwrap();
        {
            let st = sys.inner.lock().unwrap();
            assert_eq!(st.spi_reload_calls, 1);
            assert_eq!(st.fallback_calls.len(), 1);
            assert_eq!(st.fallback_calls[0].0.len(), 17);
            assert_eq!(st.broadcasts.len(), 1);
            assert_eq!(st.broadcasts[0].0, CURSORS_REG_PATH);
        }

        // SPI 返回 true 时不应走 fallback
        sys.inner
            .lock()
            .unwrap()
            .spi_reload_results
            .push_back(Ok(true));
        svc.refresh_mouse_parameters(None).unwrap();
        {
            let st = sys.inner.lock().unwrap();
            assert_eq!(st.spi_reload_calls, 2);
            assert_eq!(st.fallback_calls.len(), 1);
        }
    }

    #[test]
    fn apply_uses_immutable_files_resets_unmapped_roles_and_writes_compatible_backup() {
        let dir = temp_dir("apply_immutable");
        let incoming = dir.path().join("incoming.cur");
        let previous = dir.path().join("previous.cur");
        let default = dir.path().join("default.cur");
        fs::write(&incoming, b"incoming-bytes").unwrap();
        fs::write(&previous, b"previous-bytes").unwrap();
        fs::write(&default, b"default-bytes").unwrap();

        let mut before = BTreeMap::new();
        before.insert(String::new(), RegValueEntry::sz("Old"));
        before.insert(
            "Arrow".to_owned(),
            RegValueEntry::expand_sz(previous.to_string_lossy().into_owned()),
        );
        before.insert("CursorBaseSize".to_owned(), RegValueEntry::dword(48));

        let (svc, reg, sys, _, state) = make_service(&dir, before, default.clone());
        let mut files = BTreeMap::new();
        files.insert("Arrow".to_owned(), incoming.clone());

        let report = svc
            .apply_cursor_scheme("New", &files, ApplyOptions::default())
            .unwrap();
        assert_eq!(report.theme_name, "New");
        assert_eq!(report.cursor_size_pixels, 48);
        assert!(report.backup_written);

        // 删除源文件后，注册表与不可变目录中的副本依然完整可读
        let reg_values = reg.snapshot_values();
        let applied_arrow = PathBuf::from(reg_values["Arrow"].value.as_str().unwrap());
        assert_ne!(applied_arrow, incoming);
        assert!(applied_arrow.starts_with(svc.paths().immutable_files_dir()));
        fs::remove_file(&incoming).unwrap();
        assert_eq!(fs::read(&applied_arrow).unwrap(), b"incoming-bytes");

        // 未映射角色回填 Windows 默认指针，且全部 17 个角色都被写入
        assert_eq!(
            reg_values["Help"].value.as_str().unwrap(),
            default.to_string_lossy()
        );
        for role in &CURSOR_ROLES {
            assert!(reg_values.contains_key(role.reg_name));
        }

        // 备份文件将 previous 也稳定化到了不可变目录
        let backup_raw = fs::read(&svc.paths().backup_file).unwrap();
        let backup: CursorSchemeBackup = serde_json::from_slice(&backup_raw).unwrap();
        let stable_prev = PathBuf::from(backup.values["Arrow"].value.as_str().unwrap());
        assert_ne!(stable_prev, previous);
        assert_eq!(fs::read(&stable_prev).unwrap(), b"previous-bytes");

        // 状态与设置全部落盘
        assert_eq!(
            state.setting(SETTING_CURRENT_SCHEME).as_deref(),
            Some("New")
        );
        assert!(!state.uncertain_flag());
        assert_eq!(sys.inner.lock().unwrap().spi_size_calls, vec![48]);

        let applied_raw = fs::read(&svc.paths().applied_state_file).unwrap();
        let applied_state: AppliedCursorState = serde_json::from_slice(&applied_raw).unwrap();
        assert_eq!(applied_state.theme, "New");
        assert_eq!(applied_state.cursor_size_pixels, 48);
        assert!(!applied_state.restored);
        assert_eq!(applied_state.apply_generation.len(), 32);
    }

    #[test]
    fn corrupted_immutable_cache_fails_safely_before_touching_registry() {
        let dir = temp_dir("corrupt_cache");
        let incoming = dir.path().join("incoming.cur");
        let default = dir.path().join("default.cur");
        fs::write(&incoming, b"good-cursor").unwrap();
        fs::write(&default, b"default").unwrap();

        let mut before = BTreeMap::new();
        before.insert(String::new(), RegValueEntry::sz("Original"));

        let (svc, reg, _, _, _) = make_service(&dir, before.clone(), default);
        let digest = sha256_hex(b"good-cursor");
        let files_dir = svc.paths().immutable_files_dir();
        fs::create_dir_all(&files_dir).unwrap();
        // 预先在同路径写入被篡改的数据
        fs::write(files_dir.join(format!("{digest}.cur")), b"tampered!!").unwrap();

        let mut files = BTreeMap::new();
        files.insert("Arrow".to_owned(), incoming);
        let err = svc
            .apply_cursor_scheme("Bad", &files, ApplyOptions::default())
            .unwrap_err();

        assert_eq!(err.phase, ApplyPhase::StageAssets);
        assert_eq!(err.rollback, RollbackOutcome::NotNeeded);
        assert_eq!(reg.write_count(), 0);
        assert_eq!(reg.snapshot_values(), before);
    }

    #[test]
    fn apply_rejects_unknown_role_without_locking_or_mutating() {
        let dir = temp_dir("unknown_role");
        let default = dir.path().join("default.cur");
        fs::write(&default, b"default").unwrap();
        let (svc, reg, _, lock, _) = make_service(&dir, BTreeMap::new(), default);

        let mut files = BTreeMap::new();
        files.insert("FakeRole".to_owned(), dir.path().join("a.cur"));
        let err = svc
            .apply_cursor_scheme("Invalid", &files, ApplyOptions::default())
            .unwrap_err();
        assert_eq!(err.phase, ApplyPhase::Validate);
        assert_eq!(lock.inner.lock().unwrap().acquire_count, 0);
        assert_eq!(reg.write_count(), 0);
    }

    #[test]
    fn apply_failure_rolls_back_registry_and_refresh_before_reporting_error() {
        let dir = temp_dir("apply_rollback_ok");
        let incoming = dir.path().join("incoming.cur");
        let previous = dir.path().join("previous.cur");
        let default = dir.path().join("default.cur");
        fs::write(&incoming, b"incoming").unwrap();
        fs::write(&previous, b"previous").unwrap();
        fs::write(&default, b"default").unwrap();

        let mut before = BTreeMap::new();
        before.insert(String::new(), RegValueEntry::sz("Old"));
        before.insert(
            "Arrow".to_owned(),
            RegValueEntry::expand_sz(previous.to_string_lossy().into_owned()),
        );

        let (svc, reg, sys, _, state) = make_service(&dir, before.clone(), default);
        sys.inner
            .lock()
            .unwrap()
            .spi_reload_results
            .push_back(Err(io::Error::other("refresh failed")));
        sys.inner
            .lock()
            .unwrap()
            .spi_reload_results
            .push_back(Ok(true));

        let mut files = BTreeMap::new();
        files.insert("Arrow".to_owned(), incoming);
        let err = svc
            .apply_cursor_scheme(
                "Broken",
                &files,
                ApplyOptions {
                    backup: false,
                    ..Default::default()
                },
            )
            .unwrap_err();

        assert_eq!(err.phase, ApplyPhase::RefreshSystem);
        assert_eq!(err.rollback, RollbackOutcome::Succeeded);
        assert!(!err.state_uncertain);
        assert_eq!(reg.snapshot_values(), before);
        assert_eq!(state.setting(SETTING_CURRENT_SCHEME), None);
        assert!(!state.uncertain_flag());
    }

    #[test]
    fn apply_marks_state_uncertain_when_refresh_and_rollback_both_fail() {
        let dir = temp_dir("apply_rollback_fail");
        let incoming = dir.path().join("incoming.cur");
        let default = dir.path().join("default.cur");
        fs::write(&incoming, b"incoming").unwrap();
        fs::write(&default, b"default").unwrap();

        let mut before = BTreeMap::new();
        before.insert(String::new(), RegValueEntry::sz("Old"));

        let (svc, _, sys, _, state) = make_service(&dir, before, default);
        {
            let mut st = sys.inner.lock().unwrap();
            st.spi_reload_results
                .push_back(Err(io::Error::other("apply failed")));
            st.spi_reload_results
                .push_back(Err(io::Error::other("rollback failed")));
        }

        let mut files = BTreeMap::new();
        files.insert("Arrow".to_owned(), incoming);
        let err = svc
            .apply_cursor_scheme(
                "Broken",
                &files,
                ApplyOptions {
                    backup: false,
                    ..Default::default()
                },
            )
            .unwrap_err();

        assert_eq!(err.phase, ApplyPhase::RefreshSystem);
        assert!(matches!(err.rollback, RollbackOutcome::Failed(_)));
        assert!(err.state_uncertain);
        assert!(state.uncertain_flag());
        assert_eq!(state.setting(SETTING_CURRENT_SCHEME), None);
        assert!(
            state
                .logs()
                .iter()
                .any(|(ctx, _)| ctx == "应用鼠标方案失败且回滚未完成")
        );
    }

    #[test]
    fn prior_uncertain_is_never_cleared_on_rollback_or_pre_failure_and_clears_only_on_full_success()
    {
        let dir = temp_dir("preserve_prior_uncertain");
        let incoming = dir.path().join("incoming.cur");
        let default = dir.path().join("default.cur");
        fs::write(&incoming, b"incoming").unwrap();
        fs::write(&default, b"default").unwrap();

        let mut before = BTreeMap::new();
        before.insert(String::new(), RegValueEntry::sz("HalfWritten"));
        before.insert("CursorBaseSize".to_owned(), RegValueEntry::dword(48));

        let (svc, _, sys, _, state) = make_service(&dir, before.clone(), default);
        // 预先写入一份合法备份供后续 restore 测试
        write_json_atomic(
            &svc.paths().backup_file,
            &CursorSchemeBackup {
                saved_at: "t0".to_owned(),
                values: before,
            },
        )
        .unwrap();
        let saved_backup = fs::read(&svc.paths().backup_file).unwrap();

        // 1) 系统已处于 Uncertain
        state.set_uncertain(true);
        assert!(
            svc.backup_current_cursor_scheme(Duration::from_secs(1))
                .is_err()
        );

        // 2) apply 在 Refresh 失败但回滚成功 -> 严禁清除 Uncertain！
        {
            let mut st = sys.inner.lock().unwrap();
            st.spi_reload_results
                .push_back(Err(io::Error::other("apply boom")));
            st.spi_reload_results.push_back(Ok(true));
        }
        let mut files = BTreeMap::new();
        files.insert("Arrow".to_owned(), incoming.clone());
        let err = svc
            .apply_cursor_scheme(
                "Retry",
                &files,
                ApplyOptions {
                    backup: false,
                    ..Default::default()
                },
            )
            .unwrap_err();
        assert_eq!(err.rollback, RollbackOutcome::Succeeded);
        assert!(err.state_uncertain);
        assert!(state.uncertain_flag());

        // 3) restore 在 Refresh 失败但回滚成功 -> 同样严禁清除 Uncertain！
        {
            let mut st = sys.inner.lock().unwrap();
            st.spi_reload_results
                .push_back(Err(io::Error::other("restore boom")));
            st.spi_reload_results.push_back(Ok(true));
        }
        let err = svc
            .restore_cursor_backup(RestoreOptions::default())
            .unwrap_err();
        assert_eq!(err.rollback, RollbackOutcome::Succeeded);
        assert!(err.state_uncertain);
        assert!(state.uncertain_flag());

        // 4) 仅改尺寸成功 -> 也不能清除方案级的 Uncertain！
        assert!(
            svc.set_system_cursor_size(64, SetSizeOptions::default())
                .unwrap()
        );
        assert!(state.uncertain_flag());

        // 5) 完整应用成功 -> 此时才允许清除 Uncertain
        let repaired = svc
            .apply_cursor_scheme("Clean", &files, ApplyOptions::default())
            .unwrap();
        assert!(!repaired.backup_written);
        assert_eq!(fs::read(&svc.paths().backup_file).unwrap(), saved_backup);
        assert!(!state.uncertain_flag());
        assert_eq!(
            state.setting(SETTING_CURRENT_SCHEME).as_deref(),
            Some("Clean")
        );
    }

    #[test]
    fn exhaustive_failure_matrix_preserves_model_invariants() {
        #[derive(Clone, Copy, Debug)]
        enum Op {
            Apply,
            Restore,
        }
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        enum FailureCase {
            None,
            PreLock,
            PreSnapshot,
            PreMarkUncertain,
            MutationWrite,
            MutationRefreshRollbackOk,
            MutationRefreshRollbackWriteFail,
            MutationRefreshRollbackRefreshFail,
        }

        let cases = [
            FailureCase::None,
            FailureCase::PreLock,
            FailureCase::PreSnapshot,
            FailureCase::PreMarkUncertain,
            FailureCase::MutationWrite,
            FailureCase::MutationRefreshRollbackOk,
            FailureCase::MutationRefreshRollbackWriteFail,
            FailureCase::MutationRefreshRollbackRefreshFail,
        ];

        for prior_uncertain in [false, true] {
            for op in [Op::Apply, Op::Restore] {
                for case in cases {
                    let dir = temp_dir("matrix");
                    let incoming = dir.path().join("incoming.cur");
                    let default = dir.path().join("default.cur");
                    fs::write(&incoming, b"incoming").unwrap();
                    fs::write(&default, b"default").unwrap();

                    let mut before = BTreeMap::new();
                    before.insert(String::new(), RegValueEntry::sz("Before"));
                    before.insert("CursorBaseSize".to_owned(), RegValueEntry::dword(48));
                    before.insert(
                        "Arrow".to_owned(),
                        RegValueEntry::expand_sz(default.to_string_lossy().into_owned()),
                    );

                    let (svc, reg, sys, lock, state) =
                        make_service(&dir, before.clone(), default.clone());
                    state.set_uncertain(prior_uncertain);

                    let mut backup_values = BTreeMap::new();
                    backup_values.insert(String::new(), RegValueEntry::sz("Saved"));
                    backup_values.insert("CursorBaseSize".to_owned(), RegValueEntry::dword(64));
                    backup_values.insert(
                        "Arrow".to_owned(),
                        RegValueEntry::expand_sz(default.to_string_lossy().into_owned()),
                    );
                    write_json_atomic(
                        &svc.paths().backup_file,
                        &CursorSchemeBackup {
                            saved_at: "t0".to_owned(),
                            values: backup_values,
                        },
                    )
                    .unwrap();

                    match case {
                        FailureCase::None => {}
                        FailureCase::PreLock => {
                            lock.inner.lock().unwrap().fail_next = Some("busy".to_owned());
                        }
                        FailureCase::PreSnapshot => {
                            reg.inner
                                .lock()
                                .unwrap()
                                .fail_read_scheme
                                .push_back(Some("reg read err".to_owned()));
                        }
                        FailureCase::PreMarkUncertain => {
                            state
                                .inner
                                .lock()
                                .unwrap()
                                .fail_set_setting
                                .push_back(Some("disk full".to_owned()));
                        }
                        FailureCase::MutationWrite => {
                            let mut st = reg.inner.lock().unwrap();
                            st.fail_write_values.push_back(Some("write err".to_owned()));
                            st.fail_write_values.push_back(None); // rollback succeeds
                        }
                        FailureCase::MutationRefreshRollbackOk => {
                            let mut st = sys.inner.lock().unwrap();
                            st.spi_reload_results
                                .push_back(Err(io::Error::other("spi err")));
                            st.spi_reload_results.push_back(Ok(true));
                        }
                        FailureCase::MutationRefreshRollbackWriteFail => {
                            sys.inner
                                .lock()
                                .unwrap()
                                .spi_reload_results
                                .push_back(Err(io::Error::other("spi err")));
                            let mut rst = reg.inner.lock().unwrap();
                            rst.fail_write_values.push_back(None); // mutation write ok
                            rst.fail_write_values
                                .push_back(Some("rb write err".to_owned()));
                        }
                        FailureCase::MutationRefreshRollbackRefreshFail => {
                            let mut st = sys.inner.lock().unwrap();
                            st.spi_reload_results
                                .push_back(Err(io::Error::other("spi err")));
                            st.spi_reload_results
                                .push_back(Err(io::Error::other("rb spi err")));
                        }
                    }

                    let res = match op {
                        Op::Apply => {
                            let mut files = BTreeMap::new();
                            files.insert("Arrow".to_owned(), incoming.clone());
                            svc.apply_cursor_scheme(
                                "Target",
                                &files,
                                ApplyOptions {
                                    backup: false,
                                    ..Default::default()
                                },
                            )
                            .map(|_| ())
                        }
                        Op::Restore => svc
                            .restore_cursor_backup(RestoreOptions::default())
                            .map(|_| ()),
                    };

                    let expected_uncertain = match case {
                        FailureCase::None => false,
                        FailureCase::PreLock
                        | FailureCase::PreSnapshot
                        | FailureCase::PreMarkUncertain
                        | FailureCase::MutationWrite
                        | FailureCase::MutationRefreshRollbackOk => prior_uncertain,
                        FailureCase::MutationRefreshRollbackWriteFail
                        | FailureCase::MutationRefreshRollbackRefreshFail => true,
                    };

                    assert_eq!(
                        res.is_ok(),
                        case == FailureCase::None,
                        "prior={prior_uncertain} op={op:?} case={case:?}"
                    );
                    assert_eq!(
                        state.uncertain_flag(),
                        expected_uncertain,
                        "prior={prior_uncertain} op={op:?} case={case:?}"
                    );
                    assert_eq!(
                        state.setting(SETTING_CURRENT_SCHEME).is_some(),
                        case == FailureCase::None,
                        "prior={prior_uncertain} op={op:?} case={case:?}"
                    );
                    if matches!(
                        case,
                        FailureCase::PreLock
                            | FailureCase::PreSnapshot
                            | FailureCase::PreMarkUncertain
                    ) {
                        assert_eq!(reg.write_count(), 0);
                        assert_eq!(reg.snapshot_values(), before);
                    }
                    if matches!(
                        case,
                        FailureCase::MutationWrite | FailureCase::MutationRefreshRollbackOk
                    ) {
                        assert_eq!(reg.snapshot_values(), before);
                    }
                }
            }
        }
    }

    #[test]
    fn restore_handles_missing_corrupt_and_valid_backups_safely() {
        let dir = temp_dir("restore_flow");
        let default = dir.path().join("default.cur");
        let saved_arrow = dir.path().join("saved_arrow.cur");
        fs::write(&default, b"default").unwrap();
        fs::write(&saved_arrow, b"saved-arrow").unwrap();

        let mut current = BTreeMap::new();
        current.insert(String::new(), RegValueEntry::sz("Custom"));
        current.insert("Scheme Source".to_owned(), RegValueEntry::dword(2));
        current.insert("CursorBaseSize".to_owned(), RegValueEntry::dword(80));
        current.insert(
            "Help".to_owned(),
            RegValueEntry::expand_sz(default.to_string_lossy().into_owned()),
        );

        let (svc, reg, _, _, state) = make_service(&dir, current.clone(), default);

        // 1) 无备份文件 -> Pre 失败
        let err = svc
            .restore_cursor_backup(RestoreOptions::default())
            .unwrap_err();
        assert_eq!(err.phase, ApplyPhase::LoadBackup);
        assert_eq!(reg.write_count(), 0);

        // 2) 损坏 JSON -> Pre 失败
        fs::create_dir_all(svc.paths().backup_file.parent().unwrap()).unwrap();
        fs::write(&svc.paths().backup_file, b"{broken").unwrap();
        let err = svc
            .restore_cursor_backup(RestoreOptions::default())
            .unwrap_err();
        assert_eq!(err.phase, ApplyPhase::LoadBackup);
        assert_eq!(reg.write_count(), 0);

        // 3) 合法备份（不包含 Help，验证 clear_missing 清理多余角色）
        let mut saved = BTreeMap::new();
        saved.insert(String::new(), RegValueEntry::sz("Windows Default"));
        saved.insert("CursorBaseSize".to_owned(), RegValueEntry::dword(48));
        saved.insert(
            "Arrow".to_owned(),
            RegValueEntry::expand_sz(saved_arrow.to_string_lossy().into_owned()),
        );
        write_json_atomic(
            &svc.paths().backup_file,
            &CursorSchemeBackup {
                saved_at: "t1".to_owned(),
                values: saved.clone(),
            },
        )
        .unwrap();

        let report = svc
            .restore_cursor_backup(RestoreOptions::default())
            .unwrap();
        assert_eq!(report.theme_name, "Windows Default");
        assert_eq!(report.cursor_size_pixels, 48);
        assert_eq!(reg.snapshot_values(), saved);
        assert!(!reg.snapshot_values().contains_key("Help"));
        assert_eq!(
            state.setting(SETTING_CURRENT_SCHEME).as_deref(),
            Some("Windows Default")
        );

        let applied: AppliedCursorState =
            serde_json::from_slice(&fs::read(&svc.paths().applied_state_file).unwrap()).unwrap();
        assert!(applied.restored);
        assert_eq!(applied.theme, "Windows Default");
        svc.set_system_cursor_size(80, SetSizeOptions::default())
            .unwrap();
        let preserved = svc
            .restore_cursor_backup(RestoreOptions {
                preserve_global_size: true,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(preserved.cursor_size_pixels, 80);
        assert_eq!(reg.accessibility_size(), Some(4));
    }

    #[test]
    fn reset_to_default_preserves_existing_backup() {
        let dir = temp_dir("reset_default");
        let default = dir.path().join("default.cur");
        fs::write(&default, b"default").unwrap();

        let (svc, _, _, _, _) = make_service(&dir, BTreeMap::new(), default);
        let original_backup = CursorSchemeBackup {
            saved_at: "original-ts".to_owned(),
            values: BTreeMap::from([(String::new(), RegValueEntry::sz("UserOriginal"))]),
        };
        write_json_atomic(&svc.paths().backup_file, &original_backup).unwrap();

        let report = svc
            .reset_to_default_cursor_scheme(DEFAULT_LOCK_TIMEOUT)
            .unwrap();
        assert_eq!(report.theme_name, "Windows 默认");
        assert!(!report.backup_written);

        let persisted: CursorSchemeBackup =
            serde_json::from_slice(&fs::read(&svc.paths().backup_file).unwrap()).unwrap();
        assert_eq!(persisted.saved_at, "original-ts");
        assert_eq!(persisted.values[""].value.as_str(), Some("UserOriginal"));
    }

    #[test]
    fn live_levels_install_only_the_requested_size() {
        let dir = temp_dir("live_levels");
        let default = dir.path().join("default.cur");
        fs::write(&default, b"default").unwrap();
        let (svc, reg, sys, _, _) = make_service(&dir, BTreeMap::new(), default);
        for level in (1..=15).chain((1..15).rev()) {
            let size = (level + 1) * CURSOR_SIZE_STEP;
            svc.set_system_cursor_size(size, SetSizeOptions::default())
                .unwrap();
            assert_eq!(reg.accessibility_size(), Some(level));
            let mut state = sys.inner.lock().unwrap();
            assert_eq!(state.spi_reload_calls, 1);
            state.spi_reload_calls = 0;
            assert_eq!(state.spi_size_calls, vec![size]);
            assert!(state.fallback_calls.is_empty());
            state.spi_size_calls.clear();
            state.fallback_calls.clear();
        }
    }

    #[test]
    fn live_size_token_cancel_and_rollback_behave_safely() {
        let dir = temp_dir("live_size");
        let incoming = dir.path().join("incoming.cur");
        let default = dir.path().join("default.cur");
        fs::write(&incoming, b"incoming").unwrap();
        fs::write(&default, b"default").unwrap();

        let mut initial = BTreeMap::new();
        initial.insert(String::new(), RegValueEntry::sz("A"));
        initial.insert("CursorBaseSize".to_owned(), RegValueEntry::dword(48));

        let (svc, reg, sys, lock, state) = make_service(&dir, initial, default);
        let mut files = BTreeMap::new();
        files.insert("Arrow".to_owned(), incoming.clone());
        svc.apply_cursor_scheme("A", &files, ApplyOptions::default())
            .unwrap();

        // 1) token 在仅改尺寸后保持不变，重应用同名方案后发生变化
        let token_before = svc.cursor_scheme_token().unwrap();
        assert!(
            svc.set_system_cursor_size(
                70,
                SetSizeOptions {
                    expected_token: Some(&token_before),
                    ..Default::default()
                }
            )
            .unwrap()
        );
        assert_eq!(svc.get_current_cursor_size(), 70);
        assert_eq!(reg.accessibility_size(), Some(3));
        assert_eq!(svc.cursor_scheme_token().unwrap(), token_before);

        svc.apply_cursor_scheme("A", &files, ApplyOptions::default())
            .unwrap();
        let token_after_reapply = svc.cursor_scheme_token().unwrap();
        assert_ne!(token_after_reapply, token_before);

        // 2) 使用过期 token -> 返回 Ok(false)，不写注册表也不调 SPI
        let spi_calls_before = sys.inner.lock().unwrap().spi_size_calls.len();
        assert!(
            !svc.set_system_cursor_size(
                96,
                SetSizeOptions {
                    expected_token: Some(&token_before),
                    ..Default::default()
                }
            )
            .unwrap()
        );
        assert_eq!(
            sys.inner.lock().unwrap().spi_size_calls.len(),
            spi_calls_before
        );

        // 3) 等锁期间被取消 -> 返回 Ok(false)，不写注册表
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_in_lock = cancel.clone();
        lock.inner.lock().unwrap().on_acquire = Some(Arc::new(move || {
            cancel_in_lock.store(true, Ordering::Release);
        }));
        assert!(
            !svc.set_system_cursor_size(
                96,
                SetSizeOptions {
                    cancel: Some(&cancel),
                    ..Default::default()
                }
            )
            .unwrap()
        );
        lock.inner.lock().unwrap().on_acquire = None;
        assert_eq!(
            sys.inner.lock().unwrap().spi_size_calls.len(),
            spi_calls_before
        );

        // 4) SPI 尺寸更新失败 -> 回滚至之前尺寸与辅助功能档位
        {
            let mut st = sys.inner.lock().unwrap();
            st.spi_size_results
                .push_back(Err(io::Error::other("spi size failed")));
            st.spi_size_results.push_back(Ok(()));
        }
        let err = svc
            .set_system_cursor_size(128, SetSizeOptions::default())
            .unwrap_err();
        assert_eq!(err.rollback, RollbackOutcome::Succeeded);
        assert!(!err.state_uncertain);
        assert_eq!(svc.get_current_cursor_size(), 70);
        assert_eq!(reg.accessibility_size(), Some(3));
        assert!(!state.uncertain_flag());
    }

    #[test]
    fn os_file_lock_mutually_excludes_and_times_out_safely_in_temp_dir() {
        let dir = temp_dir("os_lock");
        let lock_path = dir.path().join("cursor-apply.lock");

        let guard = OsFileLock
            .acquire(&lock_path, Duration::from_millis(200))
            .expect("first lock should succeed");

        let second = OsFileLock.acquire(&lock_path, Duration::from_millis(80));
        assert!(second.is_err(), "second concurrent lock must time out");
        assert_eq!(second.err().unwrap().kind(), io::ErrorKind::WouldBlock);

        drop(guard);

        let third = OsFileLock.acquire(&lock_path, Duration::from_millis(200));
        assert!(third.is_ok(), "lock must be acquirable after release");
    }

    #[test]
    fn json_settings_state_store_roundtrips_and_fails_safely_on_corrupt_json() {
        let dir = temp_dir("settings_store");
        let path = dir.path().join("settings.json");
        let store = JsonSettingsStateStore::new(&path);

        assert!(!store.is_cursor_state_uncertain().unwrap());
        store
            .set_setting(SETTING_CURSOR_STATE_UNCERTAIN, "true")
            .unwrap();
        assert!(store.is_cursor_state_uncertain().unwrap());
        store.set_setting(SETTING_CURRENT_SCHEME, "Demo").unwrap();
        assert!(store.is_cursor_state_uncertain().unwrap());

        fs::write(&path, b"{corrupt").unwrap();
        assert!(store.is_cursor_state_uncertain().is_err());
        // 损坏 JSON 不应被 set_setting 静默覆写
        assert!(store.set_setting(SETTING_CURRENT_SCHEME, "X").is_err());
    }

    #[test]
    fn write_applied_state_failure_rolls_back_registry_and_preserves_prior_uncertain() {
        let dir = temp_dir("write_state_fail");
        let incoming = dir.path().join("incoming.cur");
        let default = dir.path().join("default.cur");
        fs::write(&incoming, b"incoming").unwrap();
        fs::write(&default, b"default").unwrap();

        let mut before = BTreeMap::new();
        before.insert(String::new(), RegValueEntry::sz("Original"));
        before.insert("CursorBaseSize".to_owned(), RegValueEntry::dword(48));

        let (svc, reg, _, _, state) = make_service(&dir, before.clone(), default);
        state.set_uncertain(true);
        // 将 current_applied.json 预建为非空目录，使原子替换在 WriteAppliedState 必然失败
        fs::create_dir_all(&svc.paths().applied_state_file).unwrap();
        fs::write(svc.paths().applied_state_file.join("blocker"), b"x").unwrap();

        let mut files = BTreeMap::new();
        files.insert("Arrow".to_owned(), incoming);
        let err = svc
            .apply_cursor_scheme(
                "FailState",
                &files,
                ApplyOptions {
                    backup: false,
                    ..Default::default()
                },
            )
            .unwrap_err();

        assert_eq!(err.phase, ApplyPhase::WriteAppliedState);
        assert_eq!(err.rollback, RollbackOutcome::Succeeded);
        assert!(err.state_uncertain);
        assert!(state.uncertain_flag());
        assert_eq!(reg.snapshot_values(), before);
    }

    #[test]
    fn live_size_rollback_deletes_fabricated_cursor_base_size_when_previously_absent() {
        let dir = temp_dir("size_rb_absent");
        let default = dir.path().join("default.cur");
        fs::write(&default, b"default").unwrap();

        let paths = CursorStoragePaths::from_app_data(dir.path().join("appdata"));
        let reg = MockRegistry::with_initial(BTreeMap::new(), None);
        let sys = MockSystem::with_default(default);
        let lock = MockLock::default();
        let state = MockStateStore::default();
        let svc = CursorApplyService::new(paths, reg.clone(), sys.clone(), lock, state.clone());

        {
            let mut st = sys.inner.lock().unwrap();
            st.spi_size_results
                .push_back(Err(io::Error::other("spi failed")));
            st.spi_size_results.push_back(Ok(()));
        }

        let err = svc
            .set_system_cursor_size(128, SetSizeOptions::default())
            .unwrap_err();
        assert_eq!(err.rollback, RollbackOutcome::Succeeded);
        assert!(!err.state_uncertain);
        assert!(!reg.snapshot_values().contains_key("CursorBaseSize"));
        assert_eq!(reg.accessibility_size(), None);
    }

    #[test]
    fn fallback_refresh_expands_env_vars_and_replaces_missing_paths() {
        let dir = temp_dir("env_expand");
        let win_root = dir.path().join("Windows");
        let cursors_dir = win_root.join("Cursors");
        fs::create_dir_all(&cursors_dir).unwrap();
        let arrow = cursors_dir.join("aero_arrow.cur");
        let default = cursors_dir.join("default.cur");
        fs::write(&arrow, b"arrow").unwrap();
        fs::write(&default, b"default").unwrap();

        let mut initial = BTreeMap::new();
        initial.insert(
            "Arrow".to_owned(),
            RegValueEntry::expand_sz(r"%SystemRoot%\Cursors\aero_arrow.cur"),
        );
        initial.insert(
            "Help".to_owned(),
            RegValueEntry::expand_sz(r"%SystemRoot%\Cursors\missing_help.cur"),
        );

        let (svc, _, sys, _, _) = make_service(&dir, initial, default.clone());
        {
            let mut st = sys.inner.lock().unwrap();
            st.env_vars.insert(
                "SystemRoot".to_owned(),
                win_root.to_string_lossy().into_owned(),
            );
            st.spi_reload_results.push_back(Ok(false));
        }

        svc.refresh_mouse_parameters(None).unwrap();
        let st = sys.inner.lock().unwrap();
        assert_eq!(st.fallback_calls.len(), 1);
        let arrow_entry = st.fallback_calls[0]
            .0
            .iter()
            .find(|(name, _)| *name == "Arrow")
            .unwrap();
        let help_entry = st.fallback_calls[0]
            .0
            .iter()
            .find(|(name, _)| *name == "Help")
            .unwrap();
        assert_eq!(arrow_entry.1, arrow);
        assert_eq!(help_entry.1, default);
    }

    #[test]
    fn iso_timestamp_uses_jiff_utc_millis_format() {
        let ts = current_iso_timestamp();
        assert_eq!(ts.len(), 24, "unexpected timestamp format: {ts}");
        assert!(ts.ends_with('Z'));
        assert_eq!(&ts[10..11], "T");
        assert_eq!(&ts[19..20], ".");
        let parsed: Timestamp = ts.parse().expect("valid RFC3339 timestamp");
        assert!(parsed > Timestamp::UNIX_EPOCH);
    }

    #[test]
    fn durability_order_persists_uncertain_before_registry_write_and_clears_last() {
        let dir = temp_dir("durability_order");
        let incoming = dir.path().join("incoming.cur");
        let default = dir.path().join("default.cur");
        fs::write(&incoming, b"incoming").unwrap();
        fs::write(&default, b"default").unwrap();

        let mut initial = BTreeMap::new();
        initial.insert(String::new(), RegValueEntry::sz("Initial"));
        initial.insert("CursorBaseSize".to_owned(), RegValueEntry::dword(48));

        let (svc, reg, sys, _, state) = make_service(&dir, initial, default);
        let trace = attach_trace(&reg, &sys, &state);

        // 1) apply_cursor_scheme: uncertain=true -> write_cursor_values -> reload/spi -> metadata -> uncertain=false
        let files = BTreeMap::from([("Arrow".to_owned(), incoming)]);
        svc.apply_cursor_scheme("Applied", &files, ApplyOptions::default())
            .unwrap();
        {
            let events = trace.lock().unwrap();
            let arm_idx = events
                .iter()
                .position(|e| e == "state:cursor_state_uncertain=true")
                .expect("uncertain=true must be persisted");
            let reg_idx = events
                .iter()
                .position(|e| e == "reg:write_cursor_values")
                .expect("registry write recorded");
            let spi_idx = events
                .iter()
                .position(|e| e == "sys:reload_cursors_with_spi")
                .expect("spi reload recorded");
            let scheme_idx = events
                .iter()
                .position(|e| e == "state:current_scheme=Applied")
                .expect("current_scheme recorded");
            let clear_idx = events
                .iter()
                .rposition(|e| e == "state:cursor_state_uncertain=false")
                .expect("uncertain=false must be cleared last");
            assert!(
                arm_idx < reg_idx,
                "uncertain=true must precede registry write: {events:?}"
            );
            assert!(
                reg_idx < spi_idx,
                "registry write must precede SPI refresh: {events:?}"
            );
            assert!(
                spi_idx < scheme_idx,
                "SPI refresh must precede scheme commit: {events:?}"
            );
            assert_eq!(
                clear_idx,
                events.len() - 1,
                "uncertain=false must be final commit step: {events:?}"
            );
        }

        // 2) set_system_cursor_size: uncertain=true -> write_cursor_base_size -> write_accessibility -> spi -> uncertain=false
        trace.lock().unwrap().clear();
        assert!(
            svc.set_system_cursor_size(80, SetSizeOptions::default())
                .unwrap()
        );
        {
            let events = trace.lock().unwrap();
            assert_eq!(
                events.as_slice(),
                &[
                    "state:cursor_state_uncertain=true",
                    "reg:write_cursor_base_size=80",
                    "reg:write_accessibility_cursor_size=4",
                    "sys:set_cursor_base_size_spi=80",
                    "sys:reload_cursors_with_spi",
                    "state:cursor_state_uncertain=false",
                ]
            );
        }

        // 3) restore_cursor_backup: uncertain=true -> write_cursor_values -> reload/spi -> current_scheme -> uncertain=false
        trace.lock().unwrap().clear();
        svc.restore_cursor_backup(RestoreOptions::default())
            .unwrap();
        {
            let events = trace.lock().unwrap();
            let arm_idx = events
                .iter()
                .position(|e| e == "state:cursor_state_uncertain=true")
                .expect("uncertain=true must be persisted");
            let reg_idx = events
                .iter()
                .position(|e| e == "reg:write_cursor_values")
                .expect("registry write recorded");
            let scheme_idx = events
                .iter()
                .position(|e| e == "state:current_scheme=Initial")
                .expect("current_scheme recorded");
            let clear_idx = events
                .iter()
                .rposition(|e| e == "state:cursor_state_uncertain=false")
                .expect("uncertain=false must be cleared last");
            assert!(
                arm_idx < reg_idx,
                "uncertain=true must precede registry write: {events:?}"
            );
            assert!(reg_idx < scheme_idx);
            assert_eq!(clear_idx, events.len() - 1);
        }
    }

    #[test]
    fn half_written_registry_crash_leaves_durable_uncertain_signal_on_disk() {
        let dir = temp_dir("crash_half_write");
        let incoming = dir.path().join("incoming.cur");
        let default = dir.path().join("default.cur");
        fs::write(&incoming, b"incoming-cursor").unwrap();
        fs::write(&default, b"default-cursor").unwrap();

        let mut initial = BTreeMap::new();
        initial.insert(String::new(), RegValueEntry::sz("CleanInitial"));
        initial.insert("CursorBaseSize".to_owned(), RegValueEntry::dword(48));
        initial.insert(
            "Arrow".to_owned(),
            RegValueEntry::expand_sz(default.to_string_lossy().into_owned()),
        );
        initial.insert(
            "Help".to_owned(),
            RegValueEntry::expand_sz(default.to_string_lossy().into_owned()),
        );

        let paths = CursorStoragePaths::from_app_data(dir.path().join("appdata"));
        let reg = MockRegistry::with_initial(initial.clone(), Some(2));
        let sys = MockSystem::with_default(default.clone());
        let lock = MockLock::default();
        // 使用真实落盘的 JsonSettingsStateStore，验证崩溃后重启重新读盘的持久信号
        let disk_store = JsonSettingsStateStore::new(paths.settings_file.clone());
        let svc = CursorApplyService::new(
            paths.clone(),
            reg.clone(),
            sys.clone(),
            lock,
            disk_store.clone(),
        );

        // 1) apply 在写注册表写到一半时进程崩溃（回滚代码完全不会执行）
        reg.inner.lock().unwrap().crash_after_partial_write = true;
        let files = BTreeMap::from([("Arrow".to_owned(), incoming)]);
        let crashed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = svc.apply_cursor_scheme("HalfCrash", &files, ApplyOptions::default());
        }));
        assert!(crashed.is_err(), "expected simulated process crash");

        // 注册表已处于半写状态（方案名被改写，但未完整写完全部角色）
        let half_reg = reg.snapshot_values();
        assert_eq!(half_reg[""].value.as_str(), Some("HalfCrash"));
        assert!(!half_reg.contains_key("Wait"));
        // 重启后从磁盘重新打开 settings.json，必须已经观测到 cursor_state_uncertain = true
        let reopened_store = JsonSettingsStateStore::new(paths.settings_file.clone());
        assert!(
            reopened_store.is_cursor_state_uncertain().unwrap(),
            "uncertain flag must already be durable on disk before registry half-write"
        );
        assert!(!paths.applied_state_file.exists());

        // 2) 崩溃后执行 restore_cursor_backup 完整恢复 -> 恢复原方案并清除 uncertain
        let report = svc
            .restore_cursor_backup(RestoreOptions::default())
            .unwrap();
        assert_eq!(report.theme_name, "CleanInitial");
        assert!(!reopened_store.is_cursor_state_uncertain().unwrap());

        // 3) restore 半写期间崩溃 -> 磁盘再次持久保留 uncertain = true
        reg.inner.lock().unwrap().crash_after_partial_write = true;
        let restore_crashed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = svc.restore_cursor_backup(RestoreOptions::default());
        }));
        assert!(restore_crashed.is_err());
        assert!(reopened_store.is_cursor_state_uncertain().unwrap());

        // 4) 先恢复干净状态，再验证 set_system_cursor_size 在写完 CursorBaseSize 后崩溃也留有 uncertain = true
        svc.restore_cursor_backup(RestoreOptions::default())
            .unwrap();
        assert!(!reopened_store.is_cursor_state_uncertain().unwrap());
        reg.inner.lock().unwrap().crash_after_base_size = true;
        let size_crashed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = svc.set_system_cursor_size(128, SetSizeOptions::default());
        }));
        assert!(size_crashed.is_err());
        assert_eq!(svc.get_current_cursor_size(), 128);
        assert_eq!(reg.accessibility_size(), Some(2)); // 半写：Accessibility 尚未同步
        assert!(reopened_store.is_cursor_state_uncertain().unwrap());
    }

    #[test]
    fn mark_uncertain_failure_aborts_before_touching_registry() {
        let dir = temp_dir("mark_uncertain_fail");
        let incoming = dir.path().join("incoming.cur");
        let default = dir.path().join("default.cur");
        fs::write(&incoming, b"incoming").unwrap();
        fs::write(&default, b"default").unwrap();

        let mut before = BTreeMap::new();
        before.insert(String::new(), RegValueEntry::sz("Untouched"));
        before.insert("CursorBaseSize".to_owned(), RegValueEntry::dword(48));

        let (svc, reg, sys, _, state) = make_service(&dir, before.clone(), default);
        write_json_atomic(
            &svc.paths().backup_file,
            &CursorSchemeBackup {
                saved_at: current_iso_timestamp(),
                values: before.clone(),
            },
        )
        .unwrap();

        // 1) apply: MarkUncertain 失败 -> 不写注册表、不调 SPI
        state
            .inner
            .lock()
            .unwrap()
            .fail_set_setting
            .push_back(Some("settings io error".to_owned()));
        let files = BTreeMap::from([("Arrow".to_owned(), incoming)]);
        let err = svc
            .apply_cursor_scheme(
                "Blocked",
                &files,
                ApplyOptions {
                    backup: false,
                    ..Default::default()
                },
            )
            .unwrap_err();
        assert_eq!(err.phase, ApplyPhase::MarkUncertain);
        assert_eq!(err.rollback, RollbackOutcome::NotNeeded);
        assert!(!err.state_uncertain);
        assert_eq!(reg.write_count(), 0);
        assert_eq!(reg.snapshot_values(), before);
        assert_eq!(sys.inner.lock().unwrap().spi_reload_calls, 0);

        // 2) restore: MarkUncertain 失败 -> 不写注册表
        state
            .inner
            .lock()
            .unwrap()
            .fail_set_setting
            .push_back(Some("settings io error".to_owned()));
        let err = svc
            .restore_cursor_backup(RestoreOptions::default())
            .unwrap_err();
        assert_eq!(err.phase, ApplyPhase::MarkUncertain);
        assert_eq!(err.rollback, RollbackOutcome::NotNeeded);
        assert_eq!(reg.write_count(), 0);

        // 3) set_system_cursor_size: MarkUncertain 失败 -> 不写尺寸键、不调 SPI
        state
            .inner
            .lock()
            .unwrap()
            .fail_set_setting
            .push_back(Some("settings io error".to_owned()));
        let err = svc
            .set_system_cursor_size(128, SetSizeOptions::default())
            .unwrap_err();
        assert_eq!(err.phase, ApplyPhase::MarkUncertain);
        assert_eq!(err.rollback, RollbackOutcome::NotNeeded);
        assert_eq!(svc.get_current_cursor_size(), 48);
        assert!(sys.inner.lock().unwrap().spi_size_calls.is_empty());
    }

    #[test]
    fn rollback_clear_uncertain_failure_conservatively_reports_uncertain() {
        let dir = temp_dir("rollback_clear_fail");
        let incoming = dir.path().join("incoming.cur");
        let default = dir.path().join("default.cur");
        fs::write(&incoming, b"incoming").unwrap();
        fs::write(&default, b"default").unwrap();

        let mut before = BTreeMap::new();
        before.insert(String::new(), RegValueEntry::sz("Original"));
        before.insert("CursorBaseSize".to_owned(), RegValueEntry::dword(48));

        let (svc, reg, sys, _, state) = make_service(&dir, before.clone(), default);
        {
            let mut st = sys.inner.lock().unwrap();
            st.spi_reload_results
                .push_back(Err(io::Error::other("apply spi boom")));
            st.spi_reload_results.push_back(Ok(true));
        }
        {
            let mut st = state.inner.lock().unwrap();
            // 第一次 set_setting（写 uncertain=true）成功；第二次（回滚后清回 false）失败
            st.fail_set_setting.push_back(None);
            st.fail_set_setting
                .push_back(Some("clear uncertain io err".to_owned()));
        }

        let files = BTreeMap::from([("Arrow".to_owned(), incoming)]);
        let err = svc
            .apply_cursor_scheme(
                "Broken",
                &files,
                ApplyOptions {
                    backup: false,
                    ..Default::default()
                },
            )
            .unwrap_err();
        assert_eq!(err.phase, ApplyPhase::RefreshSystem);
        assert_eq!(err.rollback, RollbackOutcome::Succeeded);
        assert!(err.state_uncertain);
        assert!(state.uncertain_flag());
        assert_eq!(reg.snapshot_values(), before);
    }
}
