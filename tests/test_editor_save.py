from __future__ import annotations

import tempfile
import unittest
from dataclasses import replace
from pathlib import Path

from cursor_core.cursors import ROLE_BY_REG
from cursor_core.editor_save import EditorSaveRequest, persist_editor_save, resource_key
from cursor_core.schemes import SchemeConflictError


def copy_converter(source, output, _role, _size, _hotspot):
    output.write_bytes(source.read_bytes())


class EditorSaveTests(unittest.TestCase):
    def request(self, root: Path, source: Path, *, generation: int = 1, revision: int = 0) -> EditorSaveRequest:
        return EditorSaveRequest(
            key="editor",
            generation=generation,
            expected_revision=revision,
            library=root / "schemes",
            work_root=root / "work",
            selected=(("Arrow", source),),
            extras=(),
            hotspots=(("Arrow", (0.2, 0.3)),),
            resource_sources=(),
            cursor_size=32,
        )

    def test_save_request_is_an_immutable_value_snapshot(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            first = root / "first.cur"
            second = root / "second.cur"
            first.write_bytes(b"first")
            second.write_bytes(b"second")
            selected = {"Arrow": first}
            request = self.request(root, selected["Arrow"])
            selected["Arrow"] = second

            result = persist_editor_save(request, ROLE_BY_REG, copy_converter)

            saved = result.snapshot.scheme_dir / result.snapshot.files["Arrow"]
            self.assertEqual(saved.read_bytes(), b"first")
            self.assertEqual(result.request.generation, 1)
            self.assertEqual(result.snapshot.manifest["cursor_size_pixels"], 32)

    def test_original_source_association_survives_background_save(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            generated = root / "generated.cur"
            original = root / "original.png"
            generated.write_bytes(b"generated")
            original.write_bytes(b"original")
            request = self.request(root, generated)
            request = replace(request, resource_sources=((resource_key(generated), original),))

            result = persist_editor_save(request, ROLE_BY_REG, copy_converter)

            generated_name = result.snapshot.files["Arrow"]
            source_name = result.snapshot.source_files[generated_name]
            self.assertEqual((result.snapshot.scheme_dir / generated_name).read_bytes(), b"original")
            self.assertEqual((result.snapshot.scheme_dir / source_name).read_bytes(), b"original")

    def test_legacy_save_does_not_persist_fallback_size_until_explicitly_changed(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "arrow.cur"
            source.write_bytes(b"cursor")
            request = replace(self.request(root, source), cursor_size=256, persist_cursor_size=False)
            first = persist_editor_save(request, ROLE_BY_REG, copy_converter)
            self.assertNotIn("cursor_size_pixels", first.snapshot.manifest)

            changed = replace(request, expected_revision=first.snapshot.revision,
                              cursor_size=48, persist_cursor_size=True)
            second = persist_editor_save(changed, ROLE_BY_REG, copy_converter)
            self.assertEqual(second.snapshot.manifest["cursor_size_pixels"], 48)

    def test_stale_background_save_cannot_overwrite_newer_revision(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "arrow.cur"
            source.write_bytes(b"first")
            first = persist_editor_save(self.request(root, source), ROLE_BY_REG, copy_converter)
            source.write_bytes(b"second")

            with self.assertRaises(SchemeConflictError):
                persist_editor_save(self.request(root, source, generation=2, revision=0), ROLE_BY_REG, copy_converter)

            saved = first.snapshot.scheme_dir / first.snapshot.files["Arrow"]
            self.assertEqual(saved.read_bytes(), b"first")


if __name__ == "__main__":
    unittest.main()
