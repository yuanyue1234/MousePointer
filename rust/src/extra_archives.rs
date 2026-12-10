//! Safe 7z and RAR archive extraction into a staging directory.
//!
//! Security invariants:
//! - Never execute extracted artifacts or spawn external archive tools (`7z.exe` / `WinRAR.exe`).
//! - Never let underlying archive libraries write directly to the filesystem or follow symlinks,
//!   reparse points, or special Unix file types.
//! - Pre-validate entry counts, member path safety, encryption flags, per-member byte limits,
//!   and total unpacked byte limits matching `crate::importer` and `cursor_core/importer.py`.
//! - Stream every regular file payload through `crate::packages::Budget::write` (which enforces
//!   cancellation, `member_path`, `create_new(true)`, budget quotas, and exact byte counts).

use crate::importer::{
    ArchiveMember, MAX_IMPORT_FILES, MAX_IMPORT_MEMBER_BYTES, path_is_safe_relative,
    validate_archive_members,
};
use crate::packages::{Budget, invalid, member_path};
use sevenz_rust2::{ArchiveEntry, ArchiveReader, Error as SevenzError, Password};
use std::{
    borrow::Cow,
    fs::File,
    io::{self, Read},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};
use unrar::{
    Archive as RarArchive, FileHeader as RarFileHeader, VolumeInfo,
    error::{Code as RarErrorCode, UnrarError},
};

/// Upper bound on 7z decoder dictionary / state memory (256 MiB) to block header memory bombs.
const SEVENZ_MEMORY_LIMIT_KB: usize = 256 * 1024;
const MAX_ARCHIVE_ENTRIES: usize = MAX_IMPORT_FILES * 2;

const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
const FILE_ATTRIBUTE_UNIX_EXTENSION: u32 = 0x8000;
const UNIX_FILE_TYPE_MASK: u32 = 0o170000;
const UNIX_FILE_TYPE_REGULAR: u32 = 0o100000;
const UNIX_FILE_TYPE_DIRECTORY: u32 = 0o040000;
const UNIX_FILE_TYPE_SYMLINK: u32 = 0o120000;

trait ArchiveSink {
    fn write_entry(
        &mut self,
        root: &Path,
        name: &str,
        size: u64,
        reader: &mut dyn Read,
        cancel: &AtomicBool,
    ) -> io::Result<()>;
}

impl ArchiveSink for Budget {
    fn write_entry(
        &mut self,
        root: &Path,
        name: &str,
        size: u64,
        reader: &mut dyn Read,
        cancel: &AtomicBool,
    ) -> io::Result<()> {
        self.write(root, name, size, reader, cancel)
    }
}

/// Dispatch `.7z` and `.rar` archives into safe staging extraction.
///
/// Returns `Ok(true)` when handled, `Ok(false)` for other extensions.
pub(crate) fn unpack_extra(
    source: &Path,
    root: &Path,
    budget: &mut Budget,
    cancel: &AtomicBool,
) -> io::Result<bool> {
    unpack_extra_with_sink(source, root, budget, cancel)
}

fn unpack_extra_with_sink(
    source: &Path,
    root: &Path,
    sink: &mut impl ArchiveSink,
    cancel: &AtomicBool,
) -> io::Result<bool> {
    let extension = source
        .extension()
        .and_then(|suffix| suffix.to_str())
        .unwrap_or_default();
    if extension.eq_ignore_ascii_case("7z") {
        unpack_7z_with_sink(source, root, sink, cancel)?;
        return Ok(true);
    }
    if extension.eq_ignore_ascii_case("rar") {
        unpack_rar_with_sink(source, root, sink, cancel)?;
        return Ok(true);
    }
    Ok(false)
}

fn unpack_7z_with_sink(
    source: &Path,
    root: &Path,
    sink: &mut impl ArchiveSink,
    cancel: &AtomicBool,
) -> io::Result<()> {
    check_cancel(cancel)?;
    let file = File::open(source)?;
    let mut archive =
        ArchiveReader::new_with_memory_limit(file, Password::empty(), SEVENZ_MEMORY_LIMIT_KB)
            .map_err(map_7z_error)?;

    let total_entries = archive.archive().files.len();
    if total_entries > MAX_ARCHIVE_ENTRIES {
        return Err(invalid("压缩包包含过多条目"));
    }

    let mut members = Vec::with_capacity(total_entries);
    for (index, entry) in archive.archive().files.iter().enumerate() {
        check_cancel(cancel)?;
        if archive.archive().is_file_encrypted(index) {
            return Err(invalid("暂不支持导入加密压缩包。"));
        }
        validate_7z_entry(entry)?;
        if !entry.is_directory {
            members.push(ArchiveMember {
                name: entry.name.clone(),
                size: entry.size,
                encrypted: false,
            });
        }
    }
    validate_members_with_importer(&members)?;

    archive
        .for_each_entries(|entry, reader| {
            if let Err(err) = check_cancel(cancel) {
                return Err(SevenzError::Io(err, Cow::Borrowed("导入已取消")));
            }
            if let Err(err) = validate_7z_entry(entry) {
                return Err(SevenzError::Io(err, Cow::Borrowed("7z 条目校验失败")));
            }
            if entry.is_directory {
                return Ok(true);
            }
            if let Err(err) = sink.write_entry(root, &entry.name, entry.size, reader, cancel) {
                return Err(SevenzError::Io(err, Cow::Borrowed("写入解压文件失败")));
            }
            Ok(true)
        })
        .map_err(map_7z_error)
}

fn unpack_rar_with_sink(
    source: &Path,
    root: &Path,
    sink: &mut impl ArchiveSink,
    cancel: &AtomicBool,
) -> io::Result<()> {
    check_cancel(cancel)?;
    // Verify the source path exists and is readable as a regular file before invoking libunrar.
    let _probe = File::open(source)?;

    let mut list_archive = RarArchive::new(source)
        .open_for_listing()
        .map_err(map_rar_error)?;
    check_rar_archive_flags(
        list_archive.has_encrypted_headers(),
        list_archive.volume_info(),
    )?;

    let mut total_entries = 0usize;
    let mut members = Vec::new();
    while let Some(cursor) = list_archive.read_header().map_err(map_rar_error)? {
        check_cancel(cancel)?;
        total_entries += 1;
        if total_entries > MAX_ARCHIVE_ENTRIES {
            return Err(invalid("压缩包包含过多条目"));
        }
        let entry = cursor.entry();
        let name = validate_rar_entry(entry)?;
        if !entry.is_directory() {
            members.push(ArchiveMember {
                name,
                size: entry.unpacked_size,
                encrypted: false,
            });
        }
        list_archive = cursor.skip().map_err(map_rar_error)?;
    }
    validate_members_with_importer(&members)?;

    let mut process_archive = RarArchive::new(source)
        .open_for_processing()
        .map_err(map_rar_error)?;
    check_rar_archive_flags(
        process_archive.has_encrypted_headers(),
        process_archive.volume_info(),
    )?;

    let mut processed_entries = 0usize;
    while let Some(cursor) = process_archive.read_header().map_err(map_rar_error)? {
        check_cancel(cancel)?;
        processed_entries += 1;
        if processed_entries > MAX_ARCHIVE_ENTRIES {
            return Err(invalid("压缩包包含过多条目"));
        }
        let entry = cursor.entry();
        let name = validate_rar_entry(entry)?;
        let declared_size = entry.unpacked_size;
        if entry.is_directory() {
            process_archive = cursor.skip().map_err(map_rar_error)?;
            continue;
        }
        if declared_size > MAX_IMPORT_MEMBER_BYTES {
            return Err(invalid(format!("压缩包内单个文件过大：{name}")));
        }
        let (data, next_archive) = cursor.read().map_err(map_rar_error)?;
        if data.len() as u64 > MAX_IMPORT_MEMBER_BYTES {
            return Err(invalid(format!("压缩包内单个文件过大：{name}")));
        }
        let mut reader = data.as_slice();
        sink.write_entry(root, &name, declared_size, &mut reader, cancel)?;
        process_archive = next_archive;
    }
    Ok(())
}

fn check_cancel(cancel: &AtomicBool) -> io::Result<()> {
    if cancel.load(Ordering::Relaxed) {
        return Err(io::Error::new(io::ErrorKind::Interrupted, "导入已取消"));
    }
    Ok(())
}

fn validate_safe_file_name(name: &str) -> io::Result<()> {
    if !path_is_safe_relative(name) {
        return Err(invalid(format!("压缩包包含不安全路径：{name}")));
    }
    member_path(name)?;
    Ok(())
}

fn validate_safe_dir_name(name: &str) -> io::Result<()> {
    if name.starts_with(['/', '\\']) {
        return Err(invalid(format!("压缩包包含不安全路径：{name}")));
    }
    let trimmed = name.trim_end_matches(['/', '\\']);
    if trimmed.is_empty() || trimmed == "." {
        return Ok(());
    }
    validate_safe_file_name(trimmed)
}

fn validate_members_with_importer(members: &[ArchiveMember]) -> io::Result<()> {
    validate_archive_members(members).map_err(|err| invalid(err.message))
}

fn validate_7z_entry(entry: &ArchiveEntry) -> io::Result<()> {
    if entry.is_anti_item {
        return Err(invalid("压缩包包含不支持的删除标记条目"));
    }
    if is_7z_symlink_or_special(entry) {
        return Err(invalid("压缩包包含链接或越界路径"));
    }
    if entry.is_directory {
        validate_safe_dir_name(&entry.name)
    } else {
        validate_safe_file_name(&entry.name)
    }
}

fn is_7z_symlink_or_special(entry: &ArchiveEntry) -> bool {
    if !entry.has_windows_attributes {
        return false;
    }
    let attrs = entry.windows_attributes;
    if (attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
        return true;
    }
    if (attrs & FILE_ATTRIBUTE_UNIX_EXTENSION) != 0 {
        let mode = (attrs >> 16) & UNIX_FILE_TYPE_MASK;
        if mode != 0 && mode != UNIX_FILE_TYPE_REGULAR && mode != UNIX_FILE_TYPE_DIRECTORY {
            return true;
        }
    }
    false
}

fn check_rar_archive_flags(encrypted_headers: bool, volume_info: VolumeInfo) -> io::Result<()> {
    if encrypted_headers {
        return Err(invalid("暂不支持导入加密的 RAR 压缩包。"));
    }
    if !matches!(volume_info, VolumeInfo::None) {
        return Err(invalid("暂不支持导入分卷 RAR 压缩包。"));
    }
    Ok(())
}

fn validate_rar_entry(entry: &RarFileHeader) -> io::Result<String> {
    if entry.is_encrypted() {
        return Err(invalid("暂不支持导入加密的 RAR 压缩包。"));
    }
    if entry.is_split() {
        return Err(invalid("暂不支持导入分卷 RAR 压缩包。"));
    }
    if is_rar_symlink(entry) {
        return Err(invalid("压缩包包含链接或越界路径"));
    }
    let name = entry
        .filename
        .to_str()
        .ok_or_else(|| invalid("压缩包包含无效文件名编码"))?
        .to_owned();
    if entry.is_directory() {
        validate_safe_dir_name(&name)?;
        return Ok(name);
    }
    if !entry.is_file() {
        return Err(invalid("压缩包包含不支持的条目类型"));
    }
    validate_safe_file_name(&name)?;
    Ok(name)
}

fn is_rar_symlink(entry: &RarFileHeader) -> bool {
    // Reject Windows reparse points (0x0400) and Unix S_IFLNK (0o120000 -> 0xA000) without
    // false-positives on Windows FILE_ATTRIBUTE_NOT_CONTENT_INDEXED (0x2000) / OFFLINE (0x1000).
    (entry.file_attr & FILE_ATTRIBUTE_REPARSE_POINT) != 0
        || (entry.file_attr & 0xF000) == UNIX_FILE_TYPE_SYMLINK
}

fn map_7z_error(err: SevenzError) -> io::Error {
    match err {
        SevenzError::Io(io_err, _) => io_err,
        SevenzError::PasswordRequired | SevenzError::MaybeBadPassword(_) => {
            invalid("暂不支持导入加密压缩包。")
        }
        SevenzError::MaxMemLimited { .. } => invalid("压缩包解码所需内存超过导入限额"),
        SevenzError::EntryLimitExceeded { .. } | SevenzError::TotalSizeLimitExceeded { .. } => {
            invalid("压缩包超过导入限额")
        }
        other => invalid(format!("无法读取 7z 压缩包：{other}")),
    }
}

fn map_rar_error(err: UnrarError) -> io::Error {
    match err.code {
        RarErrorCode::MissingPassword | RarErrorCode::BadPassword => {
            invalid("暂不支持导入加密的 RAR 压缩包。")
        }
        RarErrorCode::NoMemory | RarErrorCode::SmallBuf => {
            invalid("压缩包解码所需内存超过导入限额")
        }
        _ => invalid(format!("无法读取 RAR 压缩包：{err}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::importer::MAX_IMPORT_UNPACKED_BYTES;
    use sevenz_rust2::{
        ArchiveWriter, EncoderMethod, compress_to_path_encrypted,
        encoder_options::AesEncoderOptions,
    };
    use std::fs::{self, OpenOptions};

    /// Test double matching `crate::packages::Budget::write` semantics without requiring
    /// `Budget`'s private fields to be public.
    struct TestBudget {
        files: usize,
        bytes: u64,
        max_files: usize,
        max_member: u64,
        max_package: u64,
    }

    impl Default for TestBudget {
        fn default() -> Self {
            Self {
                files: 0,
                bytes: 0,
                max_files: MAX_IMPORT_FILES,
                max_member: MAX_IMPORT_MEMBER_BYTES,
                max_package: MAX_IMPORT_UNPACKED_BYTES,
            }
        }
    }

    impl ArchiveSink for TestBudget {
        fn write_entry(
            &mut self,
            root: &Path,
            name: &str,
            size: u64,
            reader: &mut dyn Read,
            cancel: &AtomicBool,
        ) -> io::Result<()> {
            check_cancel(cancel)?;
            self.files += 1;
            if self.files > self.max_files
                || size > self.max_member
                || size > self.max_package.saturating_sub(self.bytes)
            {
                return Err(invalid("压缩包超过导入限额"));
            }
            let output = root.join(member_path(name)?);
            if let Some(parent) = output.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(output)?;
            let written = io::copy(&mut reader.take(size + 1), &mut file)?;
            if written != size {
                return Err(invalid("实际解压大小与目录记录不同"));
            }
            self.bytes += written;
            Ok(())
        }
    }

    fn write_7z_entries(path: &Path, entries: Vec<(ArchiveEntry, Option<&[u8]>)>) {
        let mut writer = ArchiveWriter::create(path).unwrap();
        writer.set_content_methods(vec![EncoderMethod::COPY.into()]);
        for (entry, data) in entries {
            writer.push_archive_entry(entry, data).unwrap();
        }
        writer.finish().unwrap();
    }

    fn crc32(data: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &byte in data {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        !crc
    }

    struct Rar4EntrySpec<'a> {
        name: &'a str,
        data: &'a [u8],
        declared_size: u32,
        flags: u16,
        host_os: u8,
        file_attr: u32,
        is_dir: bool,
    }

    impl<'a> Rar4EntrySpec<'a> {
        fn file(name: &'a str, data: &'a [u8]) -> Self {
            Self {
                name,
                data,
                declared_size: data.len() as u32,
                flags: 0x8000,
                host_os: 2,
                file_attr: 0x20,
                is_dir: false,
            }
        }

        fn dir(name: &'a str) -> Self {
            Self {
                name,
                data: &[],
                declared_size: 0,
                flags: 0x8000 | 0x00E0,
                host_os: 2,
                file_attr: 0x10,
                is_dir: true,
            }
        }
    }

    fn build_rar4_archive(main_flags: u16, entries: &[Rar4EntrySpec<'_>]) -> Vec<u8> {
        let mut out = Vec::new();
        // RAR4 signature marker block
        out.extend_from_slice(&[0x52, 0x61, 0x72, 0x21, 0x1A, 0x07, 0x00]);

        // MAIN_HEAD (0x73), 13 bytes
        let mut main_head = vec![0u8; 13];
        main_head[2] = 0x73;
        main_head[3..5].copy_from_slice(&main_flags.to_le_bytes());
        main_head[5..7].copy_from_slice(&13u16.to_le_bytes());
        let main_crc = (crc32(&main_head[2..]) & 0xFFFF) as u16;
        main_head[0..2].copy_from_slice(&main_crc.to_le_bytes());
        out.extend_from_slice(&main_head);

        for spec in entries {
            let name_bytes = spec.name.as_bytes();
            let head_size = (32 + name_bytes.len()) as u16;
            let mut flags = spec.flags | 0x8000;
            if spec.is_dir {
                flags |= 0x00E0;
            }
            let pack_size = spec.data.len() as u32;
            let file_crc = crc32(spec.data);

            let mut hdr = Vec::with_capacity(head_size as usize);
            hdr.extend_from_slice(&0u16.to_le_bytes()); // placeholder HEAD_CRC
            hdr.push(0x74); // FILE_HEAD
            hdr.extend_from_slice(&flags.to_le_bytes());
            hdr.extend_from_slice(&head_size.to_le_bytes());
            hdr.extend_from_slice(&pack_size.to_le_bytes());
            hdr.extend_from_slice(&spec.declared_size.to_le_bytes());
            hdr.push(spec.host_os);
            hdr.extend_from_slice(&file_crc.to_le_bytes());
            hdr.extend_from_slice(&0u32.to_le_bytes()); // FTIME
            hdr.push(29); // UNP_VER
            hdr.push(0x30); // METHOD = Store
            hdr.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            hdr.extend_from_slice(&spec.file_attr.to_le_bytes());
            hdr.extend_from_slice(name_bytes);
            let hdr_crc = (crc32(&hdr[2..]) & 0xFFFF) as u16;
            hdr[0..2].copy_from_slice(&hdr_crc.to_le_bytes());

            out.extend_from_slice(&hdr);
            out.extend_from_slice(spec.data);
        }

        // ENDARC_HEAD (0x7B), 7 bytes
        let mut end_head = [0x00, 0x00, 0x7B, 0x00, 0x40, 0x07, 0x00];
        let end_crc = (crc32(&end_head[2..]) & 0xFFFF) as u16;
        end_head[0..2].copy_from_slice(&end_crc.to_le_bytes());
        out.extend_from_slice(&end_head);
        out
    }

    #[test]
    fn extra_dispatch_matches_7z_and_rar_case_insensitively() {
        let dir = tempfile::tempdir().unwrap();
        let stage = tempfile::tempdir().unwrap();
        let cancel = AtomicBool::new(false);
        let mut budget = TestBudget::default();

        let zip_path = dir.path().join("theme.zip");
        fs::write(&zip_path, b"not-handled").unwrap();
        assert!(!unpack_extra_with_sink(&zip_path, stage.path(), &mut budget, &cancel).unwrap());

        let sevenz_path = dir.path().join("theme.7Z");
        write_7z_entries(
            &sevenz_path,
            vec![(ArchiveEntry::new_file("a.cur"), Some(b"curdata"))],
        );
        assert!(unpack_extra_with_sink(&sevenz_path, stage.path(), &mut budget, &cancel).unwrap());
        assert_eq!(fs::read(stage.path().join("a.cur")).unwrap(), b"curdata");

        let rar_path = dir.path().join("theme.RAR");
        fs::write(
            &rar_path,
            build_rar4_archive(0, &[Rar4EntrySpec::file("b.cur", b"rardata")]),
        )
        .unwrap();
        assert!(unpack_extra_with_sink(&rar_path, stage.path(), &mut budget, &cancel).unwrap());
        assert_eq!(fs::read(stage.path().join("b.cur")).unwrap(), b"rardata");
    }

    #[test]
    fn sevenz_extracts_valid_nested_and_empty_files() {
        let dir = tempfile::tempdir().unwrap();
        let stage = tempfile::tempdir().unwrap();
        let archive = dir.path().join("valid.7z");
        let cancel = AtomicBool::new(false);
        let mut budget = TestBudget::default();

        write_7z_entries(
            &archive,
            vec![
                (ArchiveEntry::new_directory("scheme"), None),
                (
                    ArchiveEntry::new_file("scheme/arrow.cur"),
                    Some(b"\x00\x00\x02\x00"),
                ),
                (ArchiveEntry::new_file("scheme/empty.txt"), Some(b"")),
            ],
        );

        unpack_7z_with_sink(&archive, stage.path(), &mut budget, &cancel).unwrap();
        assert_eq!(
            fs::read(stage.path().join("scheme/arrow.cur")).unwrap(),
            b"\x00\x00\x02\x00"
        );
        assert_eq!(
            fs::read(stage.path().join("scheme/empty.txt")).unwrap(),
            b""
        );
    }

    #[test]
    fn sevenz_rejects_traversal_and_unsafe_windows_paths() {
        let dir = tempfile::tempdir().unwrap();
        let cancel = AtomicBool::new(false);

        for unsafe_name in [
            "../escape.cur",
            "sub/../../escape.cur",
            "/rooted.cur",
            "\\rooted.cur",
            "C:drive.cur",
            "CON.cur",
            "sub/NUL.ani",
            "sub/COM1.cur",
            "bad:stream.cur",
            "trailing.",
            "trailing ",
        ] {
            let stage = tempfile::tempdir().unwrap();
            let archive = dir.path().join("unsafe.7z");
            let mut budget = TestBudget::default();
            write_7z_entries(
                &archive,
                vec![(ArchiveEntry::new_file(unsafe_name), Some(b"payload"))],
            );
            let err =
                unpack_7z_with_sink(&archive, stage.path(), &mut budget, &cancel).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::InvalidData, "{unsafe_name}");
            assert!(fs::read_dir(stage.path()).unwrap().next().is_none());
        }

        // Unsafe directory entries must also be rejected.
        let stage = tempfile::tempdir().unwrap();
        let archive = dir.path().join("unsafe_dir.7z");
        let mut budget = TestBudget::default();
        write_7z_entries(
            &archive,
            vec![(ArchiveEntry::new_directory("../outside/"), None)],
        );
        let err = unpack_7z_with_sink(&archive, stage.path(), &mut budget, &cancel).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn sevenz_rejects_symlinks_reparse_points_special_files_and_anti_items() {
        let dir = tempfile::tempdir().unwrap();
        let cancel = AtomicBool::new(false);

        let mut win_reparse = ArchiveEntry::new_file("link.cur");
        win_reparse.has_windows_attributes = true;
        win_reparse.windows_attributes = FILE_ATTRIBUTE_REPARSE_POINT;

        let mut unix_symlink = ArchiveEntry::new_file("sym.cur");
        unix_symlink.has_windows_attributes = true;
        unix_symlink.windows_attributes =
            FILE_ATTRIBUTE_UNIX_EXTENSION | (UNIX_FILE_TYPE_SYMLINK << 16);

        let mut unix_fifo = ArchiveEntry::new_file("pipe.cur");
        unix_fifo.has_windows_attributes = true;
        unix_fifo.windows_attributes = FILE_ATTRIBUTE_UNIX_EXTENSION | (0o010000 << 16);

        let mut anti = ArchiveEntry::new_file("deleted.cur");
        anti.is_anti_item = true;

        for bad_entry in [win_reparse, unix_symlink, unix_fifo, anti] {
            let stage = tempfile::tempdir().unwrap();
            let archive = dir.path().join("special.7z");
            let mut budget = TestBudget::default();
            let name = bad_entry.name.clone();
            let data = (!bad_entry.is_anti_item).then_some(b"/etc/passwd".as_slice());
            write_7z_entries(&archive, vec![(bad_entry, data)]);
            let err =
                unpack_7z_with_sink(&archive, stage.path(), &mut budget, &cancel).expect_err(&name);
            assert_eq!(err.kind(), io::ErrorKind::InvalidData);
            assert!(fs::read_dir(stage.path()).unwrap().next().is_none());
        }
    }

    #[test]
    fn sevenz_rejects_encrypted_archives_with_or_without_encrypted_headers() {
        let dir = tempfile::tempdir().unwrap();
        let cancel = AtomicBool::new(false);

        // 1. Encrypted headers + encrypted data via compress_to_path_encrypted
        let src_dir = dir.path().join("src");
        fs::create_dir_all(&src_dir).unwrap();
        fs::write(src_dir.join("secret.cur"), b"secret").unwrap();
        let enc_header_7z = dir.path().join("enc_header.7z");
        compress_to_path_encrypted(&src_dir, &enc_header_7z, Password::new("pw123")).unwrap();

        let stage1 = tempfile::tempdir().unwrap();
        let mut budget1 = TestBudget::default();
        let err1 =
            unpack_7z_with_sink(&enc_header_7z, stage1.path(), &mut budget1, &cancel).unwrap_err();
        assert_eq!(err1.kind(), io::ErrorKind::InvalidData);
        assert!(err1.to_string().contains("加密"));

        // 2. Plain header + AES-encrypted file data (triggers is_file_encrypted during pre-validation)
        let enc_data_7z = dir.path().join("enc_data.7z");
        let mut writer = ArchiveWriter::create(&enc_data_7z).unwrap();
        writer.set_encrypt_header(false);
        writer.set_content_methods(vec![
            AesEncoderOptions::new(Password::new("pw123")).into(),
            EncoderMethod::LZMA2.into(),
        ]);
        writer
            .push_archive_entry(ArchiveEntry::new_file("secret.cur"), Some(&b"secret"[..]))
            .unwrap();
        writer.finish().unwrap();

        let stage2 = tempfile::tempdir().unwrap();
        let mut budget2 = TestBudget::default();
        let err2 =
            unpack_7z_with_sink(&enc_data_7z, stage2.path(), &mut budget2, &cancel).unwrap_err();
        assert_eq!(err2.kind(), io::ErrorKind::InvalidData);
        assert!(err2.to_string().contains("加密"));
    }

    #[test]
    fn sevenz_enforces_file_count_member_total_quotas_and_cancel() {
        let dir = tempfile::tempdir().unwrap();
        let cancel = AtomicBool::new(false);

        // Exceeds MAX_IMPORT_FILES (3000) end-to-end.
        let too_many_path = dir.path().join("too_many.7z");
        let many_entries = (0..=MAX_IMPORT_FILES)
            .map(|i| (ArchiveEntry::new_file(&format!("f{i}.cur")), Some(&b""[..])))
            .collect();
        write_7z_entries(&too_many_path, many_entries);

        let stage = tempfile::tempdir().unwrap();
        let mut budget = TestBudget::default();
        let err =
            unpack_7z_with_sink(&too_many_path, stage.path(), &mut budget, &cancel).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);

        // Tight sink quotas (file count, per-member bytes, total bytes) + cancellation.
        let two_files = dir.path().join("two.7z");
        write_7z_entries(
            &two_files,
            vec![
                (ArchiveEntry::new_file("a.cur"), Some(&[1u8; 16][..])),
                (ArchiveEntry::new_file("b.cur"), Some(&[2u8; 16][..])),
            ],
        );

        let mut tiny_files = TestBudget {
            max_files: 1,
            ..Default::default()
        };
        assert!(
            unpack_7z_with_sink(
                &two_files,
                tempfile::tempdir().unwrap().path(),
                &mut tiny_files,
                &cancel
            )
            .is_err()
        );

        let mut tiny_member = TestBudget {
            max_member: 8,
            ..Default::default()
        };
        assert!(
            unpack_7z_with_sink(
                &two_files,
                tempfile::tempdir().unwrap().path(),
                &mut tiny_member,
                &cancel
            )
            .is_err()
        );

        let mut tiny_total = TestBudget {
            max_package: 24,
            ..Default::default()
        };
        assert!(
            unpack_7z_with_sink(
                &two_files,
                tempfile::tempdir().unwrap().path(),
                &mut tiny_total,
                &cancel
            )
            .is_err()
        );

        let cancelled = AtomicBool::new(true);
        let cancel_err = unpack_7z_with_sink(
            &two_files,
            tempfile::tempdir().unwrap().path(),
            &mut TestBudget::default(),
            &cancelled,
        )
        .unwrap_err();
        assert_eq!(cancel_err.kind(), io::ErrorKind::Interrupted);
    }

    #[test]
    fn rar_extracts_valid_entries_and_handles_windows_attributes() {
        let dir = tempfile::tempdir().unwrap();
        let stage = tempfile::tempdir().unwrap();
        let archive = dir.path().join("valid.rar");
        let cancel = AtomicBool::new(false);
        let mut budget = TestBudget::default();

        // Include Windows FILE_ATTRIBUTE_NOT_CONTENT_INDEXED (0x2000) | ARCHIVE (0x20)
        // to ensure normal Windows files are not mistaken for Unix symlinks.
        let mut normal_win = Rar4EntrySpec::file("pack\\arrow.cur", b"CUR!");
        normal_win.file_attr = 0x2020;

        let bytes = build_rar4_archive(
            0,
            &[
                Rar4EntrySpec::dir("pack"),
                normal_win,
                Rar4EntrySpec::file("pack/empty.txt", b""),
            ],
        );
        fs::write(&archive, bytes).unwrap();

        unpack_rar_with_sink(&archive, stage.path(), &mut budget, &cancel).unwrap();
        assert_eq!(
            fs::read(stage.path().join("pack/arrow.cur")).unwrap(),
            b"CUR!"
        );
        assert_eq!(fs::read(stage.path().join("pack/empty.txt")).unwrap(), b"");
    }

    #[test]
    fn rar_rejects_traversal_symlinks_encrypted_split_and_size_mismatch() {
        let dir = tempfile::tempdir().unwrap();
        let cancel = AtomicBool::new(false);

        // 1. Relative traversal and DOS device names survive the parser's
        // filename normalization and must be rejected at the staging boundary.
        for unsafe_name in ["../evil.cur", "CON.cur"] {
            let stage = tempfile::tempdir().unwrap();
            let archive = dir.path().join("traversal.rar");
            fs::write(
                &archive,
                build_rar4_archive(0, &[Rar4EntrySpec::file(unsafe_name, b"x")]),
            )
            .unwrap();
            let err =
                unpack_rar_with_sink(&archive, stage.path(), &mut TestBudget::default(), &cancel)
                    .expect_err(unsafe_name);
            assert_eq!(err.kind(), io::ErrorKind::InvalidData, "{unsafe_name}");
            assert!(fs::read_dir(stage.path()).unwrap().next().is_none());
        }

        // Libunrar can strip a drive or leading separator before returning
        // the filename. In that case only a normalized staging file is allowed.
        for original in ["C:evil.cur", "/abs.cur"] {
            let stage = tempfile::tempdir().unwrap();
            let archive = dir.path().join("qualified.rar");
            fs::write(
                &archive,
                build_rar4_archive(0, &[Rar4EntrySpec::file(original, b"x")]),
            )
            .unwrap();
            match unpack_rar_with_sink(&archive, stage.path(), &mut TestBudget::default(), &cancel)
            {
                Ok(()) => {
                    let files = fs::read_dir(stage.path())
                        .unwrap()
                        .collect::<Result<Vec<_>, _>>()
                        .unwrap();
                    assert_eq!(files.len(), 1);
                    assert!(member_path(files[0].file_name().to_str().unwrap()).is_ok());
                    assert_eq!(fs::read(files[0].path()).unwrap(), b"x");
                }
                Err(error) => {
                    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
                    assert!(fs::read_dir(stage.path()).unwrap().next().is_none());
                }
            }
        }

        // 2. Unix symlink (0xA1FF) and Windows reparse point (0x0420)
        for (host_os, attr) in [(3u8, 0xA1FFu32), (2u8, 0x0420u32)] {
            let stage = tempfile::tempdir().unwrap();
            let archive = dir.path().join("symlink.rar");
            let mut spec = Rar4EntrySpec::file("link.cur", b"/etc/passwd");
            spec.host_os = host_os;
            spec.file_attr = attr;
            fs::write(&archive, build_rar4_archive(0, &[spec])).unwrap();
            let err =
                unpack_rar_with_sink(&archive, stage.path(), &mut TestBudget::default(), &cancel)
                    .unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::InvalidData);
            assert!(fs::read_dir(stage.path()).unwrap().next().is_none());
        }

        // 3. Encrypted headers (MHD_PASSWORD = 0x0080) & encrypted file (LHD_PASSWORD = 0x04)
        let enc_hdr_rar = dir.path().join("enc_hdr.rar");
        fs::write(
            &enc_hdr_rar,
            build_rar4_archive(0x0080, &[Rar4EntrySpec::file("a.cur", b"x")]),
        )
        .unwrap();
        let err_hdr = unpack_rar_with_sink(
            &enc_hdr_rar,
            tempfile::tempdir().unwrap().path(),
            &mut TestBudget::default(),
            &cancel,
        )
        .unwrap_err();
        assert_eq!(err_hdr.kind(), io::ErrorKind::InvalidData);
        assert!(err_hdr.to_string().contains("加密"));

        let enc_file_rar = dir.path().join("enc_file.rar");
        let mut enc_spec = Rar4EntrySpec::file("a.cur", b"x");
        enc_spec.flags |= 0x0004;
        fs::write(&enc_file_rar, build_rar4_archive(0, &[enc_spec])).unwrap();
        let err_file = unpack_rar_with_sink(
            &enc_file_rar,
            tempfile::tempdir().unwrap().path(),
            &mut TestBudget::default(),
            &cancel,
        )
        .unwrap_err();
        assert_eq!(err_file.kind(), io::ErrorKind::InvalidData);
        assert!(err_file.to_string().contains("加密"));

        // 4. Split volume flags (LHD_SPLIT_BEFORE = 0x01 / LHD_SPLIT_AFTER = 0x02)
        let split_rar = dir.path().join("split.rar");
        let mut split_spec = Rar4EntrySpec::file("a.cur", b"x");
        split_spec.flags |= 0x0002;
        fs::write(&split_rar, build_rar4_archive(0, &[split_spec])).unwrap();
        let err_split = unpack_rar_with_sink(
            &split_rar,
            tempfile::tempdir().unwrap().path(),
            &mut TestBudget::default(),
            &cancel,
        )
        .unwrap_err();
        assert_eq!(err_split.kind(), io::ErrorKind::InvalidData);
        assert!(err_split.to_string().contains("分卷"));

        // 5. Spoofed unpacked_size (declared 16, actual payload 4)
        let mismatch_rar = dir.path().join("mismatch.rar");
        let mut mismatch_spec = Rar4EntrySpec::file("a.cur", b"1234");
        mismatch_spec.declared_size = 16;
        fs::write(&mismatch_rar, build_rar4_archive(0, &[mismatch_spec])).unwrap();
        let err_mismatch = unpack_rar_with_sink(
            &mismatch_rar,
            tempfile::tempdir().unwrap().path(),
            &mut TestBudget::default(),
            &cancel,
        )
        .unwrap_err();
        assert_eq!(err_mismatch.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn rar_enforces_quotas_cancel_and_corrupt_rejection() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("two.rar");
        fs::write(
            &archive,
            build_rar4_archive(
                0,
                &[
                    Rar4EntrySpec::file("a.cur", &[1u8; 16]),
                    Rar4EntrySpec::file("b.cur", &[2u8; 16]),
                ],
            ),
        )
        .unwrap();

        let cancel = AtomicBool::new(false);
        let mut tiny_member = TestBudget {
            max_member: 8,
            ..Default::default()
        };
        assert!(
            unpack_rar_with_sink(
                &archive,
                tempfile::tempdir().unwrap().path(),
                &mut tiny_member,
                &cancel
            )
            .is_err()
        );

        let mut tiny_total = TestBudget {
            max_package: 24,
            ..Default::default()
        };
        assert!(
            unpack_rar_with_sink(
                &archive,
                tempfile::tempdir().unwrap().path(),
                &mut tiny_total,
                &cancel
            )
            .is_err()
        );

        let cancelled = AtomicBool::new(true);
        let cancel_err = unpack_rar_with_sink(
            &archive,
            tempfile::tempdir().unwrap().path(),
            &mut TestBudget::default(),
            &cancelled,
        )
        .unwrap_err();
        assert_eq!(cancel_err.kind(), io::ErrorKind::Interrupted);

        let corrupt = dir.path().join("corrupt.rar");
        fs::write(&corrupt, b"not a rar archive").unwrap();
        let corrupt_err = unpack_rar_with_sink(
            &corrupt,
            tempfile::tempdir().unwrap().path(),
            &mut TestBudget::default(),
            &cancel,
        )
        .unwrap_err();
        assert_eq!(corrupt_err.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn sink_aborts_infinite_bomb_stream_at_declared_size_plus_one() {
        let stage = tempfile::tempdir().unwrap();
        let cancel = AtomicBool::new(false);
        let mut budget = TestBudget::default();
        let mut infinite_bomb = io::repeat(b'A');
        let err = budget
            .write_entry(stage.path(), "bomb.cur", 16, &mut infinite_bomb, &cancel)
            .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert!(err.to_string().contains("实际解压大小"));
    }
}
