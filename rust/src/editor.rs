use crate::{
    cursor_apply::sha256_hex,
    cursor_codec::{rewrite_ani_hotspot_bytes, rewrite_cur_hotspot_bytes},
    import_workflow::materialize_image,
    importer,
    inf::CURSOR_SCHEME_ORDER,
    preview::validate_cursor_file,
    scheme_store::{SchemeSnapshot, commit_prepared_scheme, load_scheme},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

fn load_current(library: &Path, key: &str, expected_revision: u64) -> io::Result<SchemeSnapshot> {
    let snapshot = load_scheme(library, key, CURSOR_SCHEME_ORDER).map_err(io::Error::other)?;
    if snapshot.revision != expected_revision {
        return Err(io::Error::other("方案已更新，请刷新后重试"));
    }
    Ok(snapshot)
}

fn stage_resources(snapshot: &SchemeSnapshot) -> io::Result<tempfile::TempDir> {
    let stage = tempfile::tempdir()?;
    let paths: BTreeSet<_> = snapshot
        .files
        .values()
        .chain(snapshot.extras.iter())
        .chain(snapshot.source_files.values())
        .cloned()
        .collect();
    for relative in paths {
        let target = stage.path().join(&relative);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(snapshot.scheme_dir.join(relative), target)?;
    }
    Ok(stage)
}

fn commit(
    library: &Path,
    snapshot: &SchemeSnapshot,
    prepared: &Path,
) -> io::Result<SchemeSnapshot> {
    commit_prepared_scheme(
        library,
        &snapshot.key,
        prepared,
        &snapshot.manifest,
        CURSOR_SCHEME_ORDER,
        Some(snapshot.revision),
        Duration::from_secs(5),
    )
    .map_err(io::Error::other)
}

pub fn set_size(
    library: &Path,
    key: &str,
    expected_revision: u64,
    pixels: u32,
) -> io::Result<SchemeSnapshot> {
    if !(1..=256).contains(&pixels) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "指针大小必须在 1 至 256 之间",
        ));
    }
    let mut snapshot = load_current(library, key, expected_revision)?;
    if snapshot.manifest.get("cursor_size_pixels") == Some(&json!(pixels)) {
        return Ok(snapshot);
    }
    snapshot
        .manifest
        .insert("cursor_size_pixels".into(), json!(pixels));
    commit(library, &snapshot, &snapshot.scheme_dir)
}

pub fn set_hotspot(
    library: &Path,
    key: &str,
    expected_revision: u64,
    role: &str,
    ratio: (f64, f64),
) -> io::Result<SchemeSnapshot> {
    if !CURSOR_SCHEME_ORDER.contains(&role)
        || !ratio.0.is_finite()
        || !ratio.1.is_finite()
        || !(0.0..=1.0).contains(&ratio.0)
        || !(0.0..=1.0).contains(&ratio.1)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "鼠标焦点必须是有效角色，X/Y 必须在 0 到 1 之间",
        ));
    }
    let mut snapshot = load_current(library, key, expected_revision)?;
    let relative = snapshot
        .files
        .get(role)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "该角色没有可编辑的指针文件"))?
        .clone();
    let stage = stage_resources(&snapshot)?;
    let target = stage.path().join(&relative);
    let bytes = fs::read(&target)?;
    let extension = target
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let rewritten = match extension.as_str() {
        "ani" => rewrite_ani_hotspot_bytes(&bytes, ratio).map_err(io::Error::other)?,
        "cur" => rewrite_cur_hotspot_bytes(&bytes, ratio).map_err(io::Error::other)?,
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "只有 CUR 或 ANI 指针支持设置焦点",
            ));
        }
    };
    // Imported schemes may assign the same CUR/ANI to multiple roles.
    if snapshot
        .files
        .iter()
        .any(|(other, file)| other != role && file.eq_ignore_ascii_case(&relative))
    {
        let dir = tempfile::Builder::new()
            .prefix("focus-")
            .tempdir_in(stage.path())?;
        let copy = dir.path().join(format!("{role}.{extension}"));
        fs::write(&copy, rewritten)?;
        let name = copy
            .strip_prefix(stage.path())
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let _ = dir.keep();
        if let Some(source) = snapshot.source_files.get(&relative).cloned() {
            snapshot.source_files.insert(name.clone(), source);
            snapshot
                .manifest
                .insert("source_files".into(), json!(snapshot.source_files));
        }
        snapshot.files.insert(role.to_owned(), name);
        snapshot
            .manifest
            .insert("files".into(), json!(snapshot.files));
    } else {
        fs::write(target, rewritten)?;
    }
    snapshot.hotspots.insert(role.to_owned(), ratio);
    snapshot
        .manifest
        .insert("hotspots".into(), json!(snapshot.hotspots));
    commit(library, &snapshot, stage.path())
}

pub fn edit_pool(
    library: &Path,
    key: &str,
    expected_revision: u64,
    paths: &[PathBuf],
    clear: bool,
) -> io::Result<SchemeSnapshot> {
    let mut snapshot = load_current(library, key, expected_revision)?;
    if clear {
        if !paths.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "清空资源时不能同时添加文件",
            ));
        }
        if snapshot.extras.is_empty() {
            return Ok(snapshot);
        }
        snapshot
            .source_files
            .retain(|target, _| snapshot.files.values().any(|path| path == target));
        snapshot
            .manifest
            .insert("source_files".into(), json!(snapshot.source_files));
        snapshot.manifest.insert("extras".into(), json!([]));
        return commit(library, &snapshot, &snapshot.scheme_dir);
    }
    if paths.is_empty() {
        return Ok(snapshot);
    }
    let stage = stage_resources(&snapshot)?;
    let incoming = tempfile::Builder::new()
        .prefix("pool-")
        .tempdir_in(stage.path())?;
    let mut fingerprints = BTreeSet::new();
    for path in &snapshot.extras {
        fingerprints.insert(sha256_hex(&fs::read(stage.path().join(path))?));
    }
    let original_len = snapshot.extras.len();
    for (index, path) in paths.iter().enumerate() {
        let reason = importer::resource_filter_reason(path);
        if !reason.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{}：{reason}", path.display()),
            ));
        }
        let extension = importer::lower_extension(path).unwrap_or_default();
        let target = incoming.path().join(format!("{index}{extension}"));
        fs::copy(path, &target)?;
        if importer::is_cursor_resource_ext(&extension) {
            validate_cursor_file(&target)?;
        } else {
            materialize_image(&target, "Arrow")?;
        }
        if fingerprints.insert(sha256_hex(&fs::read(&target)?)) {
            snapshot.extras.push(
                target
                    .strip_prefix(stage.path())
                    .expect("staged pool resource")
                    .to_string_lossy()
                    .replace('\\', "/"),
            );
        }
    }
    if snapshot.extras.len() == original_len {
        return Ok(snapshot);
    }
    snapshot
        .manifest
        .insert("extras".into(), json!(snapshot.extras));
    commit(library, &snapshot, stage.path())
}

pub fn set_role(
    library: &Path,
    key: &str,
    expected_revision: u64,
    role: &str,
    source: Option<&Path>,
) -> io::Result<SchemeSnapshot> {
    if !CURSOR_SCHEME_ORDER.contains(&role) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "无效指针角色"));
    }
    let mut snapshot = load_current(library, key, expected_revision)?;
    if source.is_none() && !snapshot.files.contains_key(role) {
        return Ok(snapshot);
    }
    let stage = stage_resources(&snapshot)?;
    if let Some(path) = source {
        let reason = importer::replacement_resource_content_reason(path);
        if !reason.is_empty() {
            return Err(io::Error::new(io::ErrorKind::InvalidData, reason));
        }
        let extension = importer::lower_extension(path).unwrap_or_default();
        let bytes = if importer::is_cursor_resource_ext(&extension) {
            validate_cursor_file(path)?;
            fs::read(path)?
        } else {
            materialize_image(path, role)?
        };
        if let Some(relative) = snapshot.files.get(role)
            && fs::read(stage.path().join(relative))? == bytes
        {
            return Ok(snapshot);
        }
        let pool_item = fs::canonicalize(path).ok().and_then(|source| {
            snapshot.extras.iter().position(|relative| {
                fs::canonicalize(snapshot.scheme_dir.join(relative))
                    .ok()
                    .as_ref()
                    == Some(&source)
            })
        });
        let replacement_dir = tempfile::Builder::new()
            .prefix("edit-")
            .tempdir_in(stage.path())?;
        let staged_path = |name: &str| {
            replacement_dir
                .path()
                .join(name)
                .strip_prefix(stage.path())
                .expect("replacement directory is in staging")
                .to_string_lossy()
                .replace('\\', "/")
        };
        let cursor = if importer::is_cursor_resource_ext(&extension) {
            pool_item.map_or_else(
                || staged_path(&format!("replacement{extension}")),
                |index| snapshot.extras.remove(index),
            )
        } else {
            let cursor = staged_path("replacement.cur");
            let original = staged_path(&format!("original{extension}"));
            fs::copy(path, stage.path().join(&original))?;
            if let Some(index) = pool_item {
                let removed = snapshot.extras.remove(index);
                snapshot.source_files.remove(&removed);
            }
            snapshot.source_files.insert(cursor.clone(), original);
            cursor
        };
        fs::write(stage.path().join(&cursor), bytes)?;
        if let Some(old) = snapshot.files.insert(role.to_owned(), cursor) {
            keep_extra(&mut snapshot, old);
        }
        let _ = replacement_dir.keep();
    } else if let Some(old) = snapshot.files.remove(role) {
        keep_extra(&mut snapshot, old);
    }
    snapshot.hotspots.remove(role);
    let manifest = &mut snapshot.manifest;
    manifest.insert("files".into(), json!(snapshot.files));
    manifest.insert("extras".into(), json!(snapshot.extras));
    manifest.insert("source_files".into(), json!(snapshot.source_files));
    manifest.insert("hotspots".into(), json!(snapshot.hotspots));
    manifest.insert(
        "resource_only".into(),
        Value::Bool(snapshot.files.is_empty()),
    );
    commit(library, &snapshot, stage.path())
}

fn keep_extra(snapshot: &mut SchemeSnapshot, old: String) {
    if !snapshot.files.values().any(|relative| relative == &old) && !snapshot.extras.contains(&old)
    {
        snapshot.extras.push(old);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pool_edits_and_size_are_atomic_and_preserve_role_sources() {
        let root = tempfile::tempdir().unwrap();
        let library = root.path().join("schemes");
        let initial = crate::scheme_store::create_scheme(
            &library,
            "test",
            "示例",
            CURSOR_SCHEME_ORDER,
            Duration::from_secs(2),
        )
        .unwrap();
        let arrow = root.path().join("arrow.png");
        let spare = root.path().join("spare.png");
        image::RgbaImage::new(2, 2).save(&arrow).unwrap();
        image::RgbaImage::new(3, 3).save(&spare).unwrap();
        let assigned = set_role(&library, "test", initial.revision, "Arrow", Some(&arrow)).unwrap();
        let bad = root.path().join("broken.cur");
        fs::write(&bad, b"invalid").unwrap();
        assert!(
            edit_pool(
                &library,
                "test",
                assigned.revision,
                &[spare.clone(), bad],
                false
            )
            .is_err()
        );
        let pool = edit_pool(
            &library,
            "test",
            assigned.revision,
            &[spare.clone(), spare.clone()],
            false,
        )
        .unwrap();
        assert_eq!(pool.extras.len(), 1);
        assert_eq!(
            edit_pool(&library, "test", pool.revision, &[spare], false)
                .unwrap()
                .revision,
            pool.revision
        );
        assert!(edit_pool(&library, "test", assigned.revision, &[], true).is_err());
        assert!(set_size(&library, "test", assigned.revision, 48).is_err());
        let resized_small = set_size(&library, "test", pool.revision, 40).unwrap();
        assert_eq!(resized_small.manifest["cursor_size_pixels"], json!(40));
        let resized = set_size(&library, "test", resized_small.revision, 80).unwrap();
        assert_eq!(resized.extras, pool.extras);
        let cleared = edit_pool(&library, "test", resized.revision, &[], true).unwrap();
        assert!(cleared.extras.is_empty());
        assert_eq!(cleared.manifest["cursor_size_pixels"], json!(80));
        assert_eq!(cleared.files, assigned.files);
        assert_eq!(cleared.source_files, assigned.source_files);
        assert_eq!(cleared.manifest["order"], assigned.manifest["order"]);
        assert_eq!(
            set_size(&library, "test", cleared.revision, 80)
                .unwrap()
                .revision,
            cleared.revision
        );
    }

    #[test]
    fn hotspot_edits_only_one_role_when_files_are_shared() {
        let root = tempfile::tempdir().unwrap();
        let library = root.path().join("schemes");
        let mut scheme = crate::scheme_store::create_scheme(
            &library,
            "shared",
            "共享",
            CURSOR_SCHEME_ORDER,
            Duration::from_secs(2),
        )
        .unwrap();
        let stage = tempfile::tempdir().unwrap();
        let bytes = [
            0u8, 0, 2, 0, 1, 0, 32, 32, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 22, 0, 0, 0, 1,
        ];
        fs::write(stage.path().join("shared.cur"), bytes).unwrap();
        scheme.manifest.insert(
            "files".into(),
            json!({"Arrow":"shared.cur","Help":"shared.cur"}),
        );
        scheme.manifest.insert("resource_only".into(), json!(false));
        let before = commit(&library, &scheme, stage.path()).unwrap();
        let saved = set_hotspot(&library, "shared", before.revision, "Arrow", (1., 0.)).unwrap();
        assert_ne!(saved.files["Arrow"], saved.files["Help"]);
        assert_eq!(
            fs::read(saved.scheme_dir.join(&saved.files["Help"])).unwrap(),
            bytes
        );
        assert_eq!(
            crate::cursor_codec::path_hotspot_ratio(&saved.scheme_dir.join(&saved.files["Arrow"]))
                .unwrap(),
            Some((1., 0.))
        );
    }

    #[test]
    fn replacement_and_clear_preserve_displaced_cursor_bytes() {
        let root = tempfile::tempdir().unwrap();
        let library = root.path().join("schemes");
        let snapshot = crate::scheme_store::create_scheme(
            &library,
            "test",
            "测试",
            CURSOR_SCHEME_ORDER,
            Duration::from_secs(2),
        )
        .unwrap();
        fn create_cursor(root: &Path, name: &str, payload: u8) -> std::path::PathBuf {
            let mut bytes = vec![0, 0, 2, 0, 1, 0, 1, 1, 0, 0, 0, 0, 0, 0];
            bytes.extend_from_slice(&1u32.to_le_bytes());
            bytes.extend_from_slice(&22u32.to_le_bytes());
            bytes.push(payload);
            let path = root.join(name);
            fs::write(&path, bytes).unwrap();
            path
        }
        let first = create_cursor(root.path(), "first.cur", 10);
        let second = create_cursor(root.path(), "second.cur", 20);
        let snapshot =
            set_role(&library, "test", snapshot.revision, "Arrow", Some(&first)).unwrap();
        let same = set_role(&library, "test", snapshot.revision, "Arrow", Some(&first)).unwrap();
        assert_eq!(same.revision, snapshot.revision);
        let replaced = set_role(&library, "test", same.revision, "Arrow", Some(&second)).unwrap();
        assert_eq!(replaced.extras.len(), 1);
        let cleared = set_role(&library, "test", replaced.revision, "Arrow", None).unwrap();
        assert!(cleared.files.is_empty());
        let stored: BTreeSet<_> = cleared
            .extras
            .iter()
            .map(|path| fs::read(cleared.scheme_dir.join(path)).unwrap())
            .collect();
        let expected = BTreeSet::from([fs::read(first).unwrap(), fs::read(second).unwrap()]);
        assert_eq!(stored, expected);
        let existing = cleared.scheme_dir.join(&cleared.extras[0]);
        let assigned =
            set_role(&library, "test", cleared.revision, "Arrow", Some(&existing)).unwrap();
        assert_eq!(assigned.files.len(), 1);
        assert_eq!(assigned.extras.len(), 1);
    }
}
