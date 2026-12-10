//! Pure Rust resource import rules: archive-member safety and quotas, resource
//! filtering, directory enumeration, and the "no INF -> no forced role mapping"
//! business rule.
//!
//! Reference implementations:
//!   - `cursor_core/importer.py` (`path_is_safe_relative`, `validate_archive_members`,
//!     `resource_filter_reason`, `replacement_resource_content_reason`)
//!   - `ui_pages/scheme_page.py` (`detectSchemeRoots`, `extraResourcesFromRoot`,
//!     `importRootAsScheme`)
//!
//! Archive decompression itself (ZIP/7z/RAR/EXE) is intentionally not implemented
//! here. This module only validates member lists and decides import outcomes;
//! CUR/ANI byte validation reuses [`crate::cursor_codec`] and INF/role mapping
//! reuses [`crate::inf`].

use crate::cursor_codec::{is_ani_data, is_cur_data, parse_ani, parse_cur_entries};
use crate::inf;
use std::collections::{BTreeMap, HashSet};
use std::error::Error;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

pub const MAX_IMPORT_FILES: usize = 3000;
pub const MAX_IMPORT_UNPACKED_BYTES: u64 = 512 * 1024 * 1024;
pub const MAX_IMPORT_MEMBER_BYTES: u64 = 128 * 1024 * 1024;
pub const IMAGE_RESOURCE_MAX_BYTES: u64 = 1 * 1024 * 1024;
pub const CURSOR_RESOURCE_MAX_BYTES: u64 = 8 * 1024 * 1024;

pub const CURSOR_PACKAGE_MANIFEST: &str = "mousepointer-package.json";

pub const CURSOR_RESOURCE_EXTS: [&str; 2] = [".cur", ".ani"];
pub const IMAGE_RESOURCE_EXTS: [&str; 7] =
    [".png", ".jpg", ".jpeg", ".bmp", ".gif", ".webp", ".ico"];
pub const ARCHIVE_RESOURCE_EXTS: [&str; 4] = [".zip", ".rar", ".7z", ".exe"];
pub const DOCUMENT_RESOURCE_EXTS: [&str; 14] = [
    ".pdf", ".doc", ".docx", ".xls", ".xlsx", ".ppt", ".pptx", ".rtf", ".txt", ".md", ".html",
    ".htm", ".url", ".lnk",
];

/// Lowercased file extension including the leading dot, mirroring `Path.suffix.lower()`.
pub fn lower_extension(path: &Path) -> Option<String> {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| format!(".{}", ext.to_ascii_lowercase()))
}

pub fn is_cursor_resource_ext(ext: &str) -> bool {
    CURSOR_RESOURCE_EXTS.contains(&ext)
}

pub fn is_image_resource_ext(ext: &str) -> bool {
    IMAGE_RESOURCE_EXTS.contains(&ext)
}

pub fn is_extra_resource_ext(ext: &str) -> bool {
    is_cursor_resource_ext(ext) || is_image_resource_ext(ext)
}

pub fn is_document_resource_ext(ext: &str) -> bool {
    DOCUMENT_RESOURCE_EXTS.contains(&ext)
}

pub fn is_archive_resource_ext(ext: &str) -> bool {
    ARCHIVE_RESOURCE_EXTS.contains(&ext)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportError {
    pub message: String,
}

impl ImportError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for ImportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl Error for ImportError {}

/// Decide whether an archive member name is a safe relative path.
///
/// Empty names, absolute/rooted paths, drive prefixes and any `..` component are
/// rejected. Unlike `cursor_core.importer.path_is_safe_relative`, this also rejects
/// root-only Windows paths such as `/foo`, which `Path.is_absolute()` misses when no
/// drive is present but which still escape the extraction root.
pub fn path_is_safe_relative(name: &str) -> bool {
    let normalized = name.replace('\\', "/");
    let trimmed = normalized.trim();
    if trimmed.is_empty() {
        return false;
    }
    let path = Path::new(trimmed);
    if path.is_absolute() || path.has_root() {
        return false;
    }
    path.components()
        .all(|component| matches!(component, Component::Normal(_) | Component::CurDir))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveMember {
    pub name: String,
    pub size: u64,
    pub encrypted: bool,
}

/// Validate an archive member list against the import file-count, per-member size,
/// total-unpacked-size, encryption and path-safety limits.
pub fn validate_archive_members(members: &[ArchiveMember]) -> Result<(), ImportError> {
    let files: Vec<&ArchiveMember> = members
        .iter()
        .filter(|member| {
            !member.name.is_empty() && !member.name.ends_with('/') && !member.name.ends_with('\\')
        })
        .collect();

    if files.len() > MAX_IMPORT_FILES {
        return Err(ImportError::new(format!(
            "压缩包文件过多（{} 个），为避免无响应已停止导入。",
            files.len()
        )));
    }

    let mut total: u64 = 0;
    for member in &files {
        if member.encrypted {
            return Err(ImportError::new("暂不支持导入加密压缩包。"));
        }
        if !path_is_safe_relative(&member.name) {
            return Err(ImportError::new(format!(
                "压缩包包含不安全路径：{}",
                member.name
            )));
        }
        if member.size > MAX_IMPORT_MEMBER_BYTES {
            return Err(ImportError::new(format!(
                "压缩包内单个文件过大：{}",
                member.name
            )));
        }
        total = total.saturating_add(member.size);
    }

    if total > MAX_IMPORT_UNPACKED_BYTES {
        return Err(ImportError::new(format!(
            "压缩包解压后体积过大（约 {}MB），为避免无响应已停止导入。",
            total / (1024 * 1024)
        )));
    }

    Ok(())
}

/// Filter reason for a resource file, empty when the file is acceptable.
pub fn resource_filter_reason(path: &Path) -> String {
    let ext = lower_extension(path);
    if !path.is_file() {
        return "不是文件".to_string();
    }
    if ext.as_deref().is_some_and(is_document_resource_ext) {
        return "文档或链接文件已排除".to_string();
    }
    let ext = ext.as_deref().unwrap_or("");
    if !is_extra_resource_ext(ext) {
        return "不支持的资源格式".to_string();
    }
    let size = match fs::metadata(path) {
        Ok(meta) => meta.len(),
        Err(err) => return format!("无法读取大小：{err}"),
    };
    if is_image_resource_ext(ext) && size > IMAGE_RESOURCE_MAX_BYTES {
        return "图片/GIF/ICO 超过 1MB".to_string();
    }
    if is_cursor_resource_ext(ext) && size > CURSOR_RESOURCE_MAX_BYTES {
        return "鼠标指针文件超过 8MB".to_string();
    }
    String::new()
}

/// Validate resource bytes before an editor replacement mutates its state.
///
/// CUR/ANI content is parsed through [`crate::cursor_codec`]. Image content
/// verification is deferred to the image decoder; only the extension is checked here.
pub fn replacement_resource_content_reason(path: &Path) -> String {
    let Some(ext) = lower_extension(path) else {
        return "不支持的资源格式".to_string();
    };
    if is_cursor_resource_ext(&ext) {
        let data = match fs::read(path) {
            Ok(data) => data,
            Err(err) => return format!("文件内容无法读取：{err}"),
        };
        if is_ani_data(&data) {
            return match parse_ani(&data) {
                Ok(_) => String::new(),
                Err(err) => err.message,
            };
        }
        if is_cur_data(&data) {
            return match parse_cur_entries(&data) {
                Ok(_) => String::new(),
                Err(err) => err.message,
            };
        }
        return format!("{} 文件头无效", ext[1..].to_ascii_uppercase());
    }
    if is_image_resource_ext(&ext) {
        return String::new();
    }
    "不支持的资源格式".to_string()
}

fn collect_files_into(dir: &Path, out: &mut Vec<PathBuf>) -> io::Result<()> {
    let mut entries = fs::read_dir(dir)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            if let Ok(meta) = fs::metadata(&path)
                && meta.is_file()
            {
                out.push(path);
            }
            continue;
        }
        if file_type.is_dir() {
            collect_files_into(&path, out)?;
        } else if file_type.is_file() {
            out.push(path);
        }
    }
    Ok(())
}

fn collect_files(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    if dir.is_dir() {
        collect_files_into(dir, &mut out)?;
    }
    Ok(out)
}

fn dedup_paths(paths: &mut Vec<PathBuf>) {
    let mut seen = HashSet::new();
    paths.retain(|path| seen.insert(path.clone()));
}

fn contains_inf(root: &Path) -> io::Result<bool> {
    let files = collect_files(root)?;
    Ok(files
        .iter()
        .any(|path| lower_extension(path).as_deref() == Some(".inf")))
}

fn contains_extra_resource(root: &Path, files: &[PathBuf]) -> bool {
    files.iter().any(|path| {
        path.strip_prefix(root).is_ok()
            && lower_extension(path)
                .as_deref()
                .is_some_and(is_extra_resource_ext)
    })
}

/// Enumerate import roots inside an extracted package, matching
/// `SchemePage.detectSchemeRoots`: package manifests win, then INF parents that own
/// cursor/image resources, then sibling directories that own resources, then the
/// extracted directory itself.
pub fn detect_scheme_roots(extracted: &Path) -> io::Result<Vec<PathBuf>> {
    let files = collect_files(extracted)?;

    let mut roots: Vec<PathBuf> = files
        .iter()
        .filter(|path| {
            path.file_name().and_then(|name| name.to_str()) == Some(CURSOR_PACKAGE_MANIFEST)
        })
        .filter_map(|path| path.parent().map(Path::to_path_buf))
        .collect();
    dedup_paths(&mut roots);
    if !roots.is_empty() {
        return Ok(roots);
    }

    let mut inf_roots: Vec<PathBuf> = files
        .iter()
        .filter(|path| lower_extension(path).as_deref() == Some(".inf"))
        .filter_map(|path| path.parent().map(Path::to_path_buf))
        .filter(|root| contains_extra_resource(root, &files))
        .collect();
    dedup_paths(&mut inf_roots);
    if !inf_roots.is_empty() {
        return Ok(inf_roots);
    }

    let mut child_roots: Vec<PathBuf> = Vec::new();
    if extracted.is_dir() {
        let mut children = fs::read_dir(extracted)?.collect::<Result<Vec<_>, _>>()?;
        children.sort_by_key(|entry| entry.file_name());
        for entry in children {
            let child = entry.path();
            if child.is_dir() && contains_extra_resource(&child, &files) {
                child_roots.push(child);
            }
        }
    }
    if child_roots.len() > 1 {
        return Ok(child_roots);
    }
    Ok(vec![extracted.to_path_buf()])
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExtraScan {
    pub extras: Vec<PathBuf>,
    pub filtered: Vec<(PathBuf, String)>,
}

/// Collect resources under `search_root` (or `root`) that are not already mapped,
/// keeping unmatched files as extras and recording filtered document/unsupported files.
pub fn scan_extra_resources(
    root: &Path,
    search_root: Option<&Path>,
    mapping: &BTreeMap<String, PathBuf>,
) -> io::Result<ExtraScan> {
    let base = search_root.unwrap_or(root);
    let files = collect_files(base)?;

    let mut mapped: HashSet<PathBuf> = HashSet::new();
    for path in mapping.values() {
        if path.exists()
            && let Ok(canonical) = fs::canonicalize(path)
        {
            mapped.insert(canonical);
        }
    }

    let mut extras = Vec::new();
    let mut filtered = Vec::new();
    for path in files {
        let reason = resource_filter_reason(&path);
        if !reason.is_empty() {
            let filterable = lower_extension(&path)
                .as_deref()
                .is_some_and(|ext| is_extra_resource_ext(ext) || is_document_resource_ext(ext));
            if path.is_file() && filterable {
                filtered.push((path, reason));
            }
            continue;
        }
        if let Ok(canonical) = fs::canonicalize(&path)
            && mapped.contains(&canonical)
        {
            continue;
        }
        extras.push(path);
    }

    Ok(ExtraScan { extras, filtered })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportKind {
    Package,
    Scheme { has_inf: bool },
    ResourceOnly { has_inf: bool },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportPlan {
    pub kind: ImportKind,
    pub mapping: BTreeMap<String, PathBuf>,
}

/// Classify a detected import root and resolve its role mapping.
///
/// The "no INF -> no forced role mapping" rule is encoded by delegating to
/// [`crate::inf::parse_inf_mapping`] with filename fallback enabled: files are mapped
/// only when their names match role keywords or numeric prefixes, unmatched resources
/// remain extras, and an empty mapping becomes a resource-only import instead of
/// forcing every file into a role.
pub fn plan_import_root(root: &Path) -> io::Result<ImportPlan> {
    if root.join(CURSOR_PACKAGE_MANIFEST).is_file() {
        return Ok(ImportPlan {
            kind: ImportKind::Package,
            mapping: BTreeMap::new(),
        });
    }

    let has_inf = contains_inf(root)?;
    let mapping = inf::parse_inf_mapping(root, true)?;
    let kind = if mapping.is_empty() {
        ImportKind::ResourceOnly { has_inf }
    } else {
        ImportKind::Scheme { has_inf }
    };
    Ok(ImportPlan { kind, mapping })
}

/// User-facing import note for a resolved import kind.
pub fn import_note(kind: ImportKind) -> &'static str {
    match kind {
        ImportKind::Package => "",
        ImportKind::Scheme { has_inf: true } => "INF 映射已识别。",
        ImportKind::Scheme { has_inf: false } => "未包含 INF，已根据文件名或编号识别鼠标角色。",
        ImportKind::ResourceOnly { has_inf: true } => {
            "INF 和文件名均未识别到鼠标角色映射，已作为资源包导入。"
        }
        ImportKind::ResourceOnly { has_inf: false } => {
            "文件名未识别到鼠标角色映射，已作为资源包导入。"
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use std::collections::BTreeSet;

    proptest! {
        #[test]
        fn unsafe_relative_paths_are_rejected(
            segments in prop::collection::vec(
                prop_oneof![
                    Just("a"), Just("b"), Just(".."), Just("."), Just("C:"),
                    Just("cur.cur"), Just("ani.ani"), Just(""), Just(" "),
                ],
                0..8,
            ),
            sep in prop_oneof![Just("/"), Just("\\")],
        ) {
            let name = segments.join(sep);
            let normalized = name.replace('\\', "/");
            let parts: Vec<&str> = normalized.split('/').collect();
            let has_parent = parts.iter().any(|part| *part == "..");
            let has_drive = normalized.len() >= 2
                && normalized.as_bytes()[0].is_ascii_alphabetic()
                && normalized.as_bytes()[1] == b':';
            let model_unsafe = normalized.trim().is_empty()
                || normalized.starts_with('/')
                || has_parent
                || has_drive;

            if model_unsafe {
                prop_assert!(!path_is_safe_relative(&name), "accepted unsafe path {name:?}");
            }
        }

        #[test]
        fn accepted_relative_paths_never_escape_base(
            segments in prop::collection::vec("[a-z][0-9]{0,4}", 1..6),
            sep in prop_oneof![Just("/"), Just("\\")],
        ) {
            let name = segments.join(sep);
            prop_assert!(path_is_safe_relative(&name), "rejected safe path {name:?}");

            let base = tempfile::tempdir().unwrap();
            let base_canon = base.path().canonicalize().unwrap();
            let joined = base.path().join(&name);
            if let Some(parent) = joined.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(&joined, b"x").unwrap();
            let canonical = joined.canonicalize().unwrap();
            prop_assert!(canonical.starts_with(&base_canon), "escaped base via {name:?}");
        }

        #[test]
        fn archive_member_limits_are_consistent(
            members in prop::collection::vec(
                (
                    prop_oneof![
                        Just(0u64),
                        Just(1u64),
                        Just(MAX_IMPORT_MEMBER_BYTES - 1),
                        Just(MAX_IMPORT_MEMBER_BYTES),
                        Just(MAX_IMPORT_MEMBER_BYTES + 1),
                        Just(MAX_IMPORT_UNPACKED_BYTES / 2),
                        Just(MAX_IMPORT_UNPACKED_BYTES),
                    ],
                    any::<bool>(),
                ),
                0..8,
            ),
        ) {
            let members: Vec<ArchiveMember> = members
                .into_iter()
                .enumerate()
                .map(|(index, (size, encrypted))| ArchiveMember {
                    name: format!("asset_{index}.cur"),
                    size,
                    encrypted,
                })
                .collect();

            let total: u64 = members.iter().map(|member| member.size).sum();
            let too_many = members.len() > MAX_IMPORT_FILES;
            let oversized = members.iter().any(|member| member.size > MAX_IMPORT_MEMBER_BYTES);
            let encrypted_any = members.iter().any(|member| member.encrypted);
            let too_large = total > MAX_IMPORT_UNPACKED_BYTES;

            match validate_archive_members(&members) {
                Ok(()) => {
                    prop_assert!(!too_many && !oversized && !encrypted_any && !too_large);
                }
                Err(error) => {
                    prop_assert!(too_many || oversized || encrypted_any || too_large);
                    prop_assert!(!error.message.is_empty());
                }
            }
        }
    }

    #[test]
    fn path_safety_rejects_absolute_drive_and_parent_components() {
        for unsafe_name in [
            "../evil.cur",
            "a/../b.cur",
            "/rooted.cur",
            "C:/abs.cur",
            "C:drive.cur",
            "",
            "  ",
        ] {
            assert!(
                !path_is_safe_relative(unsafe_name),
                "{unsafe_name:?} should be unsafe"
            );
        }
        for safe_name in [
            "arrow.cur",
            "Cursors/arrow.cur",
            "./arrow.cur",
            "a/./b.cur",
            ".",
        ] {
            assert!(
                path_is_safe_relative(safe_name),
                "{safe_name:?} should be safe"
            );
        }
    }

    #[test]
    fn archive_validation_rejects_unsafe_and_over_limit_members() {
        let unsafe_member = validate_archive_members(&[ArchiveMember {
            name: "../evil.cur".into(),
            size: 1,
            encrypted: false,
        }])
        .unwrap_err();
        assert!(unsafe_member.message.contains("不安全路径"));

        let encrypted = validate_archive_members(&[ArchiveMember {
            name: "secret.cur".into(),
            size: 1,
            encrypted: true,
        }])
        .unwrap_err();
        assert!(encrypted.message.contains("加密"));

        let oversized = validate_archive_members(&[ArchiveMember {
            name: "big.cur".into(),
            size: MAX_IMPORT_MEMBER_BYTES + 1,
            encrypted: false,
        }])
        .unwrap_err();
        assert!(oversized.message.contains("单个文件过大"));

        let too_many: Vec<ArchiveMember> = (0..=MAX_IMPORT_FILES)
            .map(|index| ArchiveMember {
                name: format!("{index}.cur"),
                size: 0,
                encrypted: false,
            })
            .collect();
        let too_many_error = validate_archive_members(&too_many).unwrap_err();
        assert!(too_many_error.message.contains("文件过多"));

        let too_large: Vec<ArchiveMember> = (0..5)
            .map(|index| ArchiveMember {
                name: format!("{index}.cur"),
                size: MAX_IMPORT_MEMBER_BYTES,
                encrypted: false,
            })
            .collect();
        let too_large_error = validate_archive_members(&too_large).unwrap_err();
        assert!(too_large_error.message.contains("体积过大"));

        assert!(
            validate_archive_members(&[ArchiveMember {
                name: "ok.cur".into(),
                size: 1,
                encrypted: false,
            }])
            .is_ok()
        );
    }

    #[test]
    fn resource_filter_excludes_documents_and_large_images() {
        let tmp = tempfile::tempdir().unwrap();
        let pdf = tmp.path().join("readme.pdf");
        let png = tmp.path().join("large.png");
        let cur = tmp.path().join("large.cur");
        fs::write(&pdf, b"%PDF").unwrap();
        fs::write(&png, vec![0u8; (IMAGE_RESOURCE_MAX_BYTES + 1) as usize]).unwrap();
        fs::write(&cur, vec![0u8; (IMAGE_RESOURCE_MAX_BYTES + 1) as usize]).unwrap();

        assert!(resource_filter_reason(&pdf).contains("文档"));
        assert!(resource_filter_reason(&png).contains("1MB"));
        assert_eq!(resource_filter_reason(&cur), "");
    }

    #[test]
    fn cursor_content_validation_uses_codec_parser() {
        let tmp = tempfile::tempdir().unwrap();

        let bad = tmp.path().join("bad.cur");
        fs::write(&bad, b"not a cursor").unwrap();
        assert!(replacement_resource_content_reason(&bad).contains("文件头无效"));

        let truncated = tmp.path().join("truncated.cur");
        fs::write(&truncated, b"\x00\x00\x02\x00\x00\x00").unwrap();
        let reason = replacement_resource_content_reason(&truncated);
        assert!(reason.contains("图标"), "unexpected codec error: {reason}");

        // Minimal valid CUR: one 1x1 frame with a one-byte payload.
        let mut valid = Vec::new();
        valid.extend_from_slice(&[
            0x00, 0x00, 0x02, 0x00, 0x01, 0x00, // reserved=0, type=CUR, count=1
            0x01, 0x01, 0x00, 0x00, // width=1, height=1, colors=0, reserved=0
            0x00, 0x00, 0x00, 0x00, // hotspot (0, 0)
            0x01, 0x00, 0x00, 0x00, // image size = 1
            0x16, 0x00, 0x00, 0x00, // image offset = 22
            0x00, // payload byte
        ]);
        let valid_path = tmp.path().join("valid.cur");
        fs::write(&valid_path, valid).unwrap();
        assert_eq!(replacement_resource_content_reason(&valid_path), "");
    }

    #[test]
    fn detect_scheme_roots_splits_sibling_resources() {
        let tmp = tempfile::tempdir().unwrap();
        let extracted = tmp.path().join("package");
        let first = extracted.join("First");
        let second = extracted.join("Second");
        fs::create_dir_all(&first).unwrap();
        fs::create_dir_all(&second).unwrap();
        fs::write(first.join("arrow.cur"), b"cur").unwrap();
        fs::write(first.join("preview-first.png"), b"png").unwrap();
        fs::write(second.join("help.cur"), b"cur").unwrap();
        fs::write(second.join("preview-second.png"), b"png").unwrap();

        let roots = detect_scheme_roots(&extracted).unwrap();
        let names: BTreeSet<String> = roots
            .iter()
            .map(|root| root.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        let expected: BTreeSet<String> = ["First".to_string(), "Second".to_string()]
            .into_iter()
            .collect();
        assert_eq!(names, expected);
    }

    #[test]
    fn no_inf_uses_filename_mapping_without_force_fill() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("package");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("arrow.cur"), b"cur").unwrap();
        fs::write(root.join("preview.png"), b"png").unwrap();
        fs::write(root.join("manual.pdf"), b"%PDF").unwrap();

        let plan = plan_import_root(&root).unwrap();
        assert_eq!(plan.kind, ImportKind::Scheme { has_inf: false });
        assert_eq!(plan.mapping.len(), 1);
        assert_eq!(
            plan.mapping["Arrow"]
                .file_name()
                .and_then(|name| name.to_str()),
            Some("arrow.cur")
        );

        let scan = scan_extra_resources(&root, Some(&root), &plan.mapping).unwrap();
        assert_eq!(scan.extras.len(), 1);
        assert_eq!(
            scan.extras[0].file_name().and_then(|name| name.to_str()),
            Some("preview.png")
        );
        assert_eq!(scan.filtered.len(), 1);
        assert!(scan.filtered[0].1.contains("文档"));
    }
}
