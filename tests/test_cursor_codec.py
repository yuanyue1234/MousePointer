from __future__ import annotations

import struct
import unittest

from cursor_core.cursor_codec import (
    CursorFormatError,
    native_hotspot_ratio,
    parse_ani,
    parse_cur_entries,
    rewrite_ani_hotspot_bytes,
    rewrite_cur_hotspot_bytes,
)


def cur(entries: list[tuple[int, int, int, int]]) -> bytes:
    table = bytearray(struct.pack("<HHH", 0, 2, len(entries)))
    payload = bytearray()
    offset = 6 + 16 * len(entries)
    for width, height, hot_x, hot_y in entries:
        image = b"PNG" + bytes([width & 0xFF, height & 0xFF])
        table.extend(struct.pack(
            "<BBBBHHII",
            width if width < 256 else 0,
            height if height < 256 else 0,
            0,
            0,
            hot_x,
            hot_y,
            len(image),
            offset,
        ))
        payload.extend(image)
        offset += len(image)
    return bytes(table + payload)


def chunk(kind: bytes, payload: bytes) -> bytes:
    return kind + struct.pack("<I", len(payload)) + payload + (b"\0" if len(payload) & 1 else b"")


def ani(frames: list[bytes]) -> bytes:
    header = struct.pack("<9I", 36, len(frames), 3, 0, 0, 0, 0, 7, 1)
    sequence = (min(1, len(frames) - 1), 0, min(1, len(frames) - 1))
    fram = b"fram" + b"".join(chunk(b"icon", frame) for frame in frames) + chunk(b"JUNK", b"keep-me")
    payload = b"ACON" + chunk(b"anih", header) + chunk(b"LIST", fram) + chunk(b"seq ", struct.pack("<3I", *sequence)) + chunk(b"rate", struct.pack("<3I", 4, 5, 6)) + chunk(b"AUTH", b"author")
    return b"RIFF" + struct.pack("<I", len(payload)) + payload


class CursorCodecTests(unittest.TestCase):
    def test_cur_rewrite_updates_every_resolution_with_normalized_ratio(self) -> None:
        source = cur([(32, 32, 0, 0), (64, 48, 3, 4)])

        rewritten = rewrite_cur_hotspot_bytes(source, (0.5, 1.0))
        entries = parse_cur_entries(rewritten)

        self.assertEqual([(entry.hotspot_x, entry.hotspot_y) for entry in entries], [(16, 31), (32, 47)])
        self.assertEqual(source[38:], rewritten[38:])

    def test_ani_rewrite_preserves_structure_sequence_rates_and_unknown_chunks(self) -> None:
        source = ani([cur([(32, 32, 1, 2)]), cur([(64, 64, 3, 4)])])

        rewritten = rewrite_ani_hotspot_bytes(source, (1.0, 0.5))
        metadata = parse_ani(rewritten)

        self.assertEqual(metadata.sequence, (1, 0, 1))
        self.assertEqual(metadata.rates, (4, 5, 6))
        self.assertEqual(metadata.default_rate, 7)
        self.assertEqual(
            [(parse_cur_entries(frame)[0].hotspot_x, parse_cur_entries(frame)[0].hotspot_y) for frame in metadata.frames],
            [(31, 16), (63, 32)],
        )
        self.assertIn(b"keep-me", rewritten)
        self.assertIn(b"author", rewritten)
        self.assertEqual(len(source), len(rewritten))

    def test_native_hotspot_reads_first_ani_frame(self) -> None:
        source = ani([cur([(32, 16, 7, 5)])])
        x, y = native_hotspot_ratio(source)
        self.assertAlmostEqual(x, 7 / 31)
        self.assertAlmostEqual(y, 5 / 15)

    def test_ani_keeps_ico_frames_usable_but_rejects_hotspot_rewrite(self) -> None:
        ico = bytearray(cur([(32, 32, 0, 0)]))
        struct.pack_into("<H", ico, 2, 1)
        source = ani([bytes(ico)])
        self.assertEqual(len(parse_ani(source).frames), 1)
        self.assertIsNone(native_hotspot_ratio(source))
        with self.assertRaises(CursorFormatError):
            rewrite_ani_hotspot_bytes(source, (0.5, 0.5))

    def test_ani_rejects_declared_frame_count_mismatch(self) -> None:
        source = bytearray(ani([cur([(32, 32, 0, 0)])]))
        header_offset = source.index(b"anih") + 8
        struct.pack_into("<I", source, header_offset + 4, 2)
        with self.assertRaises(CursorFormatError):
            parse_ani(bytes(source))


if __name__ == "__main__":
    unittest.main()
