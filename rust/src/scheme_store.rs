//! Revisioned cursor scheme storage migrated from `cursor_core/schemes.py`.
//!
//! Provides cross-process lockfile compatibility (`.scheme-library.lock` byte `[0, 1)`),
//! safe relative path validation, optimistic CAS revisions, content-addressed asset storage,
//! atomic manifest updates, reversible trash/undo deletion, and unknown-field / `order` preservation.

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    error::Error,
    ffi::OsStr,
    fmt,
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, Write},
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tempfile::Builder;

/// Default cross-process write lock filename shared with legacy Python `cursor_core/schemes.py`.
pub const DEFAULT_LOCK_NAME: &str = ".scheme-library.lock";

/// Default timeout for acquiring the library write lock.
pub const DEFAULT_LOCK_TIMEOUT: Duration = Duration::from_secs(5);

/// Standard Windows cursor role registry keys matching `cursor_core/cursors.py`.
pub const DEFAULT_CURSOR_ROLES: [&str; 17] = [
    "Arrow",
    "Help",
    "AppStarting",
    "Wait",
    "Crosshair",
    "IBeam",
    "NWPen",
    "No",
    "SizeNS",
    "SizeWE",
    "SizeNWSE",
    "SizeNESW",
    "SizeAll",
    "UpArrow",
    "Hand",
    "Pin",
    "Person",
];

static UNIQUE_SEQ: AtomicU64 = AtomicU64::new(1);

/// Errors returned by revisioned scheme storage operations.
#[derive(Debug)]
pub enum SchemeError {
    NotFound(String),
    Manifest(String),
    Conflict(String),
    Io(io::Error),
}

impl SchemeError {
    pub fn is_not_found(&self) -> bool {
        matches!(self, Self::NotFound(_))
    }

    pub fn is_manifest(&self) -> bool {
        matches!(self, Self::Manifest(_))
    }

    pub fn is_conflict(&self) -> bool {
        matches!(self, Self::Conflict(_))
    }
}

impl fmt::Display for SchemeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound(msg) | Self::Manifest(msg) | Self::Conflict(msg) => f.write_str(msg),
            Self::Io(err) => err.fmt(f),
        }
    }
}

impl Error for SchemeError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Io(err) => Some(err),
            _ => None,
        }
    }
}

impl From<io::Error> for SchemeError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

/// Validated, normalized snapshot of a scheme directory and its `scheme.json` manifest.
#[derive(Debug, Clone, PartialEq)]
pub struct SchemeSnapshot {
    pub key: String,
    pub name: String,
    pub scheme_dir: PathBuf,
    pub files: BTreeMap<String, String>,
    pub extras: Vec<String>,
    pub hotspots: BTreeMap<String, (f64, f64)>,
    pub source_files: BTreeMap<String, String>,
    pub revision: u64,
    pub manifest: Map<String, Value>,
}

/// Metadata returned after moving a scheme into the same-volume trash folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeletedScheme {
    pub key: String,
    pub display_name: String,
    pub trash_path: PathBuf,
    pub deleted_at: String,
}

/// RAII guard for the library cross-process byte-range write lock.
pub struct LibraryLockGuard {
    file: File,
}

impl Drop for LibraryLockGuard {
    fn drop(&mut self) {
        #[cfg(windows)]
        {
            let _ = win32_lock::unlock_first_byte(&self.file);
        }
        #[cfg(not(windows))]
        {
            let _ = self.file.unlock();
        }
    }
}

/// Acquires the default `.scheme-library.lock` write lock on `library`.
pub fn library_write_lock(
    library: &Path,
    timeout: Duration,
) -> Result<LibraryLockGuard, SchemeError> {
    library_write_lock_named(library, DEFAULT_LOCK_NAME, timeout)
}

/// Acquires a named byte-range `[0, 1)` write lock compatible with legacy `msvcrt.locking` locks.
pub fn library_write_lock_named(
    library: &Path,
    lock_name: &str,
    timeout: Duration,
) -> Result<LibraryLockGuard, SchemeError> {
    let lock_name = safe_key(lock_name)?;
    fs::create_dir_all(library)?;
    let lock_path = library.join(&lock_name);

    // Match Python's O_CREAT | O_EXCL initialization without truncating any existing legacy lockfile.
    if let Ok(mut created) = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&lock_path)
    {
        let _ = created.write_all(b"\0");
    }

    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .open(&lock_path)?;

    let deadline = Instant::now() + timeout;
    loop {
        if try_lock_first_byte(&file)? {
            return Ok(LibraryLockGuard { file });
        }
        if Instant::now() >= deadline {
            return Err(SchemeError::Conflict(
                "方案库正被其他进程写入，请稍后重试".to_owned(),
            ));
        }
        thread::sleep(Duration::from_millis(50));
    }
}

/// Loads and validates a scheme snapshot from `library/<key>/scheme.json`.
pub fn load_scheme<I, S>(
    library: &Path,
    key: &str,
    allowed_roles: I,
) -> Result<SchemeSnapshot, SchemeError>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let roles = collect_roles(allowed_roles);
    load_scheme_with_roles(library, key, &roles)
}

/// Creates a new empty `resource_only` scheme at revision 1.
pub fn create_scheme<I, S>(
    library: &Path,
    key: &str,
    name: &str,
    allowed_roles: I,
    lock_timeout: Duration,
) -> Result<SchemeSnapshot, SchemeError>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let key = safe_key(key)?;
    let display_name = name.trim();
    if display_name.is_empty() {
        return Err(SchemeError::Manifest("方案显示名称不能为空".to_owned()));
    }
    let roles = collect_roles(allowed_roles);

    let _lock = library_write_lock(library, lock_timeout)?;
    let scheme_dir = library.join(&key);
    let manifest_path = scheme_dir.join("scheme.json");
    if scheme_dir.exists() || manifest_path.exists() {
        return Err(SchemeError::Conflict(format!("方案已存在：{key}")));
    }

    fs::create_dir_all(&scheme_dir)?;
    let now = current_iso_timestamp();
    let mut manifest = Map::new();
    manifest.insert("name".to_owned(), Value::String(display_name.to_owned()));
    manifest.insert("files".to_owned(), Value::Object(Map::new()));
    manifest.insert("extras".to_owned(), Value::Array(Vec::new()));
    manifest.insert("resource_only".to_owned(), Value::Bool(true));
    manifest.insert("revision".to_owned(), json!(1));
    manifest.insert("created_at".to_owned(), Value::String(now.clone()));
    manifest.insert("saved_at".to_owned(), Value::String(now));
    manifest.insert("order".to_owned(), json!(unix_timestamp_f64()));

    if let Err(err) = write_json_atomic(&manifest_path, &manifest) {
        let _ = fs::remove_dir(&scheme_dir);
        return Err(err);
    }
    load_scheme_with_roles(library, &key, &roles)
}

/// Updates a scheme's display `name` without renaming its storage `key`, enforcing optional CAS revision.
pub fn rename_scheme_display<I, S>(
    library: &Path,
    key: &str,
    display_name: &str,
    allowed_roles: I,
    expected_revision: Option<u64>,
    lock_timeout: Duration,
) -> Result<SchemeSnapshot, SchemeError>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let key = safe_key(key)?;
    let display_name = display_name.trim();
    if display_name.is_empty() {
        return Err(SchemeError::Manifest("方案显示名称不能为空".to_owned()));
    }
    let roles = collect_roles(allowed_roles);

    let _lock = library_write_lock(library, lock_timeout)?;
    let snapshot = load_scheme_with_roles(library, &key, &roles)?;
    check_expected_revision(expected_revision, snapshot.revision)?;

    let mut manifest = snapshot.manifest.clone();
    manifest.insert("name".to_owned(), Value::String(display_name.to_owned()));
    manifest.insert("revision".to_owned(), json!(snapshot.revision + 1));
    manifest.insert(
        "saved_at".to_owned(),
        Value::String(current_iso_timestamp()),
    );

    write_json_atomic(&snapshot.scheme_dir.join("scheme.json"), &manifest)?;
    load_scheme_with_roles(library, &key, &roles)
}

/// Atomically moves a scheme directory into `trash_root` (default `<library>/../scheme_trash`) for undo.
pub fn delete_scheme_to_trash<I, S>(
    library: &Path,
    key: &str,
    allowed_roles: I,
    trash_root: Option<&Path>,
    lock_timeout: Duration,
) -> Result<DeletedScheme, SchemeError>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let key = safe_key(key)?;
    let roles = collect_roles(allowed_roles);
    let trash_dir = match trash_root {
        Some(path) => path.to_path_buf(),
        None => library
            .parent()
            .ok_or_else(|| SchemeError::Manifest("无法确定回收区目录".to_owned()))?
            .join("scheme_trash"),
    };

    let _lock = library_write_lock(library, lock_timeout)?;
    let snapshot = load_scheme_with_roles(library, &key, &roles)?;
    fs::create_dir_all(&trash_dir)?;

    let deleted_at = current_iso_timestamp();
    let target = unique_trash_path(&trash_dir, &key);
    fs::rename(&snapshot.scheme_dir, &target)?;

    let mut metadata = Map::new();
    metadata.insert("key".to_owned(), Value::String(key.clone()));
    metadata.insert(
        "display_name".to_owned(),
        Value::String(snapshot.name.clone()),
    );
    metadata.insert("deleted_at".to_owned(), Value::String(deleted_at.clone()));

    if let Err(err) = write_json_atomic(&target.join(".deleted.json"), &metadata) {
        let _ = fs::rename(&target, &snapshot.scheme_dir);
        return Err(err);
    }

    Ok(DeletedScheme {
        key,
        display_name: snapshot.name,
        trash_path: target,
        deleted_at,
    })
}

/// Restores a previously deleted scheme from its trash directory back into `library`.
pub fn restore_deleted_scheme<I, S>(
    library: &Path,
    trash_path: &Path,
    allowed_roles: I,
    lock_timeout: Duration,
) -> Result<SchemeSnapshot, SchemeError>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let roles = collect_roles(allowed_roles);
    let metadata = load_manifest(&trash_path.join(".deleted.json"))?;
    let raw_key = metadata.get("key").and_then(Value::as_str).unwrap_or("");
    let key = safe_key(raw_key)?;

    let _lock = library_write_lock(library, lock_timeout)?;
    if !trash_path.is_dir() {
        return Err(SchemeError::NotFound(format!(
            "回收区中没有找到方案：{key}"
        )));
    }
    let manifest = load_manifest(&trash_path.join("scheme.json"))?;
    snapshot_from_manifest(&key, trash_path, &manifest, &roles)?;

    let target = library.join(&key);
    if target.exists() {
        return Err(SchemeError::Conflict(format!(
            "无法恢复，方案 key 已存在：{key}"
        )));
    }

    fs::rename(trash_path, &target)?;
    let marker = target.join(".deleted.json");
    if let Err(err) = fs::remove_file(&marker)
        && err.kind() != io::ErrorKind::NotFound
    {
        let _ = fs::rename(&target, trash_path);
        return Err(SchemeError::Io(err));
    }

    load_scheme_with_roles(library, &key, &roles)
}

/// Commits a staged `prepared_dir` + `manifest` into `library/<key>` with CAS revision check,
/// content-addressed asset deduplication, unknown-field & `order` preservation, and `source_files` validation.
pub fn commit_prepared_scheme<I, S>(
    library: &Path,
    key: &str,
    prepared_dir: &Path,
    manifest: &Map<String, Value>,
    allowed_roles: I,
    expected_revision: Option<u64>,
    lock_timeout: Duration,
) -> Result<SchemeSnapshot, SchemeError>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let key = safe_key(key)?;
    let roles = collect_roles(allowed_roles);
    let staged = validate_prepared_inputs(prepared_dir, manifest, &roles)?;

    let _lock = library_write_lock(library, lock_timeout)?;
    let scheme_dir = library.join(&key);
    let old_path = scheme_dir.join("scheme.json");

    let old_manifest = if old_path.exists() {
        let loaded = load_manifest(&old_path)?;
        snapshot_from_manifest(&key, &scheme_dir, &loaded, &roles)?;
        loaded
    } else {
        Map::new()
    };

    let old_revision = parse_revision(&old_manifest)?;
    check_expected_revision(expected_revision, old_revision)?;
    validate_hotspots_and_size(manifest, &roles)?;

    let created_new_dir = !scheme_dir.exists();
    if created_new_dir {
        fs::create_dir_all(&scheme_dir)?;
    }

    let commit_result: Result<(), SchemeError> = (|| {
        let mut committed_files = Map::new();
        let mut committed_by_prepared = BTreeMap::new();
        for (reg_name, (rel, source)) in &staged.files {
            let committed = copy_content_addressed(source, &scheme_dir, "assets")?;
            committed_by_prepared.insert(rel.clone(), committed.clone());
            committed_files.insert(reg_name.clone(), Value::String(committed));
        }

        let mut committed_extras = Vec::with_capacity(staged.extras.len());
        for (rel, source) in &staged.extras {
            let committed = copy_content_addressed(source, &scheme_dir, "extras")?;
            committed_by_prepared.insert(rel.clone(), committed.clone());
            committed_extras.push(Value::String(committed));
        }

        let mut committed_sources = Map::new();
        for (generated_rel, source_path) in &staged.sources {
            let committed_target = committed_by_prepared.get(generated_rel).ok_or_else(|| {
                SchemeError::Manifest(format!("待提交原图关联没有对应资源：{generated_rel}"))
            })?;
            let committed_src = copy_content_addressed(source_path, &scheme_dir, "sources")?;
            committed_sources.insert(committed_target.clone(), Value::String(committed_src));
        }

        let merged = merge_committed_manifest(
            &key,
            &old_manifest,
            old_revision,
            manifest,
            committed_files,
            committed_extras,
            committed_sources,
        );
        let candidate = snapshot_from_manifest(&key, &scheme_dir, &merged, &roles)?;
        write_json_atomic(&old_path, &candidate.manifest)
    })();

    if let Err(err) = commit_result {
        if created_new_dir {
            let _ = fs::remove_dir_all(&scheme_dir);
        }
        return Err(err);
    }

    load_scheme_with_roles(library, &key, &roles)
}

// ---------------------------------------------------------------------------
// Validation & manifest helpers
// ---------------------------------------------------------------------------

struct PreparedInputs {
    files: BTreeMap<String, (String, PathBuf)>,
    extras: Vec<(String, PathBuf)>,
    sources: BTreeMap<String, PathBuf>,
}

fn collect_roles<I, S>(allowed_roles: I) -> BTreeSet<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    allowed_roles
        .into_iter()
        .map(|s| s.as_ref().to_owned())
        .collect()
}

fn load_scheme_with_roles(
    library: &Path,
    key: &str,
    roles: &BTreeSet<String>,
) -> Result<SchemeSnapshot, SchemeError> {
    let key = safe_key(key)?;
    let scheme_dir = library.join(&key);
    let manifest = load_manifest(&scheme_dir.join("scheme.json"))?;
    snapshot_from_manifest(&key, &scheme_dir, &manifest, roles)
}

fn safe_key(key: &str) -> Result<String, SchemeError> {
    let value = key.trim();
    let path = Path::new(value);
    let single_normal = path.components().count() == 1
        && matches!(path.components().next(), Some(Component::Normal(_)));
    let valid_name = path.file_name() == Some(OsStr::new(value));
    if value.is_empty()
        || value == "."
        || value == ".."
        || value.contains('/')
        || value.contains('\\')
        || value.contains(':')
        || value.contains('\0')
        || !single_normal
        || !valid_name
    {
        return Err(SchemeError::Manifest(format!("无效方案 key：{key}")));
    }
    Ok(value.to_owned())
}

fn safe_relative_path(
    root: &Path,
    value: &str,
    require_file: bool,
) -> Result<(String, PathBuf), SchemeError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(SchemeError::Manifest(
            "方案资源路径必须是非空字符串".to_owned(),
        ));
    }
    let normalized = trimmed.replace('\\', "/");
    if normalized.starts_with('/') || normalized.contains(':') || normalized.contains('\0') {
        return Err(SchemeError::Manifest(format!("方案资源路径越界：{value}")));
    }

    let mut segments = Vec::new();
    for seg in normalized.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return Err(SchemeError::Manifest(format!("方案资源路径越界：{value}")));
        }
        segments.push(seg);
    }
    if segments.is_empty() {
        return Err(SchemeError::Manifest(format!("方案资源路径越界：{value}")));
    }

    let rel_posix = segments.join("/");
    let mut rel_path = PathBuf::new();
    for seg in &segments {
        rel_path.push(seg);
    }
    let target = root.join(&rel_path);

    if root.exists() {
        let canon_root = fs::canonicalize(root)?;
        match fs::canonicalize(&target) {
            Ok(canon_target) => {
                if !canon_target.starts_with(&canon_root) || canon_target == canon_root {
                    return Err(SchemeError::Manifest(format!("方案资源路径越界：{value}")));
                }
                if require_file && !canon_target.is_file() {
                    return Err(SchemeError::Manifest(format!("方案资源不存在：{value}")));
                }
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                verify_existing_ancestors_within(root, &canon_root, &target, value)?;
                if require_file {
                    return Err(SchemeError::Manifest(format!("方案资源不存在：{value}")));
                }
            }
            Err(err) => return Err(SchemeError::Io(err)),
        }
    } else if require_file {
        return Err(SchemeError::Manifest(format!("方案资源不存在：{value}")));
    }

    Ok((rel_posix, target))
}

fn verify_existing_ancestors_within(
    root: &Path,
    canon_root: &Path,
    target: &Path,
    raw_value: &str,
) -> Result<(), SchemeError> {
    let mut current = target.parent();
    while let Some(dir) = current {
        if dir == root {
            return Ok(());
        }
        if dir.exists() {
            let canon_dir = fs::canonicalize(dir)?;
            if !canon_dir.starts_with(canon_root) {
                return Err(SchemeError::Manifest(format!(
                    "方案资源路径越界：{raw_value}"
                )));
            }
            return Ok(());
        }
        current = dir.parent();
    }
    Ok(())
}

fn load_manifest(path: &Path) -> Result<Map<String, Value>, SchemeError> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            return Err(SchemeError::NotFound(format!(
                "方案清单不存在：{}",
                path.display()
            )));
        }
        Err(err) => return Err(SchemeError::Io(err)),
    };
    let clean = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    let parsed: Value = serde_json::from_slice(clean)
        .map_err(|_| SchemeError::Manifest(format!("无法读取 JSON：{}", path.display())))?;
    match parsed {
        Value::Object(map) => Ok(map),
        _ => Err(SchemeError::Manifest(format!(
            "JSON 顶层必须是对象：{}",
            path.display()
        ))),
    }
}

fn parse_revision(manifest: &Map<String, Value>) -> Result<u64, SchemeError> {
    match manifest.get("revision") {
        None => Ok(0),
        Some(Value::Number(n)) => n
            .as_u64()
            .ok_or_else(|| SchemeError::Manifest("方案 revision 必须是非负整数".to_owned())),
        Some(_) => Err(SchemeError::Manifest(
            "方案 revision 必须是非负整数".to_owned(),
        )),
    }
}

fn check_expected_revision(expected: Option<u64>, actual: u64) -> Result<(), SchemeError> {
    if let Some(exp) = expected
        && exp != actual
    {
        return Err(SchemeError::Conflict(format!(
            "方案已被其他操作更新：期望 revision {exp}，当前为 {actual}"
        )));
    }
    Ok(())
}

fn parse_hotspots(
    value: Option<&Value>,
    roles: &BTreeSet<String>,
) -> Result<BTreeMap<String, (f64, f64)>, SchemeError> {
    let map = match value {
        None => return Ok(BTreeMap::new()),
        Some(Value::Object(map)) => map,
        Some(_) => return Err(SchemeError::Manifest("方案 hotspots 必须是对象".to_owned())),
    };
    let mut hotspots = BTreeMap::new();
    for (reg_name, point) in map {
        if !roles.contains(reg_name) {
            continue;
        }
        let arr = match point {
            Value::Array(arr) if arr.len() == 2 => arr,
            _ => return Err(SchemeError::Manifest(format!("热点格式无效：{reg_name}"))),
        };
        let x = arr[0]
            .as_f64()
            .ok_or_else(|| SchemeError::Manifest(format!("热点格式无效：{reg_name}")))?;
        let y = arr[1]
            .as_f64()
            .ok_or_else(|| SchemeError::Manifest(format!("热点格式无效：{reg_name}")))?;
        if !(0.0..=1.0).contains(&x) || !(0.0..=1.0).contains(&y) {
            return Err(SchemeError::Manifest(format!("热点坐标越界：{reg_name}")));
        }
        hotspots.insert(reg_name.clone(), (x, y));
    }
    Ok(hotspots)
}

fn validate_cursor_size_pixels(manifest: &Map<String, Value>) -> Result<(), SchemeError> {
    match manifest.get("cursor_size_pixels") {
        None | Some(Value::Null) => Ok(()),
        Some(Value::Number(n)) => {
            let Some(size) = n.as_u64() else {
                return Err(SchemeError::Manifest(
                    "方案 cursor_size_pixels 必须是 32 到 256 之间、步进为 16 的整数".to_owned(),
                ));
            };
            if !(32..=256).contains(&size) || (size - 32) % 16 != 0 {
                return Err(SchemeError::Manifest(
                    "方案 cursor_size_pixels 必须是 32 到 256 之间、步进为 16 的整数".to_owned(),
                ));
            }
            Ok(())
        }
        Some(_) => Err(SchemeError::Manifest(
            "方案 cursor_size_pixels 必须是 32 到 256 之间、步进为 16 的整数".to_owned(),
        )),
    }
}

fn validate_hotspots_and_size(
    manifest: &Map<String, Value>,
    roles: &BTreeSet<String>,
) -> Result<(), SchemeError> {
    parse_hotspots(manifest.get("hotspots"), roles)?;
    validate_cursor_size_pixels(manifest)
}

fn snapshot_from_manifest(
    key: &str,
    scheme_dir: &Path,
    manifest: &Map<String, Value>,
    roles: &BTreeSet<String>,
) -> Result<SchemeSnapshot, SchemeError> {
    let files_map = match manifest.get("files") {
        None => None,
        Some(Value::Object(map)) => Some(map),
        Some(_) => return Err(SchemeError::Manifest("方案 files 必须是对象".to_owned())),
    };
    let mut files = BTreeMap::new();
    if let Some(map) = files_map {
        for (reg_name, val) in map {
            if !roles.contains(reg_name) {
                return Err(SchemeError::Manifest(format!(
                    "方案包含未知鼠标角色：{reg_name}"
                )));
            }
            let raw = val
                .as_str()
                .ok_or_else(|| SchemeError::Manifest("方案资源路径必须是非空字符串".to_owned()))?;
            let (rel, _) = safe_relative_path(scheme_dir, raw, true)?;
            files.insert(reg_name.clone(), rel);
        }
    }

    let extras_arr = match manifest.get("extras") {
        None => None,
        Some(Value::Array(arr)) => Some(arr),
        Some(_) => return Err(SchemeError::Manifest("方案 extras 必须是数组".to_owned())),
    };
    let mut extras = Vec::new();
    if let Some(arr) = extras_arr {
        for val in arr {
            let raw = val
                .as_str()
                .ok_or_else(|| SchemeError::Manifest("方案资源路径必须是非空字符串".to_owned()))?;
            let (rel, _) = safe_relative_path(scheme_dir, raw, true)?;
            extras.push(rel);
        }
    }

    let hotspots = parse_hotspots(manifest.get("hotspots"), roles)?;

    let source_map = match manifest.get("source_files") {
        None => None,
        Some(Value::Object(map)) => Some(map),
        Some(_) => {
            return Err(SchemeError::Manifest(
                "方案 source_files 必须是对象".to_owned(),
            ));
        }
    };
    let mut active_resources: BTreeSet<&str> = files.values().map(String::as_str).collect();
    active_resources.extend(extras.iter().map(String::as_str));

    let mut source_files = BTreeMap::new();
    if let Some(map) = source_map {
        for (generated_raw, source_val) in map {
            let (gen_rel, _) = safe_relative_path(scheme_dir, generated_raw, true)?;
            let source_raw = source_val
                .as_str()
                .ok_or_else(|| SchemeError::Manifest("方案资源路径必须是非空字符串".to_owned()))?;
            let (src_rel, _) = safe_relative_path(scheme_dir, source_raw, true)?;
            if !active_resources.contains(gen_rel.as_str()) {
                return Err(SchemeError::Manifest(format!(
                    "原图关联没有对应的有效资源：{generated_raw}"
                )));
            }
            source_files.insert(gen_rel, src_rel);
        }
    }

    let display_name = match manifest.get("name") {
        None => key.to_owned(),
        Some(Value::String(s)) if !s.trim().is_empty() => s.trim().to_owned(),
        _ => return Err(SchemeError::Manifest("方案显示名称不能为空".to_owned())),
    };

    validate_cursor_size_pixels(manifest)?;
    let revision = parse_revision(manifest)?;

    let mut normalized = manifest.clone();
    normalized.insert(
        "files".to_owned(),
        Value::Object(
            files
                .iter()
                .map(|(k, v)| (k.clone(), Value::String(v.clone())))
                .collect(),
        ),
    );
    normalized.insert(
        "extras".to_owned(),
        Value::Array(extras.iter().cloned().map(Value::String).collect()),
    );
    if !hotspots.is_empty() {
        let hs_obj = hotspots
            .iter()
            .map(|(k, (x, y))| (k.clone(), json!([x, y])))
            .collect();
        normalized.insert("hotspots".to_owned(), Value::Object(hs_obj));
    } else if normalized.contains_key("hotspots") {
        normalized.insert("hotspots".to_owned(), Value::Object(Map::new()));
    }
    normalized.insert("revision".to_owned(), json!(revision));
    if !source_files.is_empty() {
        let sf_obj = source_files
            .iter()
            .map(|(k, v)| (k.clone(), Value::String(v.clone())))
            .collect();
        normalized.insert("source_files".to_owned(), Value::Object(sf_obj));
    } else if normalized.contains_key("source_files") {
        normalized.insert("source_files".to_owned(), Value::Object(Map::new()));
    }

    Ok(SchemeSnapshot {
        key: key.to_owned(),
        name: display_name,
        scheme_dir: scheme_dir.to_path_buf(),
        files,
        extras,
        hotspots,
        source_files,
        revision,
        manifest: normalized,
    })
}

fn validate_prepared_inputs(
    prepared_dir: &Path,
    manifest: &Map<String, Value>,
    roles: &BTreeSet<String>,
) -> Result<PreparedInputs, SchemeError> {
    let files_map = match manifest.get("files") {
        None => None,
        Some(Value::Object(map)) => Some(map),
        Some(_) => {
            return Err(SchemeError::Manifest(
                "待提交 files/extras 格式无效".to_owned(),
            ));
        }
    };
    let extras_arr = match manifest.get("extras") {
        None => None,
        Some(Value::Array(arr)) => Some(arr),
        Some(_) => {
            return Err(SchemeError::Manifest(
                "待提交 files/extras 格式无效".to_owned(),
            ));
        }
    };

    let mut files = BTreeMap::new();
    let mut active_prepared = BTreeSet::new();
    if let Some(map) = files_map {
        for (reg_name, val) in map {
            if !roles.contains(reg_name) {
                return Err(SchemeError::Manifest(
                    "待提交方案包含未知鼠标角色".to_owned(),
                ));
            }
            let raw = val
                .as_str()
                .ok_or_else(|| SchemeError::Manifest("方案资源路径必须是非空字符串".to_owned()))?;
            let (rel, path) = safe_relative_path(prepared_dir, raw, true)?;
            active_prepared.insert(rel.clone());
            files.insert(reg_name.clone(), (rel, path));
        }
    }

    let mut extras = Vec::new();
    if let Some(arr) = extras_arr {
        for val in arr {
            let raw = val
                .as_str()
                .ok_or_else(|| SchemeError::Manifest("方案资源路径必须是非空字符串".to_owned()))?;
            let (rel, path) = safe_relative_path(prepared_dir, raw, true)?;
            active_prepared.insert(rel.clone());
            extras.push((rel, path));
        }
    }

    let sources_map = match manifest.get("source_files") {
        None => None,
        Some(Value::Object(map)) => Some(map),
        Some(_) => {
            return Err(SchemeError::Manifest(
                "待提交 source_files 格式无效".to_owned(),
            ));
        }
    };
    let mut sources = BTreeMap::new();
    if let Some(map) = sources_map {
        for (generated_raw, source_val) in map {
            let (gen_rel, _) = safe_relative_path(prepared_dir, generated_raw, true)?;
            let source_raw = source_val
                .as_str()
                .ok_or_else(|| SchemeError::Manifest("方案资源路径必须是非空字符串".to_owned()))?;
            let (_, source_path) = safe_relative_path(prepared_dir, source_raw, true)?;
            if !active_prepared.contains(&gen_rel) {
                return Err(SchemeError::Manifest(format!(
                    "待提交原图关联没有对应资源：{generated_raw}"
                )));
            }
            sources.insert(gen_rel, source_path);
        }
    }

    Ok(PreparedInputs {
        files,
        extras,
        sources,
    })
}

fn merge_committed_manifest(
    key: &str,
    old_manifest: &Map<String, Value>,
    old_revision: u64,
    incoming: &Map<String, Value>,
    committed_files: Map<String, Value>,
    committed_extras: Vec<Value>,
    committed_sources: Map<String, Value>,
) -> Map<String, Value> {
    let mut merged = old_manifest.clone();
    for field in [
        "hotspots",
        "resource_only",
        "import_note",
        "source_files",
        "package_id",
        "cursor_size_pixels",
    ] {
        if let Some(val) = incoming.get(field) {
            merged.insert(field.to_owned(), val.clone());
        } else {
            merged.remove(field);
        }
    }

    let resolved_name = incoming
        .get("name")
        .or_else(|| merged.get("name"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(key)
        .to_owned();
    merged.insert("name".to_owned(), Value::String(resolved_name));

    let has_files = !committed_files.is_empty();
    merged.insert("files".to_owned(), Value::Object(committed_files));
    merged.insert("extras".to_owned(), Value::Array(committed_extras));
    if !committed_sources.is_empty() {
        merged.insert("source_files".to_owned(), Value::Object(committed_sources));
    } else {
        merged.remove("source_files");
    }

    let now = current_iso_timestamp();
    merged.insert("revision".to_owned(), json!(old_revision + 1));
    merged.insert("saved_at".to_owned(), Value::String(now.clone()));

    if !merged.contains_key("order") {
        let order_val = incoming
            .get("order")
            .cloned()
            .unwrap_or_else(|| json!(unix_timestamp_f64()));
        merged.insert("order".to_owned(), order_val);
    }
    if !merged.contains_key("created_at") && old_manifest.is_empty() {
        merged.insert("created_at".to_owned(), Value::String(now));
    }

    if !has_files {
        merged.insert("resource_only".to_owned(), Value::Bool(true));
    } else if !is_json_truthy(incoming.get("resource_only")) {
        merged.remove("resource_only");
    }
    if !is_json_truthy(incoming.get("hotspots")) {
        merged.remove("hotspots");
    }
    merged
}

fn is_json_truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|v| v != 0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(m)) => !m.is_empty(),
    }
}

// ---------------------------------------------------------------------------
// Content-addressed file copy & atomic JSON persistence
// ---------------------------------------------------------------------------

fn sha256_reader<R: Read>(reader: &mut R) -> Result<(String, u64), SchemeError> {
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total += n as u64;
    }
    let digest: [u8; 32] = hasher.finalize().into();
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(hex, "{byte:02x}");
    }
    Ok((hex, total))
}

fn sha256_file(path: &Path) -> Result<(String, u64), SchemeError> {
    let mut file = File::open(path)?;
    sha256_reader(&mut file)
}

fn copy_content_addressed(
    source: &Path,
    target_root: &Path,
    category: &str,
) -> Result<String, SchemeError> {
    if !source.is_file() {
        return Err(SchemeError::Manifest(format!(
            "待提交资源不存在：{}",
            source.display()
        )));
    }
    let (digest, source_len) = sha256_file(source)?;
    let suffix = source
        .extension()
        .map(|ext| format!(".{}", ext.to_string_lossy().to_ascii_lowercase()))
        .unwrap_or_default();
    let file_name = format!("{digest}{suffix}");
    let rel_posix = format!("{category}/{file_name}");
    let target_dir = target_root.join(category);
    let target = target_dir.join(&file_name);
    fs::create_dir_all(&target_dir)?;

    if target.exists() {
        let existing_len = target.metadata()?.len();
        if existing_len != source_len || sha256_file(&target)?.0 != digest {
            return Err(SchemeError::Manifest(format!(
                "内容寻址资源冲突：{rel_posix}"
            )));
        }
        return Ok(rel_posix);
    }

    let mut temp = Builder::new()
        .prefix(&format!(".{file_name}."))
        .suffix(".tmp")
        .tempfile_in(&target_dir)?;

    {
        let mut src_file = File::open(source)?;
        io::copy(&mut src_file, &mut temp)?;
        temp.as_file().flush()?;
        temp.as_file().sync_all()?;
    }

    temp.as_file_mut().seek(io::SeekFrom::Start(0))?;
    let (written_digest, written_len) = sha256_reader(temp.as_file_mut())?;
    if written_digest != digest || written_len != source_len {
        return Err(SchemeError::Manifest(format!(
            "复制后资源校验失败：{}",
            source.display()
        )));
    }

    temp.persist(&target).map_err(|err| err.error)?;
    Ok(rel_posix)
}

fn write_json_atomic(path: &Path, value: &Map<String, Value>) -> Result<(), SchemeError> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;

    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("scheme.json");
    let mut temp = Builder::new()
        .prefix(&format!(".{file_name}."))
        .suffix(".tmp")
        .tempfile_in(parent)?;

    let mut payload = serde_json::to_vec_pretty(value)
        .map_err(|err| SchemeError::Manifest(format!("序列化方案清单失败：{err}")))?;
    payload.push(b'\n');

    temp.write_all(&payload)?;
    temp.as_file().flush()?;
    temp.as_file().sync_all()?;
    temp.persist(path).map_err(|err| err.error)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Timestamps & unique trash naming
// ---------------------------------------------------------------------------

fn unix_timestamp_f64() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

fn unique_trash_path(trash_dir: &Path, key: &str) -> PathBuf {
    loop {
        let millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let seq = UNIQUE_SEQ.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let mut hasher = Sha256::new();
        hasher.update(format!("{key}:{millis}:{pid}:{seq}").as_bytes());
        let bytes: [u8; 32] = hasher.finalize().into();
        let tag = format!(
            "{:02x}{:02x}{:02x}{:02x}",
            bytes[0], bytes[1], bytes[2], bytes[3]
        );
        let candidate = trash_dir.join(format!("{key}--{millis}--{tag}"));
        if !candidate.exists() {
            return candidate;
        }
    }
}

fn current_iso_timestamp() -> String {
    let dur = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let total_secs = dur.as_secs();
    let micros = dur.subsec_micros();
    let days = (total_secs / 86_400) as i64;
    let sod = total_secs % 86_400;
    let hour = sod / 3_600;
    let minute = (sod % 3_600) / 60;
    let second = sod % 60;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{micros:06}Z")
}

fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    (year as i32, m as u32, d as u32)
}

// ---------------------------------------------------------------------------
// Cross-process file locking (Windows LockFileEx byte [0, 1) / Unix flock)
// ---------------------------------------------------------------------------

#[cfg(windows)]
fn try_lock_first_byte(file: &File) -> io::Result<bool> {
    win32_lock::try_lock_first_byte(file)
}

#[cfg(not(windows))]
fn try_lock_first_byte(file: &File) -> io::Result<bool> {
    match file.try_lock() {
        Ok(()) => Ok(true),
        Err(fs::TryLockError::WouldBlock) => Ok(false),
        Err(fs::TryLockError::Error(err)) => Err(err),
    }
}

#[cfg(windows)]
mod win32_lock {
    use std::ffi::c_void;
    use std::fs::File;
    use std::io;
    use std::os::windows::io::AsRawHandle;

    const LOCKFILE_FAIL_IMMEDIATELY: u32 = 0x0000_0001;
    const LOCKFILE_EXCLUSIVE_LOCK: u32 = 0x0000_0002;
    const ERROR_LOCK_VIOLATION: i32 = 33;

    #[repr(C)]
    struct Overlapped {
        internal: usize,
        internal_high: usize,
        offset: u32,
        offset_high: u32,
        h_event: *mut c_void,
    }

    impl Overlapped {
        const fn zeroed() -> Self {
            Self {
                internal: 0,
                internal_high: 0,
                offset: 0,
                offset_high: 0,
                h_event: std::ptr::null_mut(),
            }
        }
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LockFileEx(
            h_file: *mut c_void,
            dw_flags: u32,
            dw_reserved: u32,
            n_number_of_bytes_to_lock_low: u32,
            n_number_of_bytes_to_lock_high: u32,
            lp_overlapped: *mut Overlapped,
        ) -> i32;
        fn UnlockFileEx(
            h_file: *mut c_void,
            dw_reserved: u32,
            n_number_of_bytes_to_unlock_low: u32,
            n_number_of_bytes_to_unlock_high: u32,
            lp_overlapped: *mut Overlapped,
        ) -> i32;
    }

    pub fn try_lock_first_byte(file: &File) -> io::Result<bool> {
        let mut overlapped = Overlapped::zeroed();
        let ok = unsafe {
            LockFileEx(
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

    pub fn unlock_first_byte(file: &File) -> io::Result<()> {
        let mut overlapped = Overlapped::zeroed();
        let ok = unsafe { UnlockFileEx(file.as_raw_handle(), 0, 1, 0, &mut overlapped) };
        if ok != 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Barrier};

    fn prepare_dir(root: &Path, content: &[u8]) -> (PathBuf, Map<String, Value>) {
        let prepared = root.join("prepared");
        fs::create_dir_all(&prepared).unwrap();
        fs::write(prepared.join("arrow.cur"), content).unwrap();

        let mut files = Map::new();
        files.insert("Arrow".to_owned(), Value::String("arrow.cur".to_owned()));

        let mut manifest = Map::new();
        manifest.insert("name".to_owned(), Value::String("Test".to_owned()));
        manifest.insert("files".to_owned(), Value::Object(files));
        manifest.insert("extras".to_owned(), Value::Array(Vec::new()));
        (prepared, manifest)
    }

    #[test]
    fn create_rename_and_reject_duplicate_scheme() {
        let tmp = tempfile::tempdir().unwrap();
        let library = tmp.path().join("schemes");

        let created = create_scheme(
            &library,
            "stable-key",
            "旧名称",
            &DEFAULT_CURSOR_ROLES,
            DEFAULT_LOCK_TIMEOUT,
        )
        .unwrap();
        assert_eq!(created.key, "stable-key");
        assert_eq!(created.name, "旧名称");
        assert_eq!(created.revision, 1);
        assert_eq!(
            created.manifest.get("resource_only"),
            Some(&Value::Bool(true))
        );

        let dup = create_scheme(
            &library,
            "stable-key",
            "重复",
            &DEFAULT_CURSOR_ROLES,
            DEFAULT_LOCK_TIMEOUT,
        );
        assert!(matches!(dup, Err(SchemeError::Conflict(_))));

        let renamed = rename_scheme_display(
            &library,
            "stable-key",
            "新的显示名称",
            &DEFAULT_CURSOR_ROLES,
            Some(created.revision),
            DEFAULT_LOCK_TIMEOUT,
        )
        .unwrap();
        assert_eq!(renamed.key, "stable-key");
        assert_eq!(renamed.name, "新的显示名称");
        assert_eq!(renamed.revision, 2);
        assert_eq!(renamed.scheme_dir, library.join("stable-key"));
        assert!(!library.join("新的显示名称").exists());

        let stale = rename_scheme_display(
            &library,
            "stable-key",
            "过期修改",
            &DEFAULT_CURSOR_ROLES,
            Some(1),
            DEFAULT_LOCK_TIMEOUT,
        );
        assert!(matches!(stale, Err(SchemeError::Conflict(_))));
    }

    #[test]
    fn delete_and_undo_restore_with_conflict_guard() {
        let tmp = tempfile::tempdir().unwrap();
        let library = tmp.path().join("store").join("schemes");
        let created = create_scheme(
            &library,
            "recoverable",
            "可恢复方案",
            &DEFAULT_CURSOR_ROLES,
            DEFAULT_LOCK_TIMEOUT,
        )
        .unwrap();

        let deleted = delete_scheme_to_trash(
            &library,
            &created.key,
            &DEFAULT_CURSOR_ROLES,
            None,
            DEFAULT_LOCK_TIMEOUT,
        )
        .unwrap();
        assert!(!created.scheme_dir.exists());
        assert!(deleted.trash_path.is_dir());
        assert_eq!(
            deleted.trash_path.parent(),
            Some(tmp.path().join("store").join("scheme_trash").as_path())
        );

        let restored = restore_deleted_scheme(
            &library,
            &deleted.trash_path,
            &DEFAULT_CURSOR_ROLES,
            DEFAULT_LOCK_TIMEOUT,
        )
        .unwrap();
        assert_eq!(restored.key, created.key);
        assert_eq!(restored.name, created.name);
        assert!(restored.scheme_dir.is_dir());
        assert!(!deleted.trash_path.exists());
        assert!(!restored.scheme_dir.join(".deleted.json").exists());

        // Delete again, create conflicting key, and ensure restore fails cleanly without losing trash.
        let deleted_again = delete_scheme_to_trash(
            &library,
            &created.key,
            &DEFAULT_CURSOR_ROLES,
            None,
            DEFAULT_LOCK_TIMEOUT,
        )
        .unwrap();
        create_scheme(
            &library,
            &created.key,
            "占位新方案",
            &DEFAULT_CURSOR_ROLES,
            DEFAULT_LOCK_TIMEOUT,
        )
        .unwrap();
        let conflict = restore_deleted_scheme(
            &library,
            &deleted_again.trash_path,
            &DEFAULT_CURSOR_ROLES,
            DEFAULT_LOCK_TIMEOUT,
        );
        assert!(matches!(conflict, Err(SchemeError::Conflict(_))));
        assert!(deleted_again.trash_path.is_dir());
    }

    #[test]
    fn commit_cas_deduplicates_assets_and_preserves_unknown_fields_and_order() {
        let tmp = tempfile::tempdir().unwrap();
        let library = tmp.path().join("schemes");
        let scheme_dir = library.join("test");
        fs::create_dir_all(&scheme_dir).unwrap();
        fs::write(scheme_dir.join("old.cur"), b"old").unwrap();
        let existing = json!({
            "name": "Old name",
            "files": {"Arrow": "old.cur"},
            "order": 123.0,
            "custom_note": {"keep": true}
        });
        fs::write(scheme_dir.join("scheme.json"), existing.to_string()).unwrap();

        let (prepared, mut manifest) = prepare_dir(tmp.path(), b"first");
        manifest.insert("name".to_owned(), Value::String("New name".to_owned()));
        manifest.insert("order".to_owned(), json!(999.0));

        let saved = commit_prepared_scheme(
            &library,
            "test",
            &prepared,
            &manifest,
            &DEFAULT_CURSOR_ROLES,
            Some(0),
            DEFAULT_LOCK_TIMEOUT,
        )
        .unwrap();

        assert_eq!(saved.name, "New name");
        assert_eq!(saved.revision, 1);
        assert_eq!(saved.manifest.get("order"), Some(&json!(123.0)));
        assert_eq!(
            saved.manifest.get("custom_note"),
            Some(&json!({"keep": true}))
        );
        let first_rel = saved.files["Arrow"].clone();
        assert!(first_rel.starts_with("assets/"));
        let first_mtime = saved
            .scheme_dir
            .join(&first_rel)
            .metadata()
            .unwrap()
            .modified()
            .unwrap();

        // Stale CAS fails without overwriting committed state.
        fs::write(prepared.join("arrow.cur"), b"second").unwrap();
        let conflict = commit_prepared_scheme(
            &library,
            "test",
            &prepared,
            &manifest,
            &DEFAULT_CURSOR_ROLES,
            Some(0),
            DEFAULT_LOCK_TIMEOUT,
        );
        assert!(matches!(conflict, Err(SchemeError::Conflict(_))));
        let current = load_scheme(&library, "test", &DEFAULT_CURSOR_ROLES).unwrap();
        assert_eq!(current.revision, 1);
        assert_eq!(
            fs::read(current.scheme_dir.join(&current.files["Arrow"])).unwrap(),
            b"first"
        );

        // Matching CAS with identical bytes reuses existing content-addressed file.
        fs::write(prepared.join("arrow.cur"), b"first").unwrap();
        let second = commit_prepared_scheme(
            &library,
            "test",
            &prepared,
            &manifest,
            &DEFAULT_CURSOR_ROLES,
            Some(1),
            DEFAULT_LOCK_TIMEOUT,
        )
        .unwrap();
        assert_eq!(second.revision, 2);
        assert_eq!(second.files, saved.files);
        assert_eq!(
            second
                .scheme_dir
                .join(&first_rel)
                .metadata()
                .unwrap()
                .modified()
                .unwrap(),
            first_mtime
        );
    }

    #[test]
    fn source_files_restrictions_and_path_traversal_guards() {
        let tmp = tempfile::tempdir().unwrap();
        let library = tmp.path().join("schemes");
        let (prepared, mut manifest) = prepare_dir(tmp.path(), b"compiled cursor");
        fs::create_dir_all(prepared.join("sources")).unwrap();
        fs::write(
            prepared.join("sources").join("arrow.png"),
            b"original image",
        )
        .unwrap();
        fs::write(prepared.join("orphan.cur"), b"orphan").unwrap();

        // Valid source association succeeds.
        let mut sources = Map::new();
        sources.insert(
            "arrow.cur".to_owned(),
            Value::String("sources/arrow.png".to_owned()),
        );
        manifest.insert("source_files".to_owned(), Value::Object(sources));
        let saved = commit_prepared_scheme(
            &library,
            "with-source",
            &prepared,
            &manifest,
            &DEFAULT_CURSOR_ROLES,
            Some(0),
            DEFAULT_LOCK_TIMEOUT,
        )
        .unwrap();
        let gen_rel = &saved.files["Arrow"];
        assert!(saved.source_files[gen_rel].starts_with("sources/"));
        assert_eq!(
            fs::read(saved.scheme_dir.join(&saved.source_files[gen_rel])).unwrap(),
            b"original image"
        );

        // Source mapped to an unreferenced resource is rejected.
        let mut bad_sources = Map::new();
        bad_sources.insert(
            "orphan.cur".to_owned(),
            Value::String("sources/arrow.png".to_owned()),
        );
        manifest.insert("source_files".to_owned(), Value::Object(bad_sources));
        let orphan_err = commit_prepared_scheme(
            &library,
            "bad-source",
            &prepared,
            &manifest,
            &DEFAULT_CURSOR_ROLES,
            Some(0),
            DEFAULT_LOCK_TIMEOUT,
        );
        assert!(matches!(orphan_err, Err(SchemeError::Manifest(_))));
        assert!(!library.join("bad-source").exists());

        // Path traversal in source_files or files is rejected.
        fs::write(tmp.path().join("outside.png"), b"secret").unwrap();
        let mut escape_sources = Map::new();
        escape_sources.insert(
            "arrow.cur".to_owned(),
            Value::String("../outside.png".to_owned()),
        );
        manifest.insert("source_files".to_owned(), Value::Object(escape_sources));
        let escape_err = commit_prepared_scheme(
            &library,
            "escape-source",
            &prepared,
            &manifest,
            &DEFAULT_CURSOR_ROLES,
            Some(0),
            DEFAULT_LOCK_TIMEOUT,
        );
        assert!(matches!(escape_err, Err(SchemeError::Manifest(_))));
    }

    #[test]
    fn malformed_manifest_is_preserved_and_bom_is_supported() {
        let tmp = tempfile::tempdir().unwrap();
        let library = tmp.path().join("schemes");
        let broken_dir = library.join("broken");
        fs::create_dir_all(&broken_dir).unwrap();
        fs::write(broken_dir.join("scheme.json"), b"{broken").unwrap();

        let (prepared, manifest) = prepare_dir(tmp.path(), b"cursor");
        let err = commit_prepared_scheme(
            &library,
            "broken",
            &prepared,
            &manifest,
            &DEFAULT_CURSOR_ROLES,
            Some(0),
            DEFAULT_LOCK_TIMEOUT,
        );
        assert!(matches!(err, Err(SchemeError::Manifest(_))));
        assert_eq!(
            fs::read(broken_dir.join("scheme.json")).unwrap(),
            b"{broken"
        );

        // UTF-8 BOM manifest is readable and preservable across rename.
        let bom_dir = library.join("with-bom");
        fs::create_dir_all(&bom_dir).unwrap();
        let mut payload = Vec::from(b"\xef\xbb\xbf".as_slice());
        payload.extend_from_slice(
            r#"{"name":"BOM方案","files":{},"extras":[],"revision":3,"order":42,"extra_tag":"ok"}"#
                .as_bytes(),
        );
        fs::write(bom_dir.join("scheme.json"), payload).unwrap();

        let renamed = rename_scheme_display(
            &library,
            "with-bom",
            "新BOM方案",
            &DEFAULT_CURSOR_ROLES,
            Some(3),
            DEFAULT_LOCK_TIMEOUT,
        )
        .unwrap();
        assert_eq!(renamed.revision, 4);
        assert_eq!(renamed.manifest.get("order"), Some(&json!(42)));
        assert_eq!(renamed.manifest.get("extra_tag"), Some(&json!("ok")));
    }

    #[test]
    fn legacy_lockfile_is_reused_and_excludes_concurrent_writers() {
        let tmp = tempfile::tempdir().unwrap();
        let library = tmp.path().join("schemes");
        fs::create_dir_all(&library).unwrap();
        let lock_path = library.join(DEFAULT_LOCK_NAME);
        // Simulate an existing legacy 0-byte or 1-byte lockfile left by Python.
        fs::write(&lock_path, b"").unwrap();

        let barrier = Arc::new(Barrier::new(2));
        let lib_cloned = library.clone();
        let barrier_cloned = Arc::clone(&barrier);

        let handle = thread::spawn(move || {
            let _guard = library_write_lock(&lib_cloned, Duration::from_secs(2)).unwrap();
            barrier_cloned.wait();
            thread::sleep(Duration::from_millis(250));
        });

        barrier.wait();
        let timed_out = library_write_lock(&library, Duration::from_millis(80));
        assert!(matches!(timed_out, Err(SchemeError::Conflict(_))));
        handle.join().unwrap();

        let reacquired = library_write_lock(&library, Duration::from_millis(500)).unwrap();
        drop(reacquired);
        assert_eq!(fs::read(&lock_path).unwrap(), b"");
    }

    #[test]
    fn hotspots_cursor_size_extras_and_failed_initial_commit_cleanup() {
        let tmp = tempfile::tempdir().unwrap();
        let library = tmp.path().join("schemes");
        let (prepared, mut manifest) = prepare_dir(tmp.path(), b"cur");
        fs::create_dir_all(prepared.join("extras")).unwrap();
        fs::create_dir_all(prepared.join("sources")).unwrap();
        fs::write(prepared.join("extras").join("spare.cur"), b"spare").unwrap();
        fs::write(prepared.join("sources").join("spare.png"), b"spare-src").unwrap();

        manifest.insert("extras".to_owned(), json!(["extras/spare.cur"]));
        manifest.insert(
            "source_files".to_owned(),
            json!({"extras/spare.cur": "sources/spare.png"}),
        );
        manifest.insert(
            "hotspots".to_owned(),
            json!({"Arrow": [0.25, 0.75], "UnknownRole": [9.0, 9.0]}),
        );
        manifest.insert("cursor_size_pixels".to_owned(), json!(48));

        let saved = commit_prepared_scheme(
            &library,
            "full",
            &prepared,
            &manifest,
            &DEFAULT_CURSOR_ROLES,
            Some(0),
            DEFAULT_LOCK_TIMEOUT,
        )
        .unwrap();
        assert_eq!(saved.hotspots.get("Arrow"), Some(&(0.25, 0.75)));
        assert!(!saved.hotspots.contains_key("UnknownRole"));
        assert_eq!(saved.extras.len(), 1);
        assert!(saved.extras[0].starts_with("extras/"));
        assert!(saved.source_files.contains_key(&saved.extras[0]));
        assert_eq!(saved.manifest.get("cursor_size_pixels"), Some(&json!(48)));

        // Invalid cursor_size_pixels on a fresh scheme leaves no leftover directory.
        manifest.insert("cursor_size_pixels".to_owned(), json!(40));
        let bad_size = commit_prepared_scheme(
            &library,
            "bad-size",
            &prepared,
            &manifest,
            &DEFAULT_CURSOR_ROLES,
            Some(0),
            DEFAULT_LOCK_TIMEOUT,
        );
        assert!(matches!(bad_size, Err(SchemeError::Manifest(_))));
        assert!(!library.join("bad-size").exists());

        // Out-of-range hotspot on a fresh scheme is also rejected cleanly.
        manifest.insert("cursor_size_pixels".to_owned(), json!(48));
        manifest.insert("hotspots".to_owned(), json!({"Arrow": [1.5, 0.5]}));
        let bad_hs = commit_prepared_scheme(
            &library,
            "bad-hs",
            &prepared,
            &manifest,
            &DEFAULT_CURSOR_ROLES,
            Some(0),
            DEFAULT_LOCK_TIMEOUT,
        );
        assert!(matches!(bad_hs, Err(SchemeError::Manifest(_))));
        assert!(!library.join("bad-hs").exists());
    }
}
