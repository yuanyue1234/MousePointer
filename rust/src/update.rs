//! GitHub Release 更新检查与安全下载（Rust 构建版）。
//!
//! 本模块对应 Python 侧 `main.py` 里的自动更新逻辑，但只针对 Rust 产物：
//!
//! * 可识别资产：`MousePointer_Rust_Portable.exe`（单文件绿色版）与
//!   `MousePointer_Rust_Installer.exe`（安装器）。`scripts/build_rust_portable.ps1`
//!   与 `scripts/build_rust_installer.ps1` 分别产出这两个名字，并各自附带一份
//!   `<name>.sha256` 校验文件。
//! * 版本来源：`https://api.github.com/repos/{owner}/{repo}/releases/latest`，
//!   按 `tag_name`（如 `v2.7.0`）与本地版本做逐段整数比较。
//! * SHA-256 来源优先级：
//!   1. GitHub API 资产上的 `digest` 字段（形如 `sha256:<64位十六进制>`）；
//!   2. Release 里的 `SHA256SUMS.txt` 资产；
//!   3. Release 里的 `<资产名>.sha256` 旁车校验文件。
//!   三者都没有、或校验清单里找不到目标资产时，停止下载。
//!
//! 下载安全约束（全部在 Windows 上通过 `%SystemRoot%\System32\curl.exe` 完成）：
//!
//! * 仅允许 HTTPS：`--proto =https` 限制初始协议，`--proto-redir =https`
//!   禁止跳转到非 HTTPS 地址（关闭任意降级到 `http://` 的重定向）；
//! * 显式超时：连接超时与整次传输超时；
//! * 体积预算：`--max-filesize` 限制 curl 单次输出，下载完成后再次按字节计数，
//!   并同时校验与 Release 标注大小一致；
//! * 同目录原子提交：先在目标目录内写入 `.part` 临时文件，SHA-256 校验通过后
//!   才 `persist`（原子 rename）为最终文件名，失败自动清理，绝不留下半成品；
//! * 不写宿主注册表、不执行下载内容。模块只负责“校验通过后把文件放到目标目录”，
//!   替换正在运行的自身可执行文件属于调用方的两阶段替换职责。
//!
//! 本任务只新增此文件、未改动 `src/lib.rs`。接入时在 `rust/src/lib.rs` 增加：
//!
//! ```ignore
//! pub mod update;
//! ```
//!
//! 然后运行 `cargo test update::` 即可执行本文件内的 mock 测试（不触网、不调用 curl）。

use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    cmp::Ordering,
    ffi::OsString,
    fmt,
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    process::Command,
};

/// 默认 GitHub 仓库 owner。
pub const DEFAULT_OWNER: &str = "yuanyue1234";
/// 默认 GitHub 仓库名。
pub const DEFAULT_REPO: &str = "MousePointer";
pub const CURRENT_VERSION: &str = match option_env!("MOUSEPOINTER_RELEASE_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};
/// Rust 绿色版发布资产名（`scripts/build_rust_portable.ps1` 产出）。
pub const PORTABLE_ASSET_NAME: &str = "MousePointer_Rust_Portable.exe";
/// Rust 安装器发布资产名（`scripts/build_rust_installer.ps1` 产出）。
pub const INSTALLER_ASSET_NAME: &str = "MousePointer_Rust_Installer.exe";
/// 与 Python 侧一致的公开校验清单名。
pub const CHECKSUMS_ASSET_NAME: &str = "SHA256SUMS.txt";

/// 下载体积预算（默认 512 MiB，超过即中止）。
pub const DEFAULT_MAX_UPDATE_BYTES: u64 = 512 * 1024 * 1024;
/// 校验清单（`SHA256SUMS.txt` / `<name>.sha256`）读取上限。
pub const DEFAULT_MAX_MANIFEST_BYTES: u64 = 256 * 1024;
/// Release API JSON 读取上限。
pub const DEFAULT_MAX_RELEASE_BYTES: u64 = 2 * 1024 * 1024;
/// 默认连接超时（秒）。
pub const DEFAULT_CONNECT_TIMEOUT_SECS: u64 = 10;
/// 默认整次传输超时（秒）。
pub const DEFAULT_TRANSFER_TIMEOUT_SECS: u64 = 300;

/// 当前运行形态：绿色版或安装器。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flavor {
    Portable,
    Installer,
}

/// GitHub Release 资产（只取更新所需字段）。
#[derive(Debug, Clone, Deserialize)]
pub struct GitHubAsset {
    #[serde(default)]
    pub name: String,
    #[serde(default, rename = "browser_download_url")]
    pub download_url: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub digest: Option<String>,
}

/// GitHub Release 响应（只取更新所需字段）。
#[derive(Debug, Clone, Deserialize)]
pub struct GitHubRelease {
    #[serde(default)]
    pub tag_name: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub html_url: String,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub prerelease: bool,
    #[serde(default)]
    pub assets: Vec<GitHubAsset>,
}

/// 已选定、且已解析出 SHA-256 的可下载资产。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseAsset {
    pub name: String,
    pub download_url: String,
    pub size: u64,
    pub sha256: String,
}

/// 版本检查结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateCheck {
    pub available: bool,
    pub tag: String,
    pub title: String,
    pub notes: String,
    pub page_url: String,
    pub asset: Option<ReleaseAsset>,
}

/// 一次下载请求（交给 [`Transport`] 实现落盘到 `staging` 路径）。
#[derive(Debug, Clone)]
pub struct DownloadRequest<'a> {
    pub url: &'a str,
    pub staging: &'a Path,
    pub expected_size: Option<u64>,
    pub budget: u64,
}

/// 网络传输抽象。生产实现走 Windows 自带 curl；测试用 mock 替换。
pub trait Transport {
    /// 拉取小型 HTTPS 负载（Release JSON / 校验清单），强制 `cap` 字节上限。
    fn fetch(&self, url: &str, cap: u64) -> Result<Vec<u8>, UpdateError>;
    /// 把资产下载到 `request.staging`，不负责校验与提交。
    fn download(&self, request: &DownloadRequest<'_>) -> Result<(), UpdateError>;
}

/// 更新流程错误。
#[derive(Debug)]
pub enum UpdateError {
    Io(io::Error),
    Http(String),
    Api(String),
    Repo(String),
    NoAsset(String),
    Checksum(String),
    Size(String),
    Hash(String),
}

impl fmt::Display for UpdateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) => write!(f, "I/O 错误：{err}"),
            Self::Http(msg)
            | Self::Api(msg)
            | Self::Repo(msg)
            | Self::NoAsset(msg)
            | Self::Checksum(msg)
            | Self::Size(msg)
            | Self::Hash(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for UpdateError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(err) => Some(err),
            _ => None,
        }
    }
}

impl From<io::Error> for UpdateError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

/// 把版本字符串拆成逐段整数元组。与 Python `version_tuple` 行为一致：
/// 忽略前导 `v`/`V`，抽取所有连续数字段。
pub fn version_tuple(value: &str) -> Vec<u64> {
    value
        .trim()
        .trim_start_matches(|c: char| c == 'v' || c == 'V')
        .split(|c: char| !c.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .map(|part| part.parse::<u64>().unwrap_or(0))
        .collect()
}

fn compare_versions(a: &[u64], b: &[u64]) -> Ordering {
    let len = a.len().max(b.len());
    for index in 0..len {
        let left = a.get(index).copied().unwrap_or(0);
        let right = b.get(index).copied().unwrap_or(0);
        match left.cmp(&right) {
            Ordering::Equal => continue,
            other => return other,
        }
    }
    Ordering::Equal
}

/// 判断 `latest_tag` 是否严格新于 `current_version`。
pub fn is_newer_version(latest_tag: &str, current_version: &str) -> bool {
    compare_versions(&version_tuple(latest_tag), &version_tuple(current_version))
        == Ordering::Greater
}

/// 从 `https://github.com/owner/repo(.git)` 或 `git@github.com:owner/repo.git`
/// 解析出 `(owner, repo)`。
pub fn parse_github_repo(repo_url: &str) -> Result<(String, String), UpdateError> {
    let source = repo_url.trim();
    let marker = source
        .find("github.com")
        .ok_or_else(|| UpdateError::Repo("GitHub 源地址格式不正确。".to_owned()))?;
    let rest = &source[marker + "github.com".len()..];
    let rest = rest.trim_start_matches(|c: char| c == ':' || c == '/');
    let (owner, repo) = rest
        .split_once('/')
        .ok_or_else(|| UpdateError::Repo("GitHub 源地址格式不正确。".to_owned()))?;
    let owner = owner.trim();
    let repo = repo
        .split(|c: char| c.is_whitespace() || c == '#' || c == '?')
        .next()
        .unwrap_or_default()
        .trim_end_matches('/');
    let repo = repo.strip_suffix(".git").unwrap_or(repo);

    if owner.is_empty()
        || repo.is_empty()
        || owner
            .chars()
            .any(|c| c.is_whitespace() || "/\\".contains(c))
        || repo.chars().any(|c| c.is_whitespace() || "/\\".contains(c))
    {
        return Err(UpdateError::Repo("GitHub 源地址格式不正确。".to_owned()));
    }
    Ok((owner.to_owned(), repo.to_owned()))
}

/// 生成 `releases/latest` API 地址。
pub fn latest_release_url(owner: &str, repo: &str) -> String {
    format!("https://api.github.com/repos/{owner}/{repo}/releases/latest")
}

/// 默认仓库的 `releases/latest` API 地址。
pub fn default_latest_release_url() -> String {
    latest_release_url(DEFAULT_OWNER, DEFAULT_REPO)
}

/// 根据应用安装后的文件名选择对应的更新包。
pub fn detect_flavor(current_exe: &str) -> Flavor {
    let name = Path::new(current_exe)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(current_exe);
    if name == "鼠标指针配置管理器.exe" || name.eq_ignore_ascii_case(INSTALLER_ASSET_NAME)
    {
        Flavor::Installer
    } else {
        Flavor::Portable
    }
}

/// 按形态选择 Rust 更新资产。找不到对应资产时返回错误，不会静默换用另一形态。
pub fn choose_asset<'a>(
    release: &'a GitHubRelease,
    flavor: Flavor,
) -> Result<&'a GitHubAsset, UpdateError> {
    let wanted = match flavor {
        Flavor::Portable => PORTABLE_ASSET_NAME,
        Flavor::Installer => INSTALLER_ASSET_NAME,
    };
    release
        .assets
        .iter()
        .find(|asset| asset.name == wanted)
        .ok_or_else(|| {
            UpdateError::NoAsset(format!(
                "Release 未包含 Rust 更新资产（{PORTABLE_ASSET_NAME} / {INSTALLER_ASSET_NAME}）。"
            ))
        })
}

/// 校验 URL 必须为 HTTPS，拒绝降级与畸形地址。
fn require_https_url(url: &str) -> Result<&str, UpdateError> {
    let url = url.trim();
    if !url.to_ascii_lowercase().starts_with("https://") {
        return Err(UpdateError::Http(format!("拒绝非 HTTPS 下载地址：{url}")));
    }
    if url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(UpdateError::Http(format!("下载地址包含非法字符：{url}")));
    }
    Ok(url)
}

/// 判断是否为 64 位十六进制 SHA-256 值（大小写均可）。
fn is_sha256_hex(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// 从 GitHub API 的 `digest` 字段解析 `sha256:<hex>`。
fn digest_sha256(digest: Option<&str>) -> Option<String> {
    let digest = digest?.trim();
    let hex = digest
        .strip_prefix("sha256:")
        .or_else(|| digest.strip_prefix("SHA256:"))
        .unwrap_or(digest);
    is_sha256_hex(hex).then(|| hex.to_ascii_lowercase())
}

/// 拆一条校验清单行：`<64位hex>  *<name>` 或 `<64位hex>  <name>`。
fn split_checksum_line(line: &str) -> Option<(&str, &str)> {
    let mut parts = line.splitn(2, |c: char| c.is_whitespace());
    let hash = parts.next()?.trim();
    let rest = parts.next()?.trim();
    let name = rest.trim_start_matches('*').trim();
    Some((hash, name))
}

/// 在 `SHA256SUMS.txt` / `<name>.sha256` 文本中查找目标资产的 SHA-256。
pub fn checksum_from_payload(payload: &[u8], expected_name: &str) -> Result<String, UpdateError> {
    let text = String::from_utf8_lossy(payload);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((hash, name)) = split_checksum_line(line) else {
            continue;
        };
        if name == expected_name {
            if !is_sha256_hex(hash) {
                return Err(UpdateError::Checksum(format!(
                    "校验清单中的散列无效：{line}"
                )));
            }
            return Ok(hash.to_ascii_lowercase());
        }
    }
    Err(UpdateError::Checksum(format!(
        "校验清单未包含更新资产：{expected_name}"
    )))
}

/// 解析目标资产的 SHA-256。优先用 API `digest`，其次 `SHA256SUMS.txt`，
/// 最后 `<资产名>.sha256` 旁车文件。
pub fn resolve_checksum(
    release: &GitHubRelease,
    asset: &GitHubAsset,
    transport: &dyn Transport,
) -> Result<String, UpdateError> {
    if let Some(hex) = digest_sha256(asset.digest.as_deref()) {
        return Ok(hex);
    }

    if let Some(manifest) = release
        .assets
        .iter()
        .find(|item| item.name == CHECKSUMS_ASSET_NAME)
    {
        let url = require_https_url(&manifest.download_url)?;
        let payload = transport.fetch(url, DEFAULT_MAX_MANIFEST_BYTES)?;
        if let Ok(hex) = checksum_from_payload(&payload, &asset.name) {
            return Ok(hex);
        }
    }

    let sidecar_name = format!("{}.sha256", asset.name);
    if let Some(sidecar) = release.assets.iter().find(|item| item.name == sidecar_name) {
        let url = require_https_url(&sidecar.download_url)?;
        let payload = transport.fetch(url, DEFAULT_MAX_MANIFEST_BYTES)?;
        if let Ok(hex) = checksum_from_payload(&payload, &asset.name) {
            return Ok(hex);
        }
    }

    Err(UpdateError::Checksum(format!(
        "Release 缺少可验证的 SHA-256：{}",
        asset.name
    )))
}

/// 生成更新说明文本（截断到 `limit` 个字符）。
pub fn release_notes(body: &str, limit: usize) -> String {
    let mut lines = Vec::new();
    let normalized = body.replace("\r\n", "\n");
    for line in normalized.split('\n') {
        let trimmed = line.trim();
        if !trimmed.is_empty() {
            lines.push(trimmed);
        }
    }
    let mut notes = lines.join("\n");
    if notes.is_empty() {
        notes = "此版本包含功能改进和问题修复。".to_owned();
    }
    if notes.chars().count() > limit {
        notes = notes
            .chars()
            .take(limit.saturating_sub(1))
            .collect::<String>()
            .trim_end()
            .to_owned()
            + "…";
    }
    notes
}

/// 基于已获取的 Release 响应做完整版本检查；`available` 为真时解析出带 SHA-256
/// 的可下载资产。
pub fn check_for_update(
    release: &GitHubRelease,
    current_version: &str,
    flavor: Flavor,
    transport: &dyn Transport,
) -> Result<UpdateCheck, UpdateError> {
    let tag = release.tag_name.trim().to_owned();
    let available = is_newer_version(&tag, current_version);
    let title = if release.name.trim().is_empty() {
        tag.clone()
    } else {
        release.name.trim().to_owned()
    };
    let page_url = if release.html_url.trim().is_empty() {
        format!("https://github.com/{DEFAULT_OWNER}/{DEFAULT_REPO}/releases/tag/{tag}")
    } else {
        release.html_url.trim().to_owned()
    };

    let mut check = UpdateCheck {
        available,
        tag,
        title,
        notes: release_notes(&release.body, 1200),
        page_url,
        asset: None,
    };

    if check.available {
        let asset = choose_asset(release, flavor)?;
        let sha256 = resolve_checksum(release, asset, transport)?;
        check.asset = Some(ReleaseAsset {
            name: asset.name.clone(),
            download_url: require_https_url(&asset.download_url)?.to_owned(),
            size: asset.size,
            sha256,
        });
    }
    Ok(check)
}

/// 拉取默认仓库最新 Release 并做版本检查。
pub fn check_latest_release(
    transport: &dyn Transport,
    current_version: &str,
    flavor: Flavor,
) -> Result<UpdateCheck, UpdateError> {
    let url = default_latest_release_url();
    let payload = transport.fetch(&url, DEFAULT_MAX_RELEASE_BYTES)?;
    let release: GitHubRelease = serde_json::from_slice(&payload)
        .map_err(|err| UpdateError::Api(format!("解析 GitHub Release 响应失败：{err}")))?;
    check_for_update(&release, current_version, flavor, transport)
}

/// 下载资产到 `target_dir`（默认体积预算），校验通过后原子提交为 `asset.name`。
pub fn download_asset(
    asset: &ReleaseAsset,
    target_dir: &Path,
    transport: &dyn Transport,
) -> Result<PathBuf, UpdateError> {
    download_asset_with_budget(asset, target_dir, DEFAULT_MAX_UPDATE_BYTES, transport)
}

/// 下载资产到 `target_dir`，使用调用方给定的体积预算。
pub fn download_asset_with_budget(
    asset: &ReleaseAsset,
    target_dir: &Path,
    budget: u64,
    transport: &dyn Transport,
) -> Result<PathBuf, UpdateError> {
    validate_asset(asset)?;
    fs::create_dir_all(target_dir)?;
    let target = target_dir.join(&asset.name);

    // 同目录临时文件：与最终目标同一卷，persist 即原子 rename。
    let staging = tempfile::Builder::new()
        .prefix(&format!(".{}.", asset.name))
        .suffix(".part")
        .tempfile_in(target_dir)?
        .into_temp_path();
    let staging_path = staging.to_path_buf();

    if let Err(err) = transport.download(&DownloadRequest {
        url: &asset.download_url,
        staging: &staging_path,
        expected_size: Some(asset.size),
        budget,
    }) {
        return Err(err);
    }
    if let Err(err) = verify_downloaded_file(&staging_path, &asset.sha256, Some(asset.size), budget)
    {
        return Err(err);
    }
    // 校验通过后才替换最终文件；失败路径上 staging 随 Drop 自动清理。
    staging
        .persist(&target)
        .map_err(|err| UpdateError::Io(err.error))?;
    Ok(target)
}

/// 校验资产字段（名称、HTTPS、大小、SHA-256）后再下载。
fn validate_asset(asset: &ReleaseAsset) -> Result<(), UpdateError> {
    let name = asset.name.as_str();
    if ![PORTABLE_ASSET_NAME, INSTALLER_ASSET_NAME].contains(&name) {
        return Err(UpdateError::Http(format!("Release 资产名称无效：{name}")));
    }
    if asset.size == 0 {
        return Err(UpdateError::Size(format!("Release 资产缺少大小：{name}")));
    }
    if !is_sha256_hex(&asset.sha256) {
        return Err(UpdateError::Checksum(format!(
            "Release 资产缺少有效 SHA-256：{name}"
        )));
    }
    require_https_url(&asset.download_url)?;
    Ok(())
}

/// 流式读取已下载文件，校验体积预算、标注大小与 SHA-256。
fn verify_downloaded_file(
    path: &Path,
    expected_sha256: &str,
    expected_size: Option<u64>,
    budget: u64,
) -> Result<(), UpdateError> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut received = 0u64;
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        received += read as u64;
        if received > budget {
            return Err(UpdateError::Size(format!(
                "下载文件超过体积预算 {budget} 字节，已停止。"
            )));
        }
        hasher.update(&buffer[..read]);
    }
    if let Some(expected) = expected_size {
        if received != expected {
            return Err(UpdateError::Size(format!(
                "下载不完整：应为 {expected} 字节，实际 {received} 字节。"
            )));
        }
    }
    let digest: [u8; 32] = hasher.finalize().into();
    let actual = hex_lower(&digest);
    if !actual.eq_ignore_ascii_case(expected_sha256) {
        return Err(UpdateError::Hash(
            "下载文件 SHA-256 校验失败，未执行替换。".to_owned(),
        ));
    }
    Ok(())
}

fn hex_lower(bytes: &[u8]) -> String {
    let mut hex = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

// ---------------------------------------------------------------------------
// Windows curl 实现
// ---------------------------------------------------------------------------

/// 生产传输实现：使用 `%SystemRoot%\System32\curl.exe`，不落地任何依赖。
#[derive(Debug, Clone)]
pub struct CurlTransport {
    curl: PathBuf,
    connect_timeout_secs: u64,
    transfer_timeout_secs: u64,
}

impl CurlTransport {
    pub fn new() -> Self {
        Self {
            curl: system32_curl(),
            connect_timeout_secs: DEFAULT_CONNECT_TIMEOUT_SECS,
            transfer_timeout_secs: DEFAULT_TRANSFER_TIMEOUT_SECS,
        }
    }

    pub fn with_curl_path(curl: PathBuf) -> Self {
        Self {
            curl,
            connect_timeout_secs: DEFAULT_CONNECT_TIMEOUT_SECS,
            transfer_timeout_secs: DEFAULT_TRANSFER_TIMEOUT_SECS,
        }
    }

    pub fn with_timeouts(mut self, connect_secs: u64, transfer_secs: u64) -> Self {
        self.connect_timeout_secs = connect_secs;
        self.transfer_timeout_secs = transfer_secs;
        self
    }

    pub fn curl_path(&self) -> &Path {
        &self.curl
    }
}

impl Default for CurlTransport {
    fn default() -> Self {
        Self::new()
    }
}

fn system32_curl() -> PathBuf {
    let root = std::env::var_os("SystemRoot")
        .or_else(|| std::env::var_os("WINDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    root.join("System32").join("curl.exe")
}

fn curl_error(output: &std::process::Output) -> UpdateError {
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stderr = stderr.trim();
    let code = output
        .status
        .code()
        .map(|code| code.to_string())
        .unwrap_or_else(|| "异常退出".to_owned());
    if stderr.is_empty() {
        UpdateError::Http(format!("curl 退出码 {code}。"))
    } else {
        UpdateError::Http(format!("curl 退出码 {code}：{stderr}"))
    }
}

/// curl 公共安全参数：静默、失败即退、跟随重定向但只允许 HTTPS、
/// 连接与传输超时。
fn curl_common_args(connect_secs: u64, transfer_secs: u64) -> Vec<OsString> {
    vec![
        "--disable".into(),
        "--silent".into(),
        "--show-error".into(),
        "--fail".into(),
        "--location".into(),
        "--proto".into(),
        "=https".into(),
        "--proto-redir".into(),
        "=https".into(),
        "--connect-timeout".into(),
        connect_secs.to_string().into(),
        "--max-time".into(),
        transfer_secs.to_string().into(),
    ]
}

fn curl_fetch_args(
    url: &str,
    output: &Path,
    cap: u64,
    connect_secs: u64,
    transfer_secs: u64,
) -> Vec<OsString> {
    let mut args = curl_common_args(connect_secs, transfer_secs);
    args.push("--output".into());
    args.push(output.as_os_str().to_owned());
    args.push("--max-filesize".into());
    args.push(cap.to_string().into());
    args.push(url.into());
    args
}

fn curl_download_args(
    url: &str,
    staging: &Path,
    budget: u64,
    connect_secs: u64,
    transfer_secs: u64,
) -> Vec<OsString> {
    let mut args = curl_common_args(connect_secs, transfer_secs);
    args.push("--output".into());
    args.push(staging.as_os_str().to_owned());
    args.push("--max-filesize".into());
    args.push(budget.to_string().into());
    args.push(url.into());
    args
}

impl Transport for CurlTransport {
    fn fetch(&self, url: &str, cap: u64) -> Result<Vec<u8>, UpdateError> {
        require_https_url(url)?;
        let staging = tempfile::Builder::new()
            .prefix(".mousepointer-fetch-")
            .tempfile()?
            .into_temp_path();
        let staging_path = staging.to_path_buf();

        let output = Command::new(&self.curl)
            .args(curl_fetch_args(
                url,
                &staging_path,
                cap,
                self.connect_timeout_secs,
                self.transfer_timeout_secs,
            ))
            .output()?;
        if !output.status.success() {
            return Err(curl_error(&output));
        }

        let bytes = fs::read(&staging_path)?;
        if bytes.len() as u64 > cap {
            return Err(UpdateError::Size(format!("响应超过 {cap} 字节，已停止。")));
        }
        Ok(bytes)
    }

    fn download(&self, request: &DownloadRequest<'_>) -> Result<(), UpdateError> {
        require_https_url(request.url)?;
        let output = Command::new(&self.curl)
            .args(curl_download_args(
                request.url,
                request.staging,
                request.budget,
                self.connect_timeout_secs,
                self.transfer_timeout_secs,
            ))
            .output()?;
        if !output.status.success() {
            return Err(curl_error(&output));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashMap;

    const HASH: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    #[derive(Default)]
    struct MockTransport {
        fetch_responses: HashMap<String, Vec<u8>>,
        download_payloads: HashMap<String, Vec<u8>>,
        fetch_calls: RefCell<Vec<(String, u64)>>,
        download_calls: RefCell<Vec<(String, u64)>>,
    }

    impl MockTransport {
        fn new() -> Self {
            Self::default()
        }

        fn with_response(mut self, url: &str, body: Vec<u8>) -> Self {
            self.fetch_responses.insert(url.to_owned(), body);
            self
        }

        fn with_download(mut self, url: &str, body: Vec<u8>) -> Self {
            self.download_payloads.insert(url.to_owned(), body);
            self
        }
    }

    impl Transport for MockTransport {
        fn fetch(&self, url: &str, cap: u64) -> Result<Vec<u8>, UpdateError> {
            self.fetch_calls.borrow_mut().push((url.to_owned(), cap));
            let body = self
                .fetch_responses
                .get(url)
                .cloned()
                .unwrap_or_else(|| panic!("unexpected fetch: {url}"));
            if body.len() as u64 > cap {
                return Err(UpdateError::Size(format!("响应超过 {cap} 字节")));
            }
            Ok(body)
        }

        fn download(&self, request: &DownloadRequest<'_>) -> Result<(), UpdateError> {
            self.download_calls
                .borrow_mut()
                .push((request.url.to_owned(), request.budget));
            let body = self
                .download_payloads
                .get(request.url)
                .cloned()
                .unwrap_or_else(|| panic!("unexpected download: {}", request.url));
            fs::write(request.staging, body)?;
            Ok(())
        }
    }

    fn test_sha256(data: &[u8]) -> String {
        let digest: [u8; 32] = Sha256::digest(data).into();
        hex_lower(&digest)
    }

    fn asset(name: &str) -> GitHubAsset {
        GitHubAsset {
            name: name.to_owned(),
            download_url: format!("https://example.com/{name}"),
            size: 0,
            digest: None,
        }
    }

    fn release(assets: Vec<GitHubAsset>) -> GitHubRelease {
        GitHubRelease {
            tag_name: "v2.7.0".to_owned(),
            name: String::new(),
            body: String::new(),
            html_url: String::new(),
            draft: false,
            prerelease: false,
            assets,
        }
    }

    #[test]
    fn version_tuple_and_newer() {
        assert_eq!(version_tuple("v2.7.0"), vec![2, 7, 0]);
        assert_eq!(version_tuple("2.7.0-beta.1"), vec![2, 7, 0, 1]);
        assert!(is_newer_version("v2.7.0", "2.6.0"));
        assert!(!is_newer_version("v2.6.0", "2.7.0"));
        assert!(!is_newer_version("v2.7.0", "v2.7.0"));
        assert!(is_newer_version("v2.10.0", "v2.9.9"));
    }

    #[test]
    fn parse_repo_forms() {
        assert_eq!(
            parse_github_repo("https://github.com/yuanyue1234/MousePointer.git").unwrap(),
            ("yuanyue1234".to_owned(), "MousePointer".to_owned())
        );
        assert_eq!(
            parse_github_repo("git@github.com:yuanyue1234/MousePointer.git").unwrap(),
            ("yuanyue1234".to_owned(), "MousePointer".to_owned())
        );
        assert!(parse_github_repo("https://example.com/owner/repo").is_err());
    }

    #[test]
    fn choose_asset_recognizes_rust_assets() {
        let release = release(vec![
            asset(PORTABLE_ASSET_NAME),
            asset(INSTALLER_ASSET_NAME),
        ]);
        assert_eq!(
            choose_asset(&release, Flavor::Portable).unwrap().name,
            PORTABLE_ASSET_NAME
        );
        assert_eq!(
            choose_asset(&release, Flavor::Installer).unwrap().name,
            INSTALLER_ASSET_NAME
        );
    }

    #[test]
    fn choose_asset_missing_is_error() {
        let release = release(vec![asset(PORTABLE_ASSET_NAME)]);
        assert!(matches!(
            choose_asset(&release, Flavor::Installer),
            Err(UpdateError::NoAsset(_))
        ));
    }

    #[test]
    fn detect_flavor_maps_installer_name() {
        assert_eq!(detect_flavor("鼠标指针配置管理器.exe"), Flavor::Installer);
        assert_eq!(
            detect_flavor("MousePointer_Rust_Installer.exe"),
            Flavor::Installer
        );
        assert_eq!(
            detect_flavor("MousePointer_Rust_Portable.exe"),
            Flavor::Portable
        );
        assert_eq!(detect_flavor("mousepointer.exe"), Flavor::Portable);
    }

    #[test]
    fn resolve_checksum_prefers_api_digest() {
        let mut portable = asset(PORTABLE_ASSET_NAME);
        portable.digest = Some(format!("sha256:{HASH}"));
        let release = release(vec![portable.clone()]);
        let transport = MockTransport::new();
        let hex = resolve_checksum(&release, &portable, &transport).unwrap();
        assert_eq!(hex, HASH);
        assert!(transport.fetch_calls.borrow().is_empty());
    }

    #[test]
    fn resolve_checksum_reads_manifest() {
        let portable = asset(PORTABLE_ASSET_NAME);
        let mut manifest = asset(CHECKSUMS_ASSET_NAME);
        manifest.download_url = "https://example.com/SHA256SUMS.txt".to_owned();
        let release = release(vec![portable.clone(), manifest]);

        let payload = format!("{HASH} *{PORTABLE_ASSET_NAME}\n");
        let transport = MockTransport::new()
            .with_response("https://example.com/SHA256SUMS.txt", payload.into_bytes());
        let hex = resolve_checksum(&release, &portable, &transport).unwrap();
        assert_eq!(hex, HASH);
    }

    #[test]
    fn resolve_checksum_reads_sidecar() {
        let portable = asset(PORTABLE_ASSET_NAME);
        let mut sidecar = asset(&format!("{PORTABLE_ASSET_NAME}.sha256"));
        sidecar.download_url = format!("https://example.com/{PORTABLE_ASSET_NAME}.sha256");
        let release = release(vec![portable.clone(), sidecar]);

        let payload = format!("{HASH}  {PORTABLE_ASSET_NAME}\n");
        let transport = MockTransport::new().with_response(
            &format!("https://example.com/{PORTABLE_ASSET_NAME}.sha256"),
            payload.into_bytes(),
        );
        let hex = resolve_checksum(&release, &portable, &transport).unwrap();
        assert_eq!(hex, HASH);
    }

    #[test]
    fn resolve_checksum_missing_is_error() {
        let portable = asset(PORTABLE_ASSET_NAME);
        let release = release(vec![portable.clone()]);
        let transport = MockTransport::new();
        assert!(matches!(
            resolve_checksum(&release, &portable, &transport),
            Err(UpdateError::Checksum(_))
        ));
    }

    #[test]
    fn check_latest_release_parses_api_response() {
        let payload = serde_json::json!({
            "tag_name": "v2.7.0",
            "name": "MousePointer v2.7.0",
            "body": "修复若干问题",
            "html_url": "https://github.com/yuanyue1234/MousePointer/releases/tag/v2.7.0",
            "draft": false,
            "prerelease": false,
            "assets": [
                {
                    "name": PORTABLE_ASSET_NAME,
                    "browser_download_url": "https://example.com/MousePointer_Rust_Portable.exe",
                    "size": 128,
                    "digest": format!("sha256:{HASH}")
                },
                {
                    "name": INSTALLER_ASSET_NAME,
                    "browser_download_url": "https://example.com/MousePointer_Rust_Installer.exe",
                    "size": 256,
                    "digest": format!("sha256:{HASH}")
                }
            ]
        })
        .to_string()
        .into_bytes();
        let transport = MockTransport::new().with_response(&default_latest_release_url(), payload);

        let check = check_latest_release(&transport, "2.6.0", Flavor::Portable).unwrap();
        assert!(check.available);
        assert_eq!(check.tag, "v2.7.0");
        assert_eq!(check.asset.as_ref().unwrap().name, PORTABLE_ASSET_NAME);
        assert_eq!(check.asset.as_ref().unwrap().sha256, HASH);

        let no_update = check_latest_release(&transport, "2.7.0", Flavor::Portable).unwrap();
        assert!(!no_update.available);
        assert!(no_update.asset.is_none());
    }

    #[test]
    fn download_commits_atomically_and_verifies() {
        let dir = tempfile::tempdir().unwrap();
        let payload = b"rust update payload".to_vec();
        let sha = test_sha256(&payload);
        let asset = ReleaseAsset {
            name: PORTABLE_ASSET_NAME.to_owned(),
            download_url: format!("https://example.com/{PORTABLE_ASSET_NAME}"),
            size: payload.len() as u64,
            sha256: sha,
        };

        let transport = MockTransport::new().with_download(&asset.download_url, payload.clone());
        let target = download_asset(&asset, dir.path(), &transport).unwrap();
        assert_eq!(target, dir.path().join(PORTABLE_ASSET_NAME));
        assert_eq!(fs::read(&target).unwrap(), payload);
        // 同目录只留下最终文件，无 .part 残留。
        let names: Vec<_> = dir
            .path()
            .read_dir()
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, vec![std::ffi::OsString::from(PORTABLE_ASSET_NAME)]);
    }

    #[test]
    fn download_rejects_size_mismatch_without_committing() {
        let dir = tempfile::tempdir().unwrap();
        let payload = b"short".to_vec();
        let sha = test_sha256(&payload);
        let asset = ReleaseAsset {
            name: PORTABLE_ASSET_NAME.to_owned(),
            download_url: format!("https://example.com/{PORTABLE_ASSET_NAME}"),
            size: payload.len() as u64 + 1,
            sha256: sha,
        };

        let transport = MockTransport::new().with_download(&asset.download_url, payload);
        let result = download_asset(&asset, dir.path(), &transport);
        assert!(matches!(result, Err(UpdateError::Size(_))));
        assert!(!dir.path().join(PORTABLE_ASSET_NAME).exists());
        assert_eq!(dir.path().read_dir().unwrap().count(), 0);
    }

    #[test]
    fn download_rejects_budget_overflow_without_committing() {
        let dir = tempfile::tempdir().unwrap();
        let payload = vec![0u8; 11];
        let sha = test_sha256(&payload);
        let asset = ReleaseAsset {
            name: PORTABLE_ASSET_NAME.to_owned(),
            download_url: format!("https://example.com/{PORTABLE_ASSET_NAME}"),
            size: payload.len() as u64,
            sha256: sha,
        };

        let transport = MockTransport::new().with_download(&asset.download_url, payload);
        let result = download_asset_with_budget(&asset, dir.path(), 10, &transport);
        assert!(matches!(result, Err(UpdateError::Size(_))));
        assert!(!dir.path().join(PORTABLE_ASSET_NAME).exists());
        assert_eq!(dir.path().read_dir().unwrap().count(), 0);
    }

    #[test]
    fn download_rejects_hash_mismatch_without_committing() {
        let dir = tempfile::tempdir().unwrap();
        let payload = b"tampered".to_vec();
        let asset = ReleaseAsset {
            name: PORTABLE_ASSET_NAME.to_owned(),
            download_url: format!("https://example.com/{PORTABLE_ASSET_NAME}"),
            size: payload.len() as u64,
            sha256: HASH.to_owned(),
        };

        let transport = MockTransport::new().with_download(&asset.download_url, payload);
        let result = download_asset(&asset, dir.path(), &transport);
        assert!(matches!(result, Err(UpdateError::Hash(_))));
        assert!(!dir.path().join(PORTABLE_ASSET_NAME).exists());
        assert_eq!(dir.path().read_dir().unwrap().count(), 0);
    }

    #[test]
    fn download_rejects_non_https_url() {
        let dir = tempfile::tempdir().unwrap();
        let asset = ReleaseAsset {
            name: PORTABLE_ASSET_NAME.to_owned(),
            download_url: format!("http://example.com/{PORTABLE_ASSET_NAME}"),
            size: 1,
            sha256: HASH.to_owned(),
        };
        let transport = MockTransport::new();
        let result = download_asset(&asset, dir.path(), &transport);
        assert!(matches!(result, Err(UpdateError::Http(_))));
        assert!(transport.download_calls.borrow().is_empty());
    }

    #[test]
    fn curl_args_enforce_https_redirects_and_budget() {
        let common = curl_common_args(10, 300);
        let join = |args: &[OsString]| {
            args.iter()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        };
        let common = join(&common);
        assert!(common.contains(&"--proto".to_owned()));
        assert!(common.contains(&"=https".to_owned()));
        assert!(common.contains(&"--proto-redir".to_owned()));
        assert!(common.contains(&"--location".to_owned()));
        assert!(common.contains(&"--connect-timeout".to_owned()));
        assert!(common.contains(&"10".to_owned()));
        assert!(common.contains(&"--max-time".to_owned()));
        assert!(common.contains(&"300".to_owned()));

        let staging = Path::new("C:\\tmp\\update.part");
        let args = join(&curl_download_args(
            "https://example.com/a.exe",
            staging,
            123456,
            10,
            300,
        ));
        assert!(args.contains(&"--max-filesize".to_owned()));
        assert!(args.contains(&"123456".to_owned()));
        assert!(args.contains(&"https://example.com/a.exe".to_owned()));
    }
}
