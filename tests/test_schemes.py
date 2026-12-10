from __future__ import annotations

import json
import tempfile
import unittest
from pathlib import Path

from cursor_core.cursors import ROLE_BY_REG
from cursor_core.exporter import stage_scheme_payload
from cursor_core.schemes import (
    SchemeConflictError,
    SchemeManifestError,
    commit_prepared_scheme,
    create_scheme,
    delete_scheme_to_trash,
    load_scheme,
    rename_scheme_display,
    restore_deleted_scheme,
)


class SchemeStoreTests(unittest.TestCase):
    def _prepared(self, root: Path, content: bytes = b"cursor") -> tuple[Path, dict]:
        prepared = root / "prepared"
        prepared.mkdir(exist_ok=True)
        (prepared / "arrow.cur").write_bytes(content)
        return prepared, {"name": "Test", "files": {"Arrow": "arrow.cur"}, "extras": []}

    def test_commit_uses_content_addressed_assets_and_increments_revision(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            library = root / "schemes"
            prepared, manifest = self._prepared(root, b"first")

            first = commit_prepared_scheme(library, "test", prepared, manifest, ROLE_BY_REG, expected_revision=0)
            first_asset = first.scheme_dir / first.files["Arrow"]
            first_mtime = first_asset.stat().st_mtime_ns
            self.assertEqual(first.revision, 1)
            self.assertEqual(first_asset.read_bytes(), b"first")
            self.assertTrue(first.files["Arrow"].startswith("assets/"))

            second = commit_prepared_scheme(library, "test", prepared, manifest, ROLE_BY_REG, expected_revision=1)
            self.assertEqual(second.revision, 2)
            self.assertEqual(second.files, first.files)
            self.assertEqual(first_asset.stat().st_mtime_ns, first_mtime)

    def test_empty_scheme_is_persisted_and_loadable(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            library = Path(tmp) / "schemes"

            snapshot = create_scheme(library, "empty", "空方案", ROLE_BY_REG)

            self.assertEqual(snapshot.name, "空方案")
            self.assertEqual(snapshot.files, {})
            self.assertEqual(snapshot.extras, ())
            self.assertTrue(snapshot.manifest["resource_only"])
            self.assertEqual(snapshot.revision, 1)
            with self.assertRaises(SchemeConflictError):
                create_scheme(library, "empty", "重复", ROLE_BY_REG)

    def test_rename_changes_display_name_without_moving_scheme_key(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            library = Path(tmp) / "schemes"
            original = create_scheme(library, "stable-key", "旧名称", ROLE_BY_REG)

            renamed = rename_scheme_display(
                library,
                "stable-key",
                "新的显示名称",
                ROLE_BY_REG,
                expected_revision=original.revision,
            )

            self.assertEqual(renamed.key, "stable-key")
            self.assertEqual(renamed.scheme_dir, library / "stable-key")
            self.assertEqual(renamed.name, "新的显示名称")
            self.assertEqual(renamed.revision, original.revision + 1)
            self.assertFalse((library / "新的显示名称").exists())

    def test_delete_moves_to_same_volume_trash_and_can_be_restored(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            library = Path(tmp) / "store" / "schemes"
            created = create_scheme(library, "recoverable", "可恢复方案", ROLE_BY_REG)

            deleted = delete_scheme_to_trash(library, created.key, ROLE_BY_REG)

            self.assertFalse(created.scheme_dir.exists())
            self.assertTrue(deleted.trash_path.is_dir())
            self.assertEqual(deleted.trash_path.parent, library.parent / "scheme_trash")
            restored = restore_deleted_scheme(library, deleted, ROLE_BY_REG)
            self.assertEqual(restored.key, created.key)
            self.assertEqual(restored.name, created.name)
            self.assertTrue(restored.scheme_dir.is_dir())
            self.assertFalse(deleted.trash_path.exists())

    def test_commit_preserves_unknown_fields_and_original_order(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            library = root / "schemes"
            scheme_dir = library / "test"
            scheme_dir.mkdir(parents=True)
            (scheme_dir / "old.cur").write_bytes(b"old")
            (scheme_dir / "scheme.json").write_text(json.dumps({
                "name": "Old name",
                "files": {"Arrow": "old.cur"},
                "order": 123.0,
                "custom_note": {"keep": True},
            }), encoding="utf-8")
            prepared, manifest = self._prepared(root, b"new")
            manifest["name"] = "New name"
            manifest["order"] = 999.0

            saved = commit_prepared_scheme(library, "test", prepared, manifest, ROLE_BY_REG, expected_revision=0)

            self.assertEqual(saved.name, "New name")
            self.assertEqual(saved.manifest["order"], 123.0)
            self.assertEqual(saved.manifest["custom_note"], {"keep": True})
            self.assertEqual(saved.revision, 1)

    def test_commit_preserves_original_source_association(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            library = root / "schemes"
            prepared, manifest = self._prepared(root, b"compiled cursor")
            sources = prepared / "sources"
            sources.mkdir()
            original = sources / "arrow.png"
            original.write_bytes(b"original image")
            manifest["source_files"] = {"arrow.cur": "sources/arrow.png"}

            saved = commit_prepared_scheme(library, "test", prepared, manifest, ROLE_BY_REG, expected_revision=0)

            generated = saved.files["Arrow"]
            self.assertIn(generated, saved.source_files)
            source_path = saved.scheme_dir / saved.source_files[generated]
            self.assertEqual(source_path.read_bytes(), b"original image")
            self.assertTrue(saved.source_files[generated].startswith("sources/"))

    def test_malformed_manifest_is_not_overwritten(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            library = root / "schemes"
            scheme_dir = library / "test"
            scheme_dir.mkdir(parents=True)
            manifest_path = scheme_dir / "scheme.json"
            original = b"{broken json"
            manifest_path.write_bytes(original)
            prepared, manifest = self._prepared(root)

            with self.assertRaises(SchemeManifestError):
                commit_prepared_scheme(library, "test", prepared, manifest, ROLE_BY_REG, expected_revision=0)

            self.assertEqual(manifest_path.read_bytes(), original)

    def test_revision_conflict_keeps_committed_version(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            library = root / "schemes"
            prepared, manifest = self._prepared(root, b"first")
            first = commit_prepared_scheme(library, "test", prepared, manifest, ROLE_BY_REG, expected_revision=0)
            (prepared / "arrow.cur").write_bytes(b"second")

            with self.assertRaises(SchemeConflictError):
                commit_prepared_scheme(library, "test", prepared, manifest, ROLE_BY_REG, expected_revision=0)

            current = load_scheme(library, "test", ROLE_BY_REG)
            self.assertEqual(current.revision, first.revision)
            self.assertEqual((current.scheme_dir / current.files["Arrow"]).read_bytes(), b"first")

    def test_manifest_paths_cannot_escape_scheme_directory(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            library = root / "schemes"
            scheme_dir = library / "test"
            scheme_dir.mkdir(parents=True)
            outside = root / "outside.cur"
            outside.write_bytes(b"outside")
            (scheme_dir / "scheme.json").write_text(json.dumps({
                "name": "Test",
                "files": {"Arrow": "../../outside.cur"},
            }), encoding="utf-8")

            with self.assertRaises(SchemeManifestError):
                load_scheme(library, "test", ROLE_BY_REG)

    def test_distribution_payload_uses_committed_snapshot_files(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            library = root / "schemes"
            prepared, manifest = self._prepared(root, b"cursor")
            extras = prepared / "extras"
            extras.mkdir()
            (extras / "spare.cur").write_bytes(b"spare")
            sources = prepared / "sources"
            sources.mkdir()
            (sources / "arrow.png").write_bytes(b"original")
            manifest["extras"] = ["extras/spare.cur"]
            manifest["source_files"] = {"arrow.cur": "sources/arrow.png"}
            snapshot = commit_prepared_scheme(library, "test", prepared, manifest, ROLE_BY_REG, expected_revision=0)

            files = stage_scheme_payload(snapshot, root / "package", include_extras=True)

            self.assertEqual((root / "package" / "assets" / files["Arrow"]).read_bytes(), b"cursor")
            self.assertEqual([path.read_bytes() for path in (root / "package" / "extras").iterdir()], [b"spare"])
            self.assertEqual([path.read_bytes() for path in (root / "package" / "sources").iterdir()], [b"original"])


if __name__ == "__main__":
    unittest.main()
