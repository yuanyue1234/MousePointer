use crate::importer::{
    MAX_IMPORT_FILES as MAX_FILES, MAX_IMPORT_MEMBER_BYTES as MAX_MEMBER,
    MAX_IMPORT_UNPACKED_BYTES as MAX_PACKAGE,
};
use flate2::read::ZlibDecoder;
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Cursor, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};
use tempfile::TempDir;
use zip::ZipArchive;

pub(crate) const PACKAGE_FOOTER: &[u8; 8] = b"MPRSTZIP";

pub fn contains_embedded_package(source: &Path) -> io::Result<bool> {
    let mut input = File::open(source)?;
    Ok(embedded_range(&mut input)?.is_some())
}

pub fn unpack(source: &Path, cancel: &AtomicBool) -> io::Result<TempDir> {
    let stage = tempfile::tempdir()?;
    let mut budget = Budget { files: 0, bytes: 0 };
    let extension = source
        .extension()
        .and_then(|suffix| suffix.to_str())
        .unwrap_or_default();
    if extension.eq_ignore_ascii_case("exe") {
        let mut input = File::open(source)?;
        if let Some((offset, size)) = embedded_range(&mut input)? {
            input.seek(SeekFrom::Start(offset))?;
            let mut zip = Vec::new();
            input.take(size).read_to_end(&mut zip)?;
            if zip.len() as u64 != size {
                return Err(invalid("内置方案包不完整"));
            }
            unpack_zip(Cursor::new(zip), stage.path(), &mut budget, cancel)?;
            return Ok(stage);
        }
    }
    if crate::extra_archives::unpack_extra(source, stage.path(), &mut budget, cancel)? {
        return Ok(stage);
    }
    if extension.eq_ignore_ascii_case("exe")
        && unpack_pyinstaller(source, stage.path(), &mut budget, cancel)?
    {
        return Ok(stage);
    }
    unpack_zip(File::open(source)?, stage.path(), &mut budget, cancel)?;
    Ok(stage)
}

fn embedded_range(input: &mut File) -> io::Result<Option<(u64, u64)>> {
    let end = input.metadata()?.len();
    let Some(footer) = end.checked_sub(16) else {
        return Ok(None);
    };
    input.seek(SeekFrom::Start(footer))?;
    let mut bytes = [0; 16];
    input.read_exact(&mut bytes)?;
    if &bytes[8..] != PACKAGE_FOOTER {
        return Ok(None);
    }
    let size = u64::from_le_bytes(bytes[..8].try_into().expect("fixed footer"));
    if size == 0 || size > MAX_PACKAGE || size >= footer {
        return Err(invalid("内置方案包长度无效"));
    }
    Ok(Some((footer - size, size)))
}

pub(crate) struct Budget {
    files: usize,
    bytes: u64,
}

impl Budget {
    pub(crate) fn write(
        &mut self,
        root: &Path,
        name: &str,
        size: u64,
        reader: impl Read,
        cancel: &AtomicBool,
    ) -> io::Result<()> {
        if cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "导入已取消"));
        }
        self.files += 1;
        if self.files > MAX_FILES || size > MAX_MEMBER || size > MAX_PACKAGE - self.bytes {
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

pub(crate) fn member_path(name: &str) -> io::Result<PathBuf> {
    let mut path = PathBuf::new();
    for part in name.split(['/', '\\']) {
        if part == "." {
            continue;
        }
        let stem = part
            .split('.')
            .next()
            .unwrap_or_default()
            .to_ascii_uppercase();
        let reserved = matches!(stem.as_str(), "CON" | "PRN" | "NUL" | "AUX")
            || ["COM", "LPT"].iter().any(|prefix| {
                stem.strip_prefix(prefix)
                    .is_some_and(|tail| tail.chars().count() == 1 && "123456789¹²³".contains(tail))
            });
        if part.is_empty()
            || part == ".."
            || part.ends_with([' ', '.'])
            || reserved
            || part
                .chars()
                .any(|ch| ch.is_control() || "<>:\"|?*".contains(ch))
        {
            return Err(invalid(format!("压缩包包含不安全路径：{name}")));
        }
        path.push(part);
    }
    if path.as_os_str().is_empty() {
        return Err(invalid("压缩包中存在空路径"));
    }
    Ok(path)
}

fn unpack_zip(
    source: impl Read + Seek,
    root: &Path,
    budget: &mut Budget,
    cancel: &AtomicBool,
) -> io::Result<()> {
    let mut zip = ZipArchive::new(source).map_err(io::Error::other)?;
    if zip.len() > MAX_FILES * 2 {
        return Err(invalid("压缩包包含过多条目"));
    }
    for index in 0..zip.len() {
        let entry = zip.by_index(index).map_err(io::Error::other)?;
        if entry.is_dir() {
            continue;
        }
        if entry.is_symlink() || entry.enclosed_name().is_none() {
            return Err(invalid("压缩包包含链接或越界路径"));
        }
        let name = entry.name().map_err(io::Error::other)?.into_owned();
        budget.write(root, &name, entry.size(), entry, cancel)?;
    }
    Ok(())
}

fn unpack_pyinstaller(
    source: &Path,
    root: &Path,
    budget: &mut Budget,
    cancel: &AtomicBool,
) -> io::Result<bool> {
    const MAGIC: &[u8; 8] = b"MEI\x0c\x0b\x0a\x0b\x0e";
    const COOKIE: usize = 88;
    const ENTRY: usize = 18;
    let mut bytes = Vec::new();
    File::open(source)?
        .take(MAX_PACKAGE + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_PACKAGE {
        return Err(invalid("EXE 资源包超过导入限额"));
    }
    let Some(cookie_start) = bytes
        .windows(MAGIC.len())
        .rposition(|window| window == MAGIC)
    else {
        return Ok(false);
    };
    let cookie = bytes
        .get(cookie_start..cookie_start + COOKIE)
        .ok_or_else(|| invalid("EXE 资源包头不完整"))?;
    let archive_start = (cookie_start + COOKIE)
        .checked_sub(be_u32(cookie, 8))
        .ok_or_else(|| invalid("EXE 资源包偏移无效"))?;
    let archive = bytes
        .get(archive_start..cookie_start)
        .ok_or_else(|| invalid("EXE 资源包偏移无效"))?;
    let toc_start = be_u32(cookie, 12);
    let toc_length = be_u32(cookie, 16);
    let mut toc = archive
        .get(toc_start..toc_start.saturating_add(toc_length))
        .ok_or_else(|| invalid("EXE 目录越界"))?;
    while !toc.is_empty() {
        if toc.len() < ENTRY {
            return Err(invalid("EXE 目录条目不完整"));
        }
        let entry_len = be_u32(toc, 0);
        if entry_len < ENTRY || entry_len > toc.len() {
            return Err(invalid("EXE 目录条目长度无效"));
        }
        let name = String::from_utf8_lossy(&toc[ENTRY..entry_len]);
        let name = name.trim_end_matches('\0').replace('\\', "/");
        let ext = Path::new(&name)
            .extension()
            .and_then(|value| value.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if name.starts_with("assets/") && matches!(ext.as_str(), "cur" | "ani" | "png" | "ico") {
            let start = be_u32(toc, 4);
            let length = be_u32(toc, 8);
            let data = archive
                .get(start..start.saturating_add(length))
                .ok_or_else(|| invalid("EXE 资源数据越界"))?;
            let size = be_u32(toc, 12) as u64;
            match toc[16] {
                0 => budget.write(root, &name, size, data, cancel)?,
                1 => budget.write(root, &name, size, ZlibDecoder::new(data), cancel)?,
                _ => return Err(invalid("EXE 资源压缩类型无效")),
            }
        }
        toc = &toc[entry_len..];
    }
    Ok(budget.files != 0)
}

fn be_u32(bytes: &[u8], offset: usize) -> usize {
    u32::from_be_bytes(
        bytes[offset..offset + 4]
            .try_into()
            .expect("field within validated header"),
    ) as usize
}

pub(crate) fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn windows_member_path_cannot_escape_staging(simple in "[a-zA-Z0-9]{1,20}") {
            for unsafe_path in [
                format!("../{simple}"), format!("{simple}\\..\\out"), format!("C:{simple}"),
                format!("{simple}:stream"), format!("/outside/{simple}"), format!("NUL.{simple}"),
            ] {
                prop_assert!(member_path(&unsafe_path).is_err(), "{unsafe_path}");
            }
            let valid_path = format!("assets/{simple}.cur");
            prop_assert!(member_path(&valid_path).is_ok());
        }
    }

    #[test]
    fn pyinstaller_cookie_cannot_point_past_the_archive() {
        let fixture = tempfile::NamedTempFile::new().unwrap();
        let mut bytes = b"MEI\x0c\x0b\x0a\x0b\x0e".to_vec();
        bytes.extend_from_slice(&1u32.to_be_bytes());
        bytes.resize(88, 0);
        fs::write(fixture.path(), bytes).unwrap();
        let stage = tempfile::tempdir().unwrap();
        let mut budget = Budget { files: 0, bytes: 0 };
        assert!(
            unpack_pyinstaller(
                fixture.path(),
                stage.path(),
                &mut budget,
                &AtomicBool::new(false)
            )
            .is_err()
        );
    }
}
