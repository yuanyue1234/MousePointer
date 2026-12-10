use crate::{
    cursor_codec::rewrite_cur_hotspot_bytes,
    importer::{self, ImportKind},
    inf::CURSOR_SCHEME_ORDER,
    package_installer, packages,
    preview::validate_cursor_file,
    scheme_store::{self, SchemeSnapshot},
};
use image::{
    ExtendedColorType, ImageEncoder, ImageReader, Limits, RgbaImage, codecs::ico::IcoEncoder,
};
use serde_json::{Map, Value, json};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub fn import_path(
    library: &Path,
    source: &Path,
    cancel: &AtomicBool,
) -> io::Result<Vec<SchemeSnapshot>> {
    check_cancel(cancel)?;
    let source = fs::canonicalize(source)?;
    let name = source
        .file_stem()
        .and_then(|name| name.to_str())
        .unwrap_or("鼠标方案");
    if source.is_dir() {
        return import_directory(library, &source, name, cancel);
    }
    let extension = importer::lower_extension(&source).unwrap_or_default();
    if importer::is_archive_resource_ext(&extension) {
        let unpacked = packages::unpack(&source, cancel)?;
        return import_directory(library, unpacked.path(), name, cancel);
    }
    if extension == ".inf" {
        let directory = source
            .parent()
            .ok_or_else(|| invalid("找不到 INF 所在目录"))?;
        return import_directory(library, directory, name, cancel);
    }
    if !importer::is_extra_resource_ext(&extension) {
        return Err(invalid("不支持此导入格式"));
    }
    let reason = importer::resource_filter_reason(&source);
    if !reason.is_empty() {
        return Err(invalid(reason));
    }
    let prepared = tempfile::tempdir()?;
    let filename = source.file_name().ok_or_else(|| invalid("文件名称无效"))?;
    fs::copy(&source, prepared.path().join(filename))?;
    Ok(vec![import_root(library, prepared.path(), name, cancel)?])
}

fn import_directory(
    library: &Path,
    directory: &Path,
    name: &str,
    cancel: &AtomicBool,
) -> io::Result<Vec<SchemeSnapshot>> {
    let roots = importer::detect_scheme_roots(directory)?;
    roots
        .iter()
        .map(|root| {
            let root_name = if roots.len() == 1 {
                name
            } else {
                root.file_name()
                    .and_then(|part| part.to_str())
                    .unwrap_or(name)
            };
            import_root(library, root, root_name, cancel)
        })
        .collect()
}

fn import_root(
    library: &Path,
    root: &Path,
    name: &str,
    cancel: &AtomicBool,
) -> io::Result<SchemeSnapshot> {
    check_cancel(cancel)?;
    let root = fs::canonicalize(root)?;
    let plan = importer::plan_import_root(&root)?;
    if plan.kind == ImportKind::Package {
        return package_installer::register_cursor_package(&root, library, CURSOR_SCHEME_ORDER)
            .map(|result| result.snapshot)
            .map_err(io::Error::other);
    }
    let extras = importer::scan_extra_resources(&root, None, &plan.mapping)?;
    let staged = tempfile::tempdir()?;
    let mut files = Map::new();
    let mut sources = Map::new();
    for (index, (role, path)) in plan.mapping.into_iter().enumerate() {
        check_cancel(cancel)?;
        let path = checked_file(&root, &path)?;
        let reason = importer::resource_filter_reason(&path);
        if !reason.is_empty() {
            return Err(invalid(reason));
        }
        let ext = importer::lower_extension(&path).unwrap_or_default();
        if importer::is_cursor_resource_ext(&ext) {
            validate_cursor_file(&path)?;
            let filename = format!("role-{index}{ext}");
            fs::copy(&path, staged.path().join(&filename))?;
            files.insert(role, Value::String(filename));
        } else {
            let filename = format!("role-{index}.cur");
            let original = format!("source-{index}{ext}");
            let cursor = materialize_image(&path, &role)?;
            fs::write(staged.path().join(&filename), cursor)?;
            fs::copy(&path, staged.path().join(&original))?;
            sources.insert(filename.clone(), Value::String(original));
            files.insert(role, Value::String(filename));
        }
    }
    let mut extra_names = Vec::new();
    for (index, path) in extras.extras.into_iter().enumerate() {
        check_cancel(cancel)?;
        let path = checked_file(&root, &path)?;
        let ext = importer::lower_extension(&path).unwrap_or_default();
        let filename = format!("resource-{index}{ext}");
        fs::copy(path, staged.path().join(&filename))?;
        extra_names.push(filename);
    }
    if files.is_empty() && extra_names.is_empty() {
        return Err(invalid("没有可导入的指针或图片"));
    }
    let manifest = json!({
        "name": name,
        "files": files,
        "extras": extra_names,
        "source_files": sources,
        "resource_only": files.is_empty(),
        "import_note": importer::import_note(plan.kind),
    });
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?;
    let key = format!("import-{}-{}", std::process::id(), stamp.as_nanos());
    check_cancel(cancel)?;
    scheme_store::commit_prepared_scheme(
        library,
        &key,
        staged.path(),
        manifest.as_object().expect("object manifest"),
        CURSOR_SCHEME_ORDER,
        Some(0),
        Duration::from_secs(5),
    )
    .map_err(io::Error::other)
}

fn checked_file(root: &Path, path: &Path) -> io::Result<PathBuf> {
    let path = fs::canonicalize(path)?;
    if !path.starts_with(root) || !path.is_file() {
        return Err(invalid("导入资源路径越界"));
    }
    Ok(path)
}

pub(crate) fn materialize_image(path: &Path, role: &str) -> io::Result<Vec<u8>> {
    let mut reader = ImageReader::open(path)?.with_guessed_format()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    let decoded = reader.decode().map_err(io::Error::other)?;
    let glyph = decoded.thumbnail(48, 48).into_rgba8();
    let mut square = RgbaImage::new(48, 48);
    image::imageops::overlay(&mut square, &glyph, 0, 0);
    let mut cursor = Vec::new();
    IcoEncoder::new(&mut cursor)
        .write_image(square.as_raw(), 48, 48, ExtendedColorType::Rgba8)
        .map_err(io::Error::other)?;
    cursor[2] = 2;
    cursor[10..14].fill(0);
    let hotspot = match role {
        "Arrow" | "Help" | "AppStarting" => (0.02, 0.02),
        "NWPen" => (0.05, 0.95),
        "UpArrow" => (0.50, 0.02),
        "Hand" => (0.25, 0.02),
        _ => (0.50, 0.50),
    };
    rewrite_cur_hotspot_bytes(&cursor, hotspot).map_err(io::Error::other)
}

fn check_cancel(cancel: &AtomicBool) -> io::Result<()> {
    if cancel.load(Ordering::Relaxed) {
        return Err(io::Error::new(io::ErrorKind::Interrupted, "已取消导入"));
    }
    Ok(())
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor_codec::parse_cur_entries;

    #[test]
    fn imports_a_mapped_image_and_retains_the_original() {
        let directory = tempfile::tempdir().unwrap();
        let library = tempfile::tempdir().unwrap();
        let source = directory.path().join("arrow.png");
        let original = RgbaImage::from_pixel(20, 30, image::Rgba([100, 30, 20, 255]));
        original.save(&source).unwrap();
        let imported = import_path(library.path(), &source, &AtomicBool::new(false)).unwrap();
        let snapshot = &imported[0];
        let cursor = &snapshot.files["Arrow"];
        let bytes = fs::read(snapshot.scheme_dir.join(cursor)).unwrap();
        assert_eq!(parse_cur_entries(&bytes).unwrap()[0].width, 48);
        assert_eq!(
            fs::read(snapshot.scheme_dir.join(&snapshot.source_files[cursor])).unwrap(),
            fs::read(&source).unwrap(),
        );
    }

    #[test]
    fn cancelled_import_does_not_publish_a_scheme() {
        let library = tempfile::tempdir().unwrap();
        let source = Path::new("unused.cur");
        let error = import_path(library.path(), source, &AtomicBool::new(true)).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Interrupted);
        assert_eq!(fs::read_dir(library.path()).unwrap().count(), 0);
    }
}
