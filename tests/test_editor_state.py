from __future__ import annotations

import tempfile
import unittest
from pathlib import Path

from cursor_core.editor_state import append_unique_resource, replace_role, same_resource, unassign_role
from cursor_core.importer import replacement_resource_content_reason


class EditorStateTests(unittest.TestCase):
    def test_replacement_content_validation_rejects_corrupt_cursor_files(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            broken_cur = root / "broken.cur"
            broken_ani = root / "broken.ani"
            broken_cur.write_bytes(b"not a cursor")
            broken_ani.write_bytes(b"RIFF\x04\x00\x00\x00ACON")

            self.assertIn("CUR", replacement_resource_content_reason(broken_cur))
            self.assertIn("ANI", replacement_resource_content_reason(broken_ani))

    def test_replace_moves_old_resource_to_pool_and_removes_incoming(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            old = root / "old.cur"
            incoming = root / "incoming.cur"
            other = root / "other.cur"
            old.write_bytes(b"old")
            incoming.write_bytes(b"incoming")
            other.write_bytes(b"other")

            result = replace_role(
                {"Arrow": old},
                [incoming, other],
                {"Arrow": (0.25, 0.75), "Wait": (0.5, 0.5)},
                "Arrow",
                incoming,
            )

            self.assertTrue(result.changed)
            self.assertEqual(result.selected["Arrow"], incoming)
            self.assertEqual(result.extras, (other, old))
            self.assertNotIn("Arrow", result.hotspots)
            self.assertEqual(result.hotspots["Wait"], (0.5, 0.5))

    def test_same_resource_is_noop_and_keeps_hotspot(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            cursor = Path(tmp) / "arrow.cur"
            cursor.write_bytes(b"cursor")
            selected = {"Arrow": cursor}
            hotspots = {"Arrow": (0.2, 0.3)}

            result = replace_role(selected, [], hotspots, "Arrow", cursor)

            self.assertFalse(result.changed)
            self.assertEqual(result.selected, selected)
            self.assertEqual(result.hotspots, hotspots)
            self.assertEqual(result.extras, ())

    def test_same_name_different_content_is_preserved(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            first_dir = root / "first"
            second_dir = root / "second"
            first_dir.mkdir()
            second_dir.mkdir()
            old = first_dir / "arrow.cur"
            incoming = second_dir / "arrow.cur"
            old.write_bytes(b"first content")
            incoming.write_bytes(b"second content")

            result = replace_role({"Arrow": old}, [], {}, "Arrow", incoming)

            self.assertTrue(result.changed)
            self.assertEqual(result.selected["Arrow"], incoming)
            self.assertEqual(result.extras, (old,))

    def test_content_duplicate_is_not_added_twice(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            first = root / "first.cur"
            duplicate = root / "duplicate.cur"
            first.write_bytes(b"same cursor bytes")
            duplicate.write_bytes(b"same cursor bytes")

            extras = append_unique_resource([first], duplicate)

            self.assertTrue(same_resource(first, duplicate))
            self.assertEqual(extras, (first,))

    def test_unassign_moves_cursor_to_pool_and_clears_only_its_hotspot(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            cursor = Path(tmp) / "arrow.cur"
            cursor.write_bytes(b"cursor")

            result = unassign_role(
                {"Arrow": cursor},
                [],
                {"Arrow": (0.1, 0.2), "Wait": (0.5, 0.5)},
                "Arrow",
            )

            self.assertTrue(result.changed)
            self.assertNotIn("Arrow", result.selected)
            self.assertEqual(result.extras, (cursor,))
            self.assertNotIn("Arrow", result.hotspots)
            self.assertIn("Wait", result.hotspots)


if __name__ == "__main__":
    unittest.main()
