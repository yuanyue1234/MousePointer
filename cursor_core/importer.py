from __future__ import annotations

import shutil
import struct
import subprocess
import zipfile
from pathlib import Path
from typing import Callable


MAX_IMPORT_FILES = 3000
MAX_IMPORT_UNPACKED_BYTES = 512 * 1024 * 1024
MAX_IMPORT_MEMBER_BYTES = 128 * 1024 * 1024

CURSOR_RESOURCE_EXTS = {".cur", ".ani"}
IMAGE_RESOURCE_EXTS = {".png", ".jpg", ".jpeg", ".bmp", ".gif", ".webp", ".ico"}
EXTRA_RESOURCE_EXTS = CURSOR_RESOURCE_EXTS | IMAGE_RESOURCE_EXTS
ARCHIVE_RESOURCE_EXTS = {".zip", ".rar", ".7z", ".exe"}
DOCUMENT_RESOURCE_EXTS = {
    ".pdf", ".doc", ".docx", ".xls", ".xlsx", ".ppt", ".pptx", ".rtf",
    ".txt", ".md", ".html", ".htm", ".url", ".lnk",
}
IMAGE_RESOURCE_MAX_BYTES = 1 * 1024 * 1024
CURSOR_RESOURCE_MAX_BYTES = 8 * 1024 * 1024


def path_is_safe_relative(name: str) -> bool:
    normalized = str(name).replace("\\", "/").strip()
    if not normalized:
        return False
    candidate = Path(normalized)
    if candidate.is_absolute() or candidate.drive:
        return False
    return ".." not in candidate.parts


def validate_archive_members(members: list[tuple[str, int, bool]]) -> None:
    files = [(name, size, encrypted) for name, size, encrypted in members if name and not str(name).endswith(("/", "\\"))]
    if len(files) > MAX_IMPORT_FILES:
        raise RuntimeError(f"压缩包文件过多（{len(files)} 个），为避免无响应已停止导入。")
    total = 0
    for name, size, encrypted in files:
        if encrypted:
            raise RuntimeError("暂不支持导入加密压缩包。")
        if not path_is_safe_relative(str(name)):
            raise RuntimeError(f"压缩包包含不安全路径：{name}")
        size = max(0, int(size or 0))
        if size > MAX_IMPORT_MEMBER_BYTES:
            raise RuntimeError(f"压缩包内单个文件过大：{name}")
        total += size
    if total > MAX_IMPORT_UNPACKED_BYTES:
        raise RuntimeError(f"压缩包解压后体积过大（约 {total // (1024 * 1024)}MB），为避免无响应已停止导入。")


def safe_extract_zip(zip_path: Path, target: Path, *, cancel_event=None, progress=None, enforce_import_limits: bool = True) -> None:
    with zipfile.ZipFile(zip_path) as archive:
        infos = [info for info in archive.infolist() if not info.is_dir()]
        members = [(info.filename, int(info.file_size), bool(info.flag_bits & 0x1)) for info in infos]
        if enforce_import_limits:
            validate_archive_members(members)
        else:
            for name, _size, encrypted in members:
                if encrypted:
                    raise RuntimeError("运行时 bundle 不应加密。")
                if not path_is_safe_relative(str(name)):
                    raise RuntimeError(f"运行时 bundle 包含不安全路径：{name}")
        total = max(1, len(infos))
        target.mkdir(parents=True, exist_ok=True)
        for index, info in enumerate(infos, start=1):
            if cancel_event is not None and cancel_event.is_set():
                raise RuntimeError("导入已取消。")
            if progress:
                progress(f"正在解压：{Path(info.filename).name}", index - 1, total)
            destination = target / Path(info.filename)
            destination.parent.mkdir(parents=True, exist_ok=True)
            with archive.open(info) as source, destination.open("wb") as output:
                shutil.copyfileobj(source, output, 1024 * 1024)
        if progress:
            progress("解压完成", total, total)


def run_archive_tool(command: list[str]) -> subprocess.CompletedProcess:
    creationflags = subprocess.CREATE_NO_WINDOW if hasattr(subprocess, "CREATE_NO_WINDOW") else 0
    return subprocess.run(command, text=True, capture_output=True, check=False, creationflags=creationflags)


def extract_rar_with_7zip(source: Path, target: Path, executable: Path) -> None:
    result = run_archive_tool([str(executable), "x", "-y", f"-o{target}", str(source)])
    if result.returncode != 0:
        detail = (result.stderr or result.stdout or "").strip() or f"7-Zip exit code {result.returncode}"
        raise RuntimeError(detail)


def extract_rar_with_winrar(source: Path, target: Path, executable: Path) -> None:
    result = run_archive_tool([str(executable), "x", "-ibck", "-inul", "-y", str(source), f"{target}\\"])
    if result.returncode != 0:
        detail = (result.stderr or result.stdout or "").strip() or f"WinRAR exit code {result.returncode}"
        raise RuntimeError(detail)


def classify_rar_error(messages: list[str]) -> str:
    joined = " | ".join(message for message in messages if message).lower()
    if any(flag in joined for flag in ("password", "encrypted", "crypt", "加密", "密码")):
        return "暂不支持导入加密的 RAR 压缩包。"
    if any(flag in joined for flag in ("not found", "cannot execute", "no such file", "unrar", "7-zip", "winrar")):
        return "无法导入 RAR：缺少可用的解压运行时，请安装 WinRAR/7-Zip 或在打包时附带 runtime/7zip。"
    if joined:
        return f"无法导入 RAR：{messages[0]}"
    return "无法导入 RAR：没有可用的解压方式。"


def scan_7z_archive(source: Path) -> list[tuple[str, int, bool]]:
    import py7zr

    with py7zr.SevenZipFile(source, mode="r") as archive:
        rows = []
        for item in archive.list():
            rows.append((
                str(getattr(item, "filename", "")),
                int(getattr(item, "uncompressed", 0) or 0),
                bool(getattr(item, "encrypted", False)),
            ))
        return rows


def scan_archive_with_7zip(source: Path, executable: Path) -> list[tuple[str, int, bool]]:
    result = run_archive_tool([str(executable), "l", "-slt", str(source)])
    if result.returncode != 0:
        detail = (result.stderr or result.stdout or "").strip() or f"7-Zip exit code {result.returncode}"
        raise RuntimeError(detail)
    rows: list[tuple[str, int, bool]] = []
    current: dict[str, str] = {}
    for line in (result.stdout or "").splitlines():
        if not line.strip():
            if current.get("Path"):
                rows.append((
                    current.get("Path", ""),
                    int(current.get("Size", "0") or 0),
                    current.get("Encrypted", "-").strip() == "+",
                ))
            current = {}
            continue
        if " = " in line:
            key, value = line.split(" = ", 1)
            current[key] = value
    if current.get("Path"):
        rows.append((
            current.get("Path", ""),
            int(current.get("Size", "0") or 0),
            current.get("Encrypted", "-").strip() == "+",
        ))
    source_names = {str(source).replace("\\", "/").lower(), source.name.lower()}
    return [row for row in rows if row[0].replace("\\", "/").lower() not in source_names]


def resource_filter_reason(path: Path) -> str:
    suffix = path.suffix.lower()
    if not path.is_file():
        return "不是文件"
    if suffix in DOCUMENT_RESOURCE_EXTS:
        return "文档或链接文件已排除"
    if suffix not in EXTRA_RESOURCE_EXTS:
        return "不支持的资源格式"
    try:
        size = path.stat().st_size
    except OSError as exc:
        return f"无法读取大小：{exc}"
    if suffix in IMAGE_RESOURCE_EXTS and size > IMAGE_RESOURCE_MAX_BYTES:
        return "图片/GIF/ICO 超过 1MB"
    if suffix in CURSOR_RESOURCE_EXTS and size > CURSOR_RESOURCE_MAX_BYTES:
        return "鼠标指针文件超过 8MB"
    return ""


def _cur_content_reason(data: bytes) -> str:
    if len(data) < 6:
        return "CUR 文件头不完整"
    reserved, image_type, count = struct.unpack_from("<HHH", data, 0)
    table_end = 6 + count * 16
    if reserved != 0 or image_type != 2 or count <= 0 or table_end > len(data):
        return "CUR 目录无效"
    for index in range(count):
        offset = 6 + index * 16
        image_size, image_offset = struct.unpack_from("<II", data, offset + 8)
        if image_size <= 0 or image_offset < table_end or image_offset + image_size > len(data):
            return "CUR 图像数据不完整"
    return ""


def _ani_content_reason(data: bytes) -> str:
    if len(data) < 12 or data[:4] != b"RIFF" or data[8:12] != b"ACON":
        return "ANI 文件头无效"
    riff_size = struct.unpack_from("<I", data, 4)[0]
    # Some cursor packs store the full file length instead of the RIFF payload
    # length. Windows accepts them, so preserve that exact form.
    riff_end = len(data) if riff_size == len(data) else 8 + riff_size
    if riff_size < 4 or riff_end > len(data):
        return "ANI 数据不完整"
    offset = 12
    has_animation_header = False
    while offset < riff_end:
        if offset + 8 > riff_end:
            return "ANI 块目录不完整"
        chunk_id = data[offset:offset + 4]
        chunk_size = struct.unpack_from("<I", data, offset + 4)[0]
        chunk_end = offset + 8 + chunk_size
        if chunk_end > riff_end:
            return "ANI 块数据越界"
        has_animation_header = has_animation_header or chunk_id == b"anih"
        offset = chunk_end + (chunk_size & 1)
    if offset != riff_end or not has_animation_header:
        return "ANI 缺少有效动画信息"
    return ""


def replacement_resource_content_reason(path: Path) -> str:
    """Validate resource bytes before an editor replacement mutates its state."""
    suffix = path.suffix.lower()
    try:
        if suffix in CURSOR_RESOURCE_EXTS:
            data = path.read_bytes()
            if len(data) >= 12 and data[:4] == b"RIFF" and data[8:12] == b"ACON":
                return _ani_content_reason(data)
            if len(data) >= 6 and data[:4] == b"\x00\x00\x02\x00":
                return _cur_content_reason(data)
            return f"{suffix[1:].upper()} 文件头无效"
        if suffix in IMAGE_RESOURCE_EXTS:
            from PIL import Image

            with Image.open(path) as image:
                image.verify()
            return ""
    except Exception as exc:
        return f"文件内容无法读取：{exc}"
    return "不支持的资源格式"


def extract_import_package(
    source: Path,
    *,
    work_root: Path,
    sanitize_name: Callable[[str], str],
    find_bundled_7zip: Callable[[], Path | None],
    find_winrar: Callable[[], Path | None],
    extract_pyinstaller_assets: Callable[[Path, Path], bool],
    is_frozen: bool,
    cancel_event=None,
    progress=None,
) -> Path:
    if source.is_dir():
        return source
    target = work_root / "imports" / sanitize_name(source.stem)
    if target.exists():
        shutil.rmtree(target)
    target.mkdir(parents=True, exist_ok=True)
    suffix = source.suffix.lower()
    if suffix == ".zip":
        safe_extract_zip(source, target, cancel_event=cancel_event, progress=progress)
        return target
    if suffix == ".7z":
        import py7zr

        validate_archive_members(scan_7z_archive(source))
        if cancel_event is not None and cancel_event.is_set():
            raise RuntimeError("导入已取消。")
        if progress:
            progress("正在解压 7z 压缩包", 0, 0)
        with py7zr.SevenZipFile(source, mode="r") as archive:
            archive.extractall(target)
        return target
    if suffix == ".rar":
        errors: list[str] = []
        bundled_7zip = find_bundled_7zip()
        if bundled_7zip:
            try:
                validate_archive_members(scan_archive_with_7zip(source, bundled_7zip))
                if cancel_event is not None and cancel_event.is_set():
                    raise RuntimeError("导入已取消。")
                if progress:
                    progress("正在解压 RAR 压缩包", 0, 0)
                extract_rar_with_7zip(source, target, bundled_7zip)
                return target
            except Exception as exc:
                errors.append(f"7-Zip: {exc}")
        if is_frozen:
            raise RuntimeError(classify_rar_error(errors))
        winrar = find_winrar()
        if winrar:
            try:
                extract_rar_with_winrar(source, target, winrar)
                return target
            except Exception as exc:
                errors.append(f"WinRAR: {exc}")
        try:
            import rarfile

            with rarfile.RarFile(source) as archive:
                archive.extractall(target)
            return target
        except Exception as exc:
            errors.append(f"rarfile: {exc}")
        raise RuntimeError(classify_rar_error(errors))
    if suffix == ".exe":
        if progress:
            progress("正在识别 EXE 资源", 0, 0)
        if extract_pyinstaller_assets(source, target):
            return target
    result = run_archive_tool(["tar", "-xf", str(source), "-C", str(target)])
    if result.returncode == 0:
        return target
    raise RuntimeError(f"无法解压 {source.name}。该文件可能不是可读取的压缩包，或 EXE 不是自解压格式。")
