//! 旧版 MousePointer 方案包（`mousepointer-package.json`）的清单验证与注册。
//!
//! 对应 Python `cursor_core/package_installer.py` 的 `load_cursor_package` 与
//! `register_cursor_package`：校验格式、版本、身份摘要与资源指纹；重复安装时
//! 复用未被编辑的既有方案，已编辑的方案不会被覆盖；提交时复用 `scheme_store`
//! 的内容寻址（CAS）与 revision 乐观锁。

use crate::scheme_store::{self, DEFAULT_LOCK_TIMEOUT, SchemeError, SchemeSnapshot};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
};

/// 方案包清单文件名，与 Python `CURSOR_PACKAGE_MANIFEST` 一致。
pub const CURSOR_PACKAGE_MANIFEST: &str = "mousepointer-package.json";
/// 方案包格式标识，与 Python `CURSOR_PACKAGE_FORMAT` 一致。
pub const CURSOR_PACKAGE_FORMAT: &str = "mousepointer.cursor-package";
/// 方案包格式版本，与 Python `CURSOR_PACKAGE_VERSION` 一致。
pub const CURSOR_PACKAGE_VERSION: u64 = 1;

/// 安装锁文件名。安装的重复检测与 key 分配必须跨进程原子完成，
/// 因此使用一个比普通方案保存更宽的临界区。
const PACKAGE_INSTALL_LOCK_NAME: &str = ".package-installer.lock";

/// 方案包安装结果。
#[derive(Debug, Clone, PartialEq)]
pub struct PackageInstallResult {
    pub snapshot: SchemeSnapshot,
    pub package_id: String,
    pub reused: bool,
}

/// 读取并校验方案包清单，返回其原始 JSON 对象。
pub fn load_cursor_package(package_root: &Path) -> Result<Map<String, Value>, SchemeError> {
    let manifest_path = package_root.join(CURSOR_PACKAGE_MANIFEST);
    let bytes = match fs::read(&manifest_path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            return Err(SchemeError::Manifest(format!(
                "方案包缺少 {CURSOR_PACKAGE_MANIFEST}"
            )));
        }
        Err(err) => {
            return Err(SchemeError::Manifest(format!("方案包清单无法读取：{err}")));
        }
    };
    // 兼容带 UTF-8 BOM 的清单；旧版 Python 实现不处理 BOM，这里保持更宽松。
    let clean = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    let parsed: Value = serde_json::from_slice(clean)
        .map_err(|err| SchemeError::Manifest(format!("方案包清单无法读取：{err}")))?;
    let manifest = match parsed {
        Value::Object(map) => map,
        _ => return Err(SchemeError::Manifest("方案包清单必须是对象".to_owned())),
    };

    if manifest.get("format").and_then(Value::as_str) != Some(CURSOR_PACKAGE_FORMAT)
        || !version_is_supported(manifest.get("version"))
    {
        return Err(SchemeError::Manifest("方案包格式或版本不受支持".to_owned()));
    }

    let expected = sha256_json(&Value::Object(package_identity(&manifest)));
    let package_id = manifest
        .get("package_id")
        .and_then(Value::as_str)
        .unwrap_or("");
    if package_id != expected {
        return Err(SchemeError::Manifest("方案包身份校验失败".to_owned()));
    }

    let fingerprints = match manifest.get("fingerprints") {
        None => Map::new(),
        Some(Value::Object(map)) => map.clone(),
        Some(_) => {
            return Err(SchemeError::Manifest("方案包资源指纹格式无效".to_owned()));
        }
    };
    let files = match manifest.get("files") {
        None => Map::new(),
        Some(Value::Object(map)) => map.clone(),
        Some(_) => {
            return Err(SchemeError::Manifest("方案包资源列表格式无效".to_owned()));
        }
    };
    let extras = match manifest.get("extras") {
        None => Vec::new(),
        Some(Value::Array(array)) => array.clone(),
        Some(_) => {
            return Err(SchemeError::Manifest("方案包资源列表格式无效".to_owned()));
        }
    };
    let source_files = match manifest.get("source_files") {
        None => Map::new(),
        Some(Value::Object(map)) => map.clone(),
        Some(_) => {
            return Err(SchemeError::Manifest("方案包资源列表格式无效".to_owned()));
        }
    };

    let references: Vec<&str> = files
        .values()
        .chain(extras.iter())
        .chain(source_files.values())
        .map(|value| value.as_str().unwrap_or(""))
        .collect();
    if references.iter().any(|value| value.trim().is_empty()) {
        return Err(SchemeError::Manifest("方案包包含无效资源路径".to_owned()));
    }

    for reference in &references {
        if !fingerprints.contains_key(*reference) {
            return Err(SchemeError::Manifest(format!(
                "方案包资源缺少指纹：{reference}"
            )));
        }
    }

    for (relative, expected_hash) in &fingerprints {
        let expected_hash = expected_hash
            .as_str()
            .ok_or_else(|| SchemeError::Manifest("方案包资源指纹格式无效".to_owned()))?;
        if expected_hash.len() != 64 {
            return Err(SchemeError::Manifest("方案包资源指纹格式无效".to_owned()));
        }
        let path = safe_relative(package_root, relative)?;
        if !path.is_file() {
            return Err(SchemeError::Manifest(format!(
                "方案包资源不存在：{relative}"
            )));
        }
        let actual = file_hash(&path)?;
        if actual != expected_hash {
            return Err(SchemeError::Manifest(format!(
                "方案包资源校验失败：{relative}"
            )));
        }
    }

    Ok(manifest)
}

/// 将方案包注册进方案库：重复安装复用未编辑方案，编辑过的方案保留并另建 key。
pub fn register_cursor_package<I, S>(
    package_root: &Path,
    scheme_library: &Path,
    roles: I,
) -> Result<PackageInstallResult, SchemeError>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let roles: BTreeSet<String> = roles
        .into_iter()
        .map(|role| role.as_ref().to_owned())
        .collect();
    let manifest = load_cursor_package(package_root)?;
    let _lock = scheme_store::library_write_lock_named(
        scheme_library,
        PACKAGE_INSTALL_LOCK_NAME,
        DEFAULT_LOCK_TIMEOUT,
    )?;
    register_cursor_package_unlocked(package_root, scheme_library, &roles, &manifest)
}

fn register_cursor_package_unlocked(
    package_root: &Path,
    scheme_library: &Path,
    roles: &BTreeSet<String>,
    manifest: &Map<String, Value>,
) -> Result<PackageInstallResult, SchemeError> {
    let package_id = manifest
        .get("package_id")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| SchemeError::Manifest("方案包缺少 package_id".to_owned()))?;
    let base_key = base_key_from_manifest(manifest);
    let prepared_manifest = prepare_manifest(manifest, &package_id, &base_key)?;

    fs::create_dir_all(scheme_library)?;

    for _attempt in 0..8 {
        for entry in fs::read_dir(scheme_library)? {
            let entry = entry?;
            let path = entry.path();
            if !path.is_dir() || !path.join("scheme.json").exists() {
                continue;
            }
            let Some(key) = path.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            let existing = match scheme_store::load_scheme(
                scheme_library,
                key,
                roles.iter().map(|role| role.as_str()),
            ) {
                Ok(snapshot) => snapshot,
                Err(_) => continue,
            };
            if existing.manifest.get("package_id").and_then(Value::as_str)
                == Some(package_id.as_str())
                && snapshot_matches_package(&existing, manifest)
            {
                return Ok(PackageInstallResult {
                    snapshot: existing,
                    package_id,
                    reused: true,
                });
            }
        }

        let key = allocate_key(scheme_library, &base_key);
        match scheme_store::commit_prepared_scheme(
            scheme_library,
            &key,
            package_root,
            &prepared_manifest,
            roles.iter().map(|role| role.as_str()),
            Some(0),
            DEFAULT_LOCK_TIMEOUT,
        ) {
            Ok(snapshot) => {
                return Ok(PackageInstallResult {
                    snapshot,
                    package_id,
                    reused: false,
                });
            }
            Err(SchemeError::Conflict(_)) => continue,
            Err(err) => return Err(err),
        }
    }

    Err(SchemeError::Conflict(
        "方案库正被频繁修改，请稍后重试安装。".to_owned(),
    ))
}

// ---------------------------------------------------------------------------
// Manifest identity & fingerprint helpers
// ---------------------------------------------------------------------------

fn package_identity(manifest: &Map<String, Value>) -> Map<String, Value> {
    let mut identity = Map::new();
    for field in [
        "format",
        "version",
        "key",
        "name",
        "files",
        "extras",
        "hotspots",
        "source_files",
        "cursor_size_pixels",
        "fingerprints",
    ] {
        identity.insert(
            field.to_owned(),
            manifest.get(field).cloned().unwrap_or(Value::Null),
        );
    }
    identity
}

pub(crate) fn sha256_json(value: &Value) -> String {
    let bytes = serde_json::to_vec(value).expect("方案包身份信息可序列化");
    hex_sha256(&bytes)
}

fn hex_sha256(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

fn file_hash(path: &Path) -> Result<String, SchemeError> {
    let bytes = fs::read(path)?;
    Ok(hex_sha256(&bytes))
}

fn version_is_supported(value: Option<&Value>) -> bool {
    matches!(
        value,
        Some(Value::Number(number))
            if number.as_f64().is_some_and(|v| v == CURSOR_PACKAGE_VERSION as f64)
    )
}

/// 与 Python 一致：把非法字符替换为 `_`，去掉首尾 ` ._`，空值回退为默认名称。
fn safe_key(value: &str) -> String {
    let mut cleaned = String::new();
    let mut replacement_run = false;
    for ch in value.chars() {
        let illegal = matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
            || (ch as u32) <= 0x1f;
        if illegal {
            if !replacement_run {
                cleaned.push('_');
            }
            replacement_run = true;
        } else {
            cleaned.push(ch);
            replacement_run = false;
        }
    }
    let trimmed = cleaned.trim_matches(|ch: char| ch == ' ' || ch == '.' || ch == '_');
    if trimmed.is_empty() {
        "我的鼠标样式".to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn safe_relative(root: &Path, value: &str) -> Result<PathBuf, SchemeError> {
    let normalized = value.replace('\\', "/");
    let trimmed = normalized.trim();
    if trimmed.is_empty() || trimmed.starts_with('/') || has_windows_drive(trimmed) {
        return Err(SchemeError::Manifest(format!("方案包路径越界：{value}")));
    }

    let mut parts = Vec::new();
    for segment in trimmed.split('/') {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." || segment.contains(':') || segment.contains('\0') {
            return Err(SchemeError::Manifest(format!("方案包路径越界：{value}")));
        }
        parts.push(segment);
    }
    if parts.is_empty() {
        return Err(SchemeError::Manifest(format!("方案包路径越界：{value}")));
    }

    let target = parts
        .iter()
        .fold(root.to_path_buf(), |path, part| path.join(part));
    verify_contained(root, &target, value)?;
    Ok(target)
}

fn has_windows_drive(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

fn verify_contained(root: &Path, target: &Path, raw: &str) -> Result<(), SchemeError> {
    let canon_root = fs::canonicalize(root)?;
    match fs::canonicalize(target) {
        Ok(canon_target) => {
            if canon_target.starts_with(&canon_root) {
                Ok(())
            } else {
                Err(SchemeError::Manifest(format!("方案包路径越界：{raw}")))
            }
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            let mut current = target.parent();
            while let Some(dir) = current {
                if dir == root {
                    return Ok(());
                }
                if dir.exists() {
                    let canon_dir = fs::canonicalize(dir)?;
                    if !canon_dir.starts_with(&canon_root) {
                        return Err(SchemeError::Manifest(format!("方案包路径越界：{raw}")));
                    }
                    return Ok(());
                }
                current = dir.parent();
            }
            Ok(())
        }
        Err(err) => Err(SchemeError::Io(err)),
    }
}

// ---------------------------------------------------------------------------
// Duplicate detection & prepared manifest
// ---------------------------------------------------------------------------

/// 用 Python 式真值取首个非空标量，再交给 `safe_key` 生成基础 key。
fn base_key_from_manifest(manifest: &Map<String, Value>) -> String {
    let raw = manifest
        .get("key")
        .and_then(py_truthy_str)
        .or_else(|| manifest.get("name").and_then(py_truthy_str))
        .unwrap_or_else(|| "我的鼠标样式".to_owned());
    safe_key(&raw)
}

fn prepare_manifest(
    manifest: &Map<String, Value>,
    package_id: &str,
    base_key: &str,
) -> Result<Map<String, Value>, SchemeError> {
    let name = manifest
        .get("name")
        .and_then(py_truthy_str)
        .unwrap_or_else(|| base_key.to_owned());
    let files = manifest
        .get("files")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let extras = manifest
        .get("extras")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let hotspots = match manifest.get("hotspots") {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(map)) => map.clone(),
        Some(_) => {
            return Err(SchemeError::Manifest("方案 hotspots 必须是对象".to_owned()));
        }
    };
    let source_files = manifest
        .get("source_files")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();

    let mut prepared = Map::new();
    prepared.insert("name".to_owned(), Value::String(name));
    prepared.insert("files".to_owned(), Value::Object(files));
    prepared.insert("extras".to_owned(), Value::Array(extras));
    prepared.insert("hotspots".to_owned(), Value::Object(hotspots));
    prepared.insert("source_files".to_owned(), Value::Object(source_files));
    prepared.insert(
        "package_id".to_owned(),
        Value::String(package_id.to_owned()),
    );
    prepared.insert(
        "cursor_size_pixels".to_owned(),
        manifest
            .get("cursor_size_pixels")
            .cloned()
            .unwrap_or(Value::Null),
    );
    prepared.insert(
        "import_note".to_owned(),
        Value::String("由 MousePointer 方案安装包安装。".to_owned()),
    );
    Ok(prepared)
}

fn allocate_key(library: &Path, base_key: &str) -> String {
    let mut key = base_key.to_owned();
    let mut suffix = 2u32;
    while library.join(&key).exists() {
        key = format!("{base_key}_{suffix}");
        suffix += 1;
    }
    key
}

fn snapshot_matches_package(snapshot: &SchemeSnapshot, package: &Map<String, Value>) -> bool {
    let Some(fingerprints) = package.get("fingerprints").and_then(Value::as_object) else {
        return false;
    };
    let Some(package_files) = package.get("files").and_then(Value::as_object) else {
        return false;
    };

    let snapshot_keys: BTreeSet<&str> = snapshot.files.keys().map(String::as_str).collect();
    let package_keys: BTreeSet<&str> = package_files.keys().map(String::as_str).collect();
    if snapshot_keys != package_keys {
        return false;
    }

    for (reg_name, package_relative) in package_files {
        let Some(package_relative) = package_relative.as_str() else {
            return false;
        };
        let Some(snapshot_relative) = snapshot.files.get(reg_name) else {
            return false;
        };
        let Ok(actual) = file_hash(&snapshot.scheme_dir.join(snapshot_relative)) else {
            return false;
        };
        let Some(expected) = fingerprints.get(package_relative).and_then(Value::as_str) else {
            return false;
        };
        if actual != expected {
            return false;
        }
    }

    let package_extras = match package.get("extras") {
        None => Vec::new(),
        Some(Value::Array(array)) => array.clone(),
        Some(_) => return false,
    };
    let mut package_extra_hashes = Vec::new();
    for relative in &package_extras {
        let Some(relative) = relative.as_str() else {
            return false;
        };
        let Some(hash) = fingerprints.get(relative).and_then(Value::as_str) else {
            return false;
        };
        package_extra_hashes.push(hash.to_owned());
    }
    package_extra_hashes.sort_unstable();

    let mut snapshot_extra_hashes = Vec::new();
    for relative in &snapshot.extras {
        let Ok(hash) = file_hash(&snapshot.scheme_dir.join(relative)) else {
            return false;
        };
        snapshot_extra_hashes.push(hash);
    }
    snapshot_extra_hashes.sort_unstable();
    if package_extra_hashes != snapshot_extra_hashes {
        return false;
    }

    let package_sources = match package.get("source_files") {
        None => Map::new(),
        Some(Value::Object(map)) => map.clone(),
        Some(_) => return false,
    };
    let mut package_source_hashes = Vec::new();
    for relative in package_sources.values() {
        let Some(relative) = relative.as_str() else {
            return false;
        };
        let Some(hash) = fingerprints.get(relative).and_then(Value::as_str) else {
            return false;
        };
        package_source_hashes.push(hash.to_owned());
    }
    package_source_hashes.sort_unstable();

    let mut snapshot_source_hashes = Vec::new();
    for relative in snapshot.source_files.values() {
        let Ok(hash) = file_hash(&snapshot.scheme_dir.join(relative)) else {
            return false;
        };
        snapshot_source_hashes.push(hash);
    }
    snapshot_source_hashes.sort_unstable();
    if package_source_hashes != snapshot_source_hashes {
        return false;
    }

    let expected_hotspots = if py_truthy(package.get("hotspots")) {
        let Some(Value::Object(map)) = package.get("hotspots") else {
            return false;
        };
        let mut hotspots = BTreeMap::new();
        for (reg_name, point) in map {
            let Value::Array(array) = point else {
                return false;
            };
            if array.len() != 2 {
                return false;
            }
            let Some(x) = array[0].as_f64() else {
                return false;
            };
            let Some(y) = array[1].as_f64() else {
                return false;
            };
            hotspots.insert(reg_name.clone(), (x, y));
        }
        hotspots
    } else {
        BTreeMap::new()
    };
    if snapshot.hotspots != expected_hotspots {
        return false;
    }

    values_equal(
        snapshot.manifest.get("cursor_size_pixels"),
        package.get("cursor_size_pixels"),
    )
}

/// Python `dict.get` 对缺失键与 `null` 值返回相同的 `None`，这里保持一致。
fn values_equal(left: Option<&Value>, right: Option<&Value>) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(Value::Null), None) | (None, Some(Value::Null)) => true,
        (Some(left), Some(right)) => left == right,
        _ => false,
    }
}

/// Python 真值：`None`、`false`、`0`、空串、空数组、空对象均为假。
fn py_truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(value)) => *value,
        Some(Value::Number(value)) => value.as_f64().is_some_and(|v| v != 0.0),
        Some(Value::String(value)) => !value.is_empty(),
        Some(Value::Array(value)) => !value.is_empty(),
        Some(Value::Object(value)) => !value.is_empty(),
    }
}

/// 对标 Python `str(value)` 的真值化：假值返回 `None`，真值返回其字符串。
fn py_truthy_str(value: &Value) -> Option<String> {
    match value {
        Value::Null => None,
        Value::Bool(false) => None,
        Value::Bool(true) => Some("true".to_owned()),
        Value::Number(number) if number.as_f64().is_some_and(|v| v == 0.0) => None,
        Value::Number(number) => Some(number.to_string()),
        Value::String(string) if string.is_empty() => None,
        Value::String(string) => Some(string.clone()),
        Value::Array(array) if array.is_empty() => None,
        Value::Array(_) => Some(value.to_string()),
        Value::Object(map) if map.is_empty() => None,
        Value::Object(_) => Some(value.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scheme_store::DEFAULT_CURSOR_ROLES;
    use serde_json::json;

    fn write_package(
        root: &Path,
        name: &str,
        key: &str,
        content: &[u8],
    ) -> (PathBuf, Map<String, Value>) {
        let package = root.join("package");
        fs::create_dir_all(package.join("assets")).unwrap();
        fs::write(package.join("assets/arrow.cur"), content).unwrap();

        let mut files = Map::new();
        files.insert(
            "Arrow".to_owned(),
            Value::String("assets/arrow.cur".to_owned()),
        );

        let mut fingerprints = Map::new();
        fingerprints.insert(
            "assets/arrow.cur".to_owned(),
            Value::String(hex_sha256(content)),
        );

        let mut manifest = Map::new();
        manifest.insert(
            "format".to_owned(),
            Value::String(CURSOR_PACKAGE_FORMAT.to_owned()),
        );
        manifest.insert("version".to_owned(), json!(CURSOR_PACKAGE_VERSION));
        manifest.insert("key".to_owned(), Value::String(key.to_owned()));
        manifest.insert("name".to_owned(), Value::String(name.to_owned()));
        manifest.insert("files".to_owned(), Value::Object(files));
        manifest.insert("extras".to_owned(), Value::Array(Vec::new()));
        manifest.insert("hotspots".to_owned(), Value::Object(Map::new()));
        manifest.insert("source_files".to_owned(), Value::Object(Map::new()));
        manifest.insert("cursor_size_pixels".to_owned(), Value::Null);
        manifest.insert("fingerprints".to_owned(), Value::Object(fingerprints));

        let package_id = sha256_json(&Value::Object(package_identity(&manifest)));
        manifest.insert("package_id".to_owned(), Value::String(package_id));

        fs::write(
            package.join(CURSOR_PACKAGE_MANIFEST),
            serde_json::to_vec_pretty(&manifest).unwrap(),
        )
        .unwrap();
        (package, manifest)
    }

    fn read_manifest_map(path: &Path) -> Map<String, Value> {
        let bytes = fs::read(path).unwrap();
        let clean = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
        serde_json::from_slice(clean).unwrap()
    }

    fn write_manifest(path: &Path, manifest: &Map<String, Value>) {
        fs::write(path, serde_json::to_vec_pretty(manifest).unwrap()).unwrap();
    }

    fn set_package_id(manifest: &mut Map<String, Value>) {
        let id = sha256_json(&Value::Object(package_identity(manifest)));
        manifest.insert("package_id".to_owned(), Value::String(id));
    }

    #[test]
    fn load_validates_format_version_identity_and_fingerprints() {
        let root = tempfile::tempdir().unwrap();
        let (package, _) = write_package(root.path(), "测试方案", "test-key", b"cursor");

        let loaded = load_cursor_package(&package).unwrap();
        assert_eq!(loaded.get("name").and_then(Value::as_str), Some("测试方案"));

        fs::write(package.join("assets/arrow.cur"), b"tampered").unwrap();
        let err = load_cursor_package(&package).unwrap_err();
        assert!(matches!(
            &err,
            SchemeError::Manifest(message) if message.contains("方案包资源校验失败")
        ));
        fs::write(package.join("assets/arrow.cur"), b"cursor").unwrap();

        let manifest_path = package.join(CURSOR_PACKAGE_MANIFEST);
        let mut manifest = read_manifest_map(&manifest_path);
        manifest.insert("version".to_owned(), json!(2));
        set_package_id(&mut manifest);
        write_manifest(&manifest_path, &manifest);
        let err = load_cursor_package(&package).unwrap_err();
        assert!(matches!(
            &err,
            SchemeError::Manifest(message) if message == "方案包格式或版本不受支持"
        ));
    }

    #[test]
    fn load_rejects_missing_fingerprints_and_path_traversal() {
        let root = tempfile::tempdir().unwrap();
        let (package, _) = write_package(root.path(), "测试", "key", b"cursor");
        let manifest_path = package.join(CURSOR_PACKAGE_MANIFEST);

        let mut manifest = read_manifest_map(&manifest_path);
        manifest.insert("fingerprints".to_owned(), Value::Object(Map::new()));
        set_package_id(&mut manifest);
        write_manifest(&manifest_path, &manifest);
        let err = load_cursor_package(&package).unwrap_err();
        assert!(matches!(
            &err,
            SchemeError::Manifest(message) if message.contains("方案包资源缺少指纹")
        ));

        let mut manifest = read_manifest_map(&manifest_path);
        let mut fingerprints = manifest
            .get("fingerprints")
            .and_then(Value::as_object)
            .cloned()
            .unwrap();
        fingerprints.insert(
            "assets/arrow.cur".to_owned(),
            Value::String(hex_sha256(b"cursor")),
        );
        fingerprints.insert("../outside.cur".to_owned(), Value::String("0".repeat(64)));
        manifest.insert("fingerprints".to_owned(), Value::Object(fingerprints));
        set_package_id(&mut manifest);
        write_manifest(&manifest_path, &manifest);
        let err = load_cursor_package(&package).unwrap_err();
        assert!(matches!(
            &err,
            SchemeError::Manifest(message) if message.contains("方案包路径越界")
        ));
    }

    #[test]
    fn register_installs_and_reuses_unchanged_package() {
        let root = tempfile::tempdir().unwrap();
        let library = root.path().join("schemes");
        let (package, _) = write_package(root.path(), "我的方案", "my-scheme", b"v1");

        let result = register_cursor_package(&package, &library, &DEFAULT_CURSOR_ROLES).unwrap();
        assert!(!result.reused);
        assert_eq!(result.snapshot.key, "my-scheme");
        assert_eq!(result.snapshot.name, "我的方案");
        assert_eq!(
            result.snapshot.files["Arrow"],
            format!("assets/{}.cur", hex_sha256(b"v1"))
        );
        assert_eq!(
            fs::read(
                result
                    .snapshot
                    .scheme_dir
                    .join(&result.snapshot.files["Arrow"])
            )
            .unwrap(),
            b"v1"
        );

        let again = register_cursor_package(&package, &library, &DEFAULT_CURSOR_ROLES).unwrap();
        assert!(again.reused);
        assert_eq!(again.snapshot.key, "my-scheme");
        assert!(!library.join("my-scheme_2").exists());
    }

    #[test]
    fn reinstall_after_edit_keeps_edited_scheme_and_allocates_new_key() {
        let root = tempfile::tempdir().unwrap();
        let library = root.path().join("schemes");
        let (package, _) = write_package(root.path(), "我的方案", "my-scheme", b"v1");

        let first = register_cursor_package(&package, &library, &DEFAULT_CURSOR_ROLES).unwrap();
        let edited_asset = first
            .snapshot
            .scheme_dir
            .join(&first.snapshot.files["Arrow"]);
        fs::write(&edited_asset, b"edited locally").unwrap();

        let second = register_cursor_package(&package, &library, &DEFAULT_CURSOR_ROLES).unwrap();
        assert!(!second.reused);
        assert_eq!(second.snapshot.key, "my-scheme_2");
        assert_eq!(fs::read(&edited_asset).unwrap(), b"edited locally");
        assert_eq!(
            fs::read(
                second
                    .snapshot
                    .scheme_dir
                    .join(&second.snapshot.files["Arrow"])
            )
            .unwrap(),
            b"v1"
        );
    }

    #[test]
    fn empty_name_falls_back_to_key_and_default_key() {
        let root = tempfile::tempdir().unwrap();
        let library = root.path().join("schemes");

        let (package, _) = write_package(root.path(), "", "empty-name-key", b"cursor");
        let result = register_cursor_package(&package, &library, &DEFAULT_CURSOR_ROLES).unwrap();
        assert_eq!(result.snapshot.key, "empty-name-key");
        assert_eq!(result.snapshot.name, "empty-name-key");

        let (package2, _) = write_package(root.path(), "", "", b"cursor");
        let result2 = register_cursor_package(&package2, &library, &DEFAULT_CURSOR_ROLES).unwrap();
        assert_eq!(result2.snapshot.key, "我的鼠标样式");
        assert_eq!(result2.snapshot.name, "我的鼠标样式");
    }
}
