from __future__ import annotations

import struct
from dataclasses import dataclass
from pathlib import Path


class CursorFormatError(ValueError):
    pass


@dataclass(frozen=True)
class CursorEntry:
    width: int
    height: int
    hotspot_x: int
    hotspot_y: int
    image_size: int
    image_offset: int

    @property
    def hotspot_ratio(self) -> tuple[float, float]:
        x = 0.0 if self.width <= 1 else self.hotspot_x / (self.width - 1)
        y = 0.0 if self.height <= 1 else self.hotspot_y / (self.height - 1)
        return x, y


@dataclass(frozen=True)
class AniMetadata:
    frames: tuple[bytes, ...]
    sequence: tuple[int, ...]
    rates: tuple[int, ...]
    default_rate: int
    declared_frames: int
    declared_steps: int


def is_ani_data(data: bytes) -> bool:
    return len(data) >= 12 and data[:4] == b"RIFF" and data[8:12] == b"ACON"


def is_cur_data(data: bytes) -> bool:
    return len(data) >= 6 and data[:4] == b"\x00\x00\x02\x00"


def is_ico_data(data: bytes) -> bool:
    return len(data) >= 6 and data[:4] == b"\x00\x00\x01\x00"


def _validate_icon_directory(data: bytes, expected_type: int) -> int:
    if len(data) < 6:
        raise CursorFormatError("图标文件头不完整")
    reserved, image_type, count = struct.unpack_from("<HHH", data, 0)
    if reserved != 0 or image_type != expected_type or count <= 0 or count > 256:
        raise CursorFormatError("图标文件头无效")
    table_end = 6 + count * 16
    if table_end > len(data):
        raise CursorFormatError("图标目录不完整")
    for index in range(count):
        offset = 6 + index * 16
        image_size, image_offset = struct.unpack_from("<II", data, offset + 8)
        if image_size <= 0 or image_offset < table_end or image_offset + image_size > len(data):
            raise CursorFormatError("图标图像数据不完整")
    return count


def parse_cur_entries(data: bytes) -> tuple[CursorEntry, ...]:
    if len(data) < 6:
        raise CursorFormatError("CUR 文件头不完整")
    reserved, image_type, count = struct.unpack_from("<HHH", data, 0)
    if reserved != 0 or image_type != 2 or count <= 0:
        raise CursorFormatError("CUR 文件头无效")
    _validate_icon_directory(data, 2)
    entries: list[CursorEntry] = []
    for index in range(count):
        offset = 6 + index * 16
        width = data[offset] or 256
        height = data[offset + 1] or 256
        hotspot_x, hotspot_y, image_size, image_offset = struct.unpack_from("<HHII", data, offset + 4)
        if hotspot_x >= width or hotspot_y >= height:
            raise CursorFormatError("CUR 热点坐标越界")
        entries.append(CursorEntry(width, height, hotspot_x, hotspot_y, image_size, image_offset))
    return tuple(entries)


def rewrite_cur_hotspot_bytes(data: bytes, hotspot_ratio: tuple[float, float]) -> bytes:
    entries = parse_cur_entries(data)
    ratio_x = max(0.0, min(1.0, float(hotspot_ratio[0])))
    ratio_y = max(0.0, min(1.0, float(hotspot_ratio[1])))
    rewritten = bytearray(data)
    for index, entry in enumerate(entries):
        hot_x = max(0, min(entry.width - 1, round(ratio_x * (entry.width - 1))))
        hot_y = max(0, min(entry.height - 1, round(ratio_y * (entry.height - 1))))
        struct.pack_into("<HH", rewritten, 6 + index * 16 + 4, hot_x, hot_y)
    return bytes(rewritten)


def _riff_end(data: bytes) -> int:
    if not is_ani_data(data):
        raise CursorFormatError("ANI 文件头无效")
    size = struct.unpack_from("<I", data, 4)[0]
    end = len(data) if size == len(data) else 8 + size
    if size < 4 or end > len(data):
        raise CursorFormatError("ANI 数据不完整")
    return end


def _chunks(data: bytes, start: int, end: int):
    offset = start
    while offset < end:
        if offset + 8 > end:
            raise CursorFormatError("ANI 块目录不完整")
        chunk_id = data[offset:offset + 4]
        size = struct.unpack_from("<I", data, offset + 4)[0]
        payload_start = offset + 8
        payload_end = payload_start + size
        padded_end = payload_end + (size & 1)
        if payload_end > end or padded_end > end:
            raise CursorFormatError("ANI 块数据越界")
        yield chunk_id, payload_start, payload_end
        offset = padded_end
    if offset != end:
        raise CursorFormatError("ANI 块对齐无效")


def parse_ani(data: bytes) -> AniMetadata:
    end = _riff_end(data)
    frames: list[bytes] = []
    sequence: tuple[int, ...] = ()
    rates: tuple[int, ...] = ()
    default_rate = 6
    declared_frames = 0
    declared_steps = 0
    header_seen = False
    for chunk_id, start, chunk_end in _chunks(data, 12, end):
        payload = data[start:chunk_end]
        if chunk_id == b"anih":
            if len(payload) < 36:
                raise CursorFormatError("ANI 动画头不完整")
            values = struct.unpack_from("<9I", payload, 0)
            if values[0] < 36:
                raise CursorFormatError("ANI 动画头无效")
            default_rate = max(1, values[7])
            declared_frames = values[1]
            declared_steps = values[2]
            if not values[8] & 0x1:
                raise CursorFormatError("ANI 非图标帧暂不支持")
            header_seen = True
        elif chunk_id == b"seq ":
            if len(payload) % 4:
                raise CursorFormatError("ANI seq 块长度无效")
            sequence = struct.unpack(f"<{len(payload) // 4}I", payload) if payload else ()
        elif chunk_id == b"rate":
            if len(payload) % 4:
                raise CursorFormatError("ANI rate 块长度无效")
            rates = struct.unpack(f"<{len(payload) // 4}I", payload) if payload else ()
        elif chunk_id == b"LIST" and len(payload) >= 4 and payload[:4] == b"fram":
            for child_id, child_start, child_end in _chunks(data, start + 4, chunk_end):
                if child_id == b"icon":
                    frame = data[child_start:child_end]
                    if is_cur_data(frame):
                        parse_cur_entries(frame)
                    elif is_ico_data(frame):
                        _validate_icon_directory(frame, 1)
                    else:
                        raise CursorFormatError("ANI 内含无效图标帧")
                    frames.append(frame)
    if not header_seen:
        raise CursorFormatError("ANI 缺少有效动画信息")
    if not frames:
        raise CursorFormatError("ANI 不含有效 CUR 帧")
    if declared_frames != len(frames):
        raise CursorFormatError(f"ANI 声明 {declared_frames} 帧，实际包含 {len(frames)} 帧")
    if declared_steps <= 0:
        raise CursorFormatError("ANI 播放步数无效")
    if sequence and len(sequence) != declared_steps:
        raise CursorFormatError("ANI seq 数量与播放步数不一致")
    if not sequence and declared_steps != len(frames):
        raise CursorFormatError("ANI 未提供 seq，播放步数必须等于帧数")
    if rates and len(rates) != declared_steps:
        raise CursorFormatError("ANI rate 数量与播放步数不一致")
    if sequence and any(index >= len(frames) for index in sequence):
        raise CursorFormatError("ANI seq 引用了不存在的帧")
    return AniMetadata(tuple(frames), tuple(sequence), tuple(rates), default_rate, declared_frames, declared_steps)


def rewrite_ani_hotspot_bytes(data: bytes, hotspot_ratio: tuple[float, float]) -> bytes:
    parse_ani(data)
    rewritten = bytearray(data)
    end = _riff_end(data)
    for chunk_id, start, chunk_end in _chunks(data, 12, end):
        if chunk_id != b"LIST" or chunk_end - start < 4 or data[start:start + 4] != b"fram":
            continue
        for child_id, child_start, child_end in _chunks(data, start + 4, chunk_end):
            if child_id != b"icon":
                continue
            if not is_cur_data(data[child_start:child_end]):
                raise CursorFormatError("此 ANI 使用 ICO 帧，可以导入和应用，但暂不支持修改热点")
            frame = rewrite_cur_hotspot_bytes(data[child_start:child_end], hotspot_ratio)
            rewritten[child_start:child_end] = frame
    return bytes(rewritten)


def native_hotspot_ratio(data: bytes) -> tuple[float, float] | None:
    if is_ani_data(data):
        metadata = parse_ani(data)
        if not is_cur_data(metadata.frames[0]):
            return None
        return parse_cur_entries(metadata.frames[0])[0].hotspot_ratio
    if is_cur_data(data):
        return parse_cur_entries(data)[0].hotspot_ratio
    return None


def path_hotspot_ratio(path: Path) -> tuple[float, float] | None:
    return native_hotspot_ratio(Path(path).read_bytes())
