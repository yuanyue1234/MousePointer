use crate::{
    import_workflow::materialize_image,
    importer,
    inf::CURSOR_SCHEME_ORDER,
    preview::validate_cursor_file,
    scheme_store::{SchemeSnapshot, commit_prepared_scheme, load_scheme},
};
use serde_json::{Value, json};
use std::{collections::BTreeSet, fs, io, path::Path, time::Duration};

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
    let mut snapshot = load_scheme(library, key, CURSOR_SCHEME_ORDER).map_err(io::Error::other)?;
    if snapshot.revision != expected_revision {
        return Err(io::Error::other("方案已更新，请刷新后重试"));
    }
    if source.is_none() && !snapshot.files.contains_key(role) {
        return Ok(snapshot);
    }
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
    let mut manifest = snapshot.manifest;
    manifest.insert("files".into(), json!(snapshot.files));
    manifest.insert("extras".into(), json!(snapshot.extras));
    manifest.insert("source_files".into(), json!(snapshot.source_files));
    manifest.insert("hotspots".into(), json!(snapshot.hotspots));
    manifest.insert(
        "resource_only".into(),
        Value::Bool(snapshot.files.is_empty()),
    );
    commit_prepared_scheme(
        library,
        key,
        stage.path(),
        &manifest,
        CURSOR_SCHEME_ORDER,
        Some(expected_revision),
        Duration::from_secs(5),
    )
    .map_err(io::Error::other)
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
