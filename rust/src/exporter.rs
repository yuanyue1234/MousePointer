use crate::{
    cursor_apply::sha256_hex,
    inf::CURSOR_SCHEME_ORDER,
    package_installer::{
        CURSOR_PACKAGE_FORMAT, CURSOR_PACKAGE_MANIFEST, CURSOR_PACKAGE_VERSION, sha256_json,
    },
    scheme_store::load_scheme,
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Write},
    path::Path,
};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

pub fn export_zip(library: &Path, key: &str, destination: &Path) -> io::Result<()> {
    let snapshot = load_scheme(library, key, CURSOR_SCHEME_ORDER).map_err(io::Error::other)?;
    if snapshot.files.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "此方案没有可导出的指针",
        ));
    }
    let destination_dir = destination
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut temporary = tempfile::NamedTempFile::new_in(destination_dir)?;
    let mut zip = ZipWriter::new(temporary.as_file_mut());
    let mut files = BTreeMap::new();
    let mut extras = Vec::new();
    let mut sources = BTreeMap::new();
    let mut archive_names = BTreeMap::new();
    let mut fingerprints = BTreeMap::new();

    for (role, relative) in &snapshot.files {
        let destination = format!("assets/{role}{}", suffix(relative));
        let bytes = fs::read(snapshot.scheme_dir.join(relative))?;
        add(&mut zip, &destination, &bytes)?;
        fingerprints.insert(destination.clone(), sha256_hex(&bytes));
        archive_names.insert(relative, destination.clone());
        files.insert(role.clone(), destination);
    }
    for (index, relative) in snapshot.extras.iter().enumerate() {
        let destination = format!("extras/resource-{index}{}", suffix(relative));
        let bytes = fs::read(snapshot.scheme_dir.join(relative))?;
        add(&mut zip, &destination, &bytes)?;
        fingerprints.insert(destination.clone(), sha256_hex(&bytes));
        archive_names.insert(relative, destination.clone());
        extras.push(destination);
    }
    for (index, (generated, relative)) in snapshot.source_files.iter().enumerate() {
        let Some(archive_name) = archive_names.get(generated) else {
            continue;
        };
        let destination = format!("sources/original-{index}{}", suffix(relative));
        let bytes = fs::read(snapshot.scheme_dir.join(relative))?;
        add(&mut zip, &destination, &bytes)?;
        fingerprints.insert(destination.clone(), sha256_hex(&bytes));
        sources.insert(archive_name.clone(), destination);
    }

    let cursor_size = snapshot
        .manifest
        .get("cursor_size_pixels")
        .and_then(Value::as_u64);
    let mut manifest = json!({
        "format": CURSOR_PACKAGE_FORMAT,
        "version": CURSOR_PACKAGE_VERSION,
        "key": snapshot.key,
        "name": snapshot.name,
        "files": files,
        "extras": extras,
        "hotspots": snapshot.hotspots,
        "source_files": sources,
        "cursor_size_pixels": cursor_size,
        "fingerprints": fingerprints,
    });
    let package_id = sha256_json(&manifest);
    manifest["package_id"] = package_id.into();
    let inf = installer_inf(&snapshot.name, &files, cursor_size);
    add(
        &mut zip,
        CURSOR_PACKAGE_MANIFEST,
        &serde_json::to_vec_pretty(&manifest)?,
    )?;
    add(&mut zip, "install.inf", &inf)?;
    zip.finish().map_err(io::Error::other)?;
    temporary.as_file().sync_all()?;
    temporary
        .persist(destination)
        .map_err(|error| error.error)?;
    Ok(())
}

pub fn export_scheme_exe(
    library: &Path,
    key: &str,
    launcher: &Path,
    destination: &Path,
) -> io::Result<()> {
    let resources = tempfile::tempdir()?;
    let zip = resources.path().join("scheme.zip");
    export_zip(library, key, &zip)?;
    let parent = destination
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut staged = tempfile::NamedTempFile::new_in(parent)?;
    io::copy(&mut fs::File::open(launcher)?, &mut staged)?;
    let size = io::copy(&mut fs::File::open(zip)?, &mut staged)?;
    staged.write_all(&size.to_le_bytes())?;
    staged.write_all(crate::packages::PACKAGE_FOOTER)?;
    staged.as_file().sync_all()?;
    staged.persist(destination).map_err(|error| error.error)?;
    Ok(())
}

fn suffix(path: &str) -> String {
    Path::new(path)
        .extension()
        .and_then(|ext| ext.to_str())
        .filter(|ext| ext.chars().all(|ch| ch.is_ascii_alphanumeric()))
        .map_or_else(String::new, |ext| format!(".{}", ext.to_ascii_lowercase()))
}

fn add(zip: &mut ZipWriter<&mut fs::File>, name: &str, bytes: &[u8]) -> io::Result<()> {
    zip.start_file(
        name,
        SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
    )
    .map_err(io::Error::other)?;
    zip.write_all(bytes)
}

fn installer_inf(
    theme: &str,
    files: &BTreeMap<String, String>,
    cursor_size: Option<u64>,
) -> Vec<u8> {
    let theme = theme.replace(
        [
            '%', '"', '\r', '\n', '\\', '/', ':', '<', '>', '|', '?', '*',
        ],
        "_",
    );
    let mut text = String::from(concat!(
        "[Version]\r\nSignature=\"$Windows NT$\"\r\n\r\n",
        "[DefaultInstall]\r\nCopyFiles=Cursor.CopyFiles\r\nAddReg=Cursor.AddReg\r\n\r\n",
        "[DestinationDirs]\r\nCursor.CopyFiles=10,\"%CURSOR_DIR%\"\r\n\r\n",
        "[SourceDisksNames]\r\n1=%SCHEME_NAME%,,,\r\n\r\n[SourceDisksFiles]\r\n"
    ));
    for filename in files
        .values()
        .filter_map(|path| path.strip_prefix("assets/"))
    {
        text.push_str(&format!("{filename}=1,assets\r\n"));
    }
    text.push_str("\r\n[Cursor.CopyFiles]\r\n");
    for filename in files
        .values()
        .filter_map(|path| path.strip_prefix("assets/"))
    {
        text.push_str(filename);
        text.push_str("\r\n");
    }
    let entries: Vec<_> = CURSOR_SCHEME_ORDER
        .iter()
        .map(|role| {
            files
                .get(*role)
                .and_then(|path| path.strip_prefix("assets/"))
                .map_or_else(String::new, |name| format!("%10%\\%CURSOR_DIR%\\{name}"))
        })
        .collect();
    text.push_str(&format!(
        "\r\n[Cursor.AddReg]\r\nHKCU,\"Control Panel\\Cursors\\Schemes\",\"%SCHEME_NAME%\",0x00020000,\"{}\"\r\n",
        entries.join(",")
    ));
    text.push_str("HKCU,\"Control Panel\\Cursors\",,0,\"%SCHEME_NAME%\"\r\nHKCU,\"Control Panel\\Cursors\",\"Scheme Source\",0x00010001,2\r\n");
    if let Some(size) = cursor_size {
        text.push_str(&format!(
            "HKCU,\"Control Panel\\Cursors\",\"CursorBaseSize\",0x00010001,{}\r\n",
            size.clamp(1, 256)
        ));
    }
    for (role, value) in CURSOR_SCHEME_ORDER.iter().zip(entries) {
        if !value.is_empty() {
            text.push_str(&format!(
                "HKCU,\"Control Panel\\Cursors\",\"{role}\",0x00020000,\"{value}\"\r\n"
            ));
        }
    }
    text.push_str(&format!(
        "\r\n[Strings]\r\nSCHEME_NAME=\"{theme}\"\r\nCURSOR_DIR=\"Cursors\\{theme}\"\r\n"
    ));
    [0xFEFF]
        .into_iter()
        .chain(text.encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        inf::parse_inf_mapping, package_installer::register_cursor_package, packages, scheme_store,
    };
    use std::{sync::atomic::AtomicBool, time::Duration};

    #[test]
    fn zip_roundtrip_preserves_roles_assets_and_legacy_inf_mapping() {
        let working = tempfile::tempdir().unwrap();
        let source = working.path().join("source");
        let library = working.path().join("library");
        fs::create_dir(&source).unwrap();
        fs::write(source.join("arrow.cur"), b"sample").unwrap();
        scheme_store::commit_prepared_scheme(&library, "sample", &source,
            json!({"name": "测试", "files": {"Arrow": "arrow.cur"}, "hotspots": {"Arrow": [0.2, 0.5]}})
                .as_object().unwrap(),
            CURSOR_SCHEME_ORDER, Some(0), Duration::from_secs(5),
        ).unwrap();
        let zip = working.path().join("theme.zip");
        export_zip(&library, "sample", &zip).unwrap();
        let unpacked = packages::unpack(&zip, &AtomicBool::new(false)).unwrap();
        let mapping = parse_inf_mapping(unpacked.path(), false).unwrap();
        assert_eq!(fs::read(&mapping["Arrow"]).unwrap(), b"sample");
        let result = register_cursor_package(
            unpacked.path(),
            &working.path().join("registered"),
            CURSOR_SCHEME_ORDER,
        )
        .unwrap();
        assert_eq!(result.snapshot.name, "测试");
        assert_eq!(result.snapshot.hotspots["Arrow"], (0.2, 0.5));

        let launcher = working.path().join("stub.exe");
        fs::write(&launcher, b"MZ fixture only").unwrap();
        let embedded = working.path().join("theme.exe");
        export_scheme_exe(&library, "sample", &launcher, &embedded).unwrap();
        assert!(packages::contains_embedded_package(&embedded).unwrap());
        let payload = packages::unpack(&embedded, &AtomicBool::new(false)).unwrap();
        let reinstall = register_cursor_package(
            payload.path(),
            &working.path().join("registered"),
            CURSOR_SCHEME_ORDER,
        )
        .unwrap();
        assert!(reinstall.reused);
        assert_eq!(reinstall.snapshot.key, result.snapshot.key);
    }
}
