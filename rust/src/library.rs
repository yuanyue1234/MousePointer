use serde::Deserialize;
use std::{
    collections::BTreeMap,
    ffi::{OsStr, OsString},
    fs, io,
    path::{Component, Path, PathBuf},
};

#[derive(Deserialize)]
struct Settings {
    #[serde(default)]
    storage_root: Option<PathBuf>,
    #[serde(default)]
    close_to_tray: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Manifest {
    #[serde(default)]
    name: String,
    #[serde(default)]
    files: BTreeMap<String, String>,
    #[serde(default)]
    resource_only: bool,
    #[serde(default)]
    cursor_size_pixels: Option<u32>,
    #[serde(default)]
    revision: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SchemeSummary {
    pub key: OsString,
    pub name: String,
    pub assigned_roles: usize,
    pub resource_only: bool,
    pub cursor_size_pixels: Option<u32>,
    pub revision: u64,
}

pub fn scheme_assets(library: &Path, key: &OsStr) -> io::Result<BTreeMap<String, PathBuf>> {
    let key_path = Path::new(key);
    if !matches!(key_path.components().next(), Some(Component::Normal(_)))
        || key_path.components().count() != 1
    {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "无效方案标识"));
    }
    let library = fs::canonicalize(library)?;
    let scheme = fs::canonicalize(library.join(key))?;
    if scheme.parent() != Some(library.as_path()) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "方案路径越界"));
    }
    let bytes = fs::read(scheme.join("scheme.json"))?;
    let manifest: Manifest = serde_json::from_slice(without_bom(&bytes))?;
    manifest
        .files
        .into_iter()
        .map(|(role, relative)| {
            let relative = relative.trim().replace('\\', "/");
            let path = Path::new(&relative);
            if !path
                .components()
                .all(|component| matches!(component, Component::Normal(_)))
                || relative.contains(':')
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "方案资源路径越界",
                ));
            }
            let absolute = fs::canonicalize(scheme.join(path))?;
            if !absolute.starts_with(&scheme) || !absolute.is_file() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "方案资源路径越界",
                ));
            }
            Ok((role, absolute))
        })
        .collect()
}

pub fn configured_library() -> io::Result<PathBuf> {
    Ok(library_for_profile(&profile()?))
}

pub fn close_to_tray() -> bool {
    profile()
        .ok()
        .and_then(|profile| read_settings(&profile))
        .and_then(|settings| settings.close_to_tray)
        .is_none_or(|value| value == "1")
}

fn profile() -> io::Result<PathBuf> {
    let profile = std::env::var_os("APPDATA")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "找不到用户配置目录"))?;
    Ok(PathBuf::from(profile).join("MouseCursorThemeBuilder"))
}

fn library_for_profile(profile: &Path) -> PathBuf {
    read_settings(profile)
        .and_then(|settings| settings.storage_root)
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| profile.join("mouse_files"))
        .join("schemes")
}

fn read_settings(profile: &Path) -> Option<Settings> {
    let bytes = fs::read(profile.join("settings.json")).ok()?;
    serde_json::from_slice(without_bom(&bytes)).ok()
}

pub fn read_library(library: &Path) -> io::Result<Vec<SchemeSummary>> {
    let entries = match fs::read_dir(library) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut schemes = Vec::new();
    for entry in entries {
        let entry = entry?;
        let key = entry.file_name();
        let name = key.to_string_lossy();
        if name.starts_with('.') || !entry.file_type()?.is_dir() {
            continue;
        }
        let Ok(bytes) = fs::read(entry.path().join("scheme.json")) else {
            continue;
        };
        let Ok(manifest) = serde_json::from_slice::<Manifest>(without_bom(&bytes)) else {
            continue;
        };
        schemes.push(SchemeSummary {
            name: if manifest.name.trim().is_empty() {
                name.into_owned()
            } else {
                manifest.name
            },
            key,
            assigned_roles: manifest.files.len(),
            resource_only: manifest.resource_only || manifest.files.is_empty(),
            cursor_size_pixels: manifest.cursor_size_pixels,
            revision: manifest.revision,
        });
    }
    schemes.sort_by(|left, right| left.key.cmp(&right.key));
    Ok(schemes)
}

fn without_bom(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use serde_json::json;

    proptest! {
        #[test]
        fn invalid_neighbors_and_unknown_fields_leave_valid_schemes_readable(
            display_name in "[a-zA-Z0-9鼠标指针]{1,24}",
            roles in 0usize..=17,
            resource_only in any::<bool>(),
        ) {
            let root = tempfile::tempdir().unwrap();
            let scheme = root.path().join("stable-key");
            let invalid = root.path().join("broken");
            fs::create_dir(&scheme).unwrap();
            fs::create_dir(&invalid).unwrap();
            fs::write(invalid.join("scheme.json"), b"{").unwrap();
            let files: BTreeMap<_, _> = (0..roles)
                .map(|role| (format!("role{role}"), format!("{role}.cur")))
                .collect();
            let manifest = json!({
                "name": display_name,
                "files": files,
                "resource_only": resource_only,
                "future_field": {"nested": [1, 2]}
            });
            fs::write(scheme.join("scheme.json"), manifest.to_string()).unwrap();

            let indexed = read_library(root.path()).unwrap();
            prop_assert_eq!(indexed, vec![SchemeSummary {
                key: OsString::from("stable-key"),
                name: display_name,
                assigned_roles: roles,
                resource_only: resource_only || roles == 0,
                cursor_size_pixels: None,
                revision: 0,
            }]);
        }
    }

    #[test]
    fn configured_root_and_corrupt_settings_match_legacy_fallback() {
        let profile = tempfile::tempdir().unwrap();
        let settings = profile.path().join("settings.json");
        let default = profile.path().join("mouse_files/schemes");
        assert_eq!(library_for_profile(profile.path()), default);
        fs::write(&settings, b"{").unwrap();
        assert_eq!(library_for_profile(profile.path()), default);
        let custom = profile.path().join("自定义");
        fs::write(&settings, json!({ "storage_root": custom }).to_string()).unwrap();
        assert_eq!(library_for_profile(profile.path()), custom.join("schemes"));
    }

    #[test]
    fn assets_cannot_escape_their_scheme_directory() {
        let root = tempfile::tempdir().unwrap();
        let scheme = root.path().join("scheme");
        fs::create_dir(&scheme).unwrap();
        let cursor = scheme.join("arrow.cur");
        fs::write(&cursor, [0]).unwrap();
        fs::write(root.path().join("outside.cur"), [0]).unwrap();
        let manifest = scheme.join("scheme.json");
        for path in ["../outside.cur", "..\\outside.cur", "C:outside.cur"] {
            fs::write(&manifest, json!({ "files": { "Arrow": path } }).to_string()).unwrap();
            assert!(scheme_assets(root.path(), "scheme".as_ref()).is_err());
        }
        fs::write(
            &manifest,
            json!({ "files": { "Arrow": "arrow.cur" } }).to_string(),
        )
        .unwrap();
        let assets = scheme_assets(root.path(), "scheme".as_ref()).unwrap();
        assert_eq!(assets["Arrow"], fs::canonicalize(cursor).unwrap());
    }
}
