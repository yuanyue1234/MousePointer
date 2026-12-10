from __future__ import annotations

import hashlib
import json
import tempfile
import unittest
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from unittest import mock

from cursor_core.cursors import ROLE_BY_REG
from cursor_core.exporter import CURSOR_PACKAGE_MANIFEST, stage_scheme_payload
from cursor_core.importer import resource_content_fingerprint
from cursor_core.importer import safe_extract_zip
from cursor_core.package_installer import (
    PackageApplyError,
    configured_storage_root,
    install_cursor_package,
    load_cursor_package,
    register_cursor_package,
)
from cursor_core.schemes import commit_prepared_scheme, load_scheme
from cursor_core.exporter import write_zip_from_directory


class CursorPackageInstallerTests(unittest.TestCase):
    def _package(self, root: Path, *, content: bytes = b"cursor", size: int = 48) -> Path:
        prepared = root / "prepared"
        prepared.mkdir(parents=True)
        (prepared / "arrow.cur").write_bytes(content)
        (prepared / "spare.ani").write_bytes(b"extra")
        (prepared / "arrow.png").write_bytes(b"source")
        library = root / "source-library"
        snapshot = commit_prepared_scheme(
            library,
            "sample-key",
            prepared,
            {
                "name": "示例方案",
                "files": {"Arrow": "arrow.cur"},
                "extras": ["spare.ani"],
                "hotspots": {"Arrow": [0.25, 0.75]},
                "source_files": {"arrow.cur": "arrow.png"},
            },
            ROLE_BY_REG,
            expected_revision=0,
        )
        package = root / "package"
        stage_scheme_payload(snapshot, package, include_extras=True, cursor_size_pixels=size)
        return package

    def test_payload_round_trip_preserves_metadata_and_is_reused(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            package = self._package(root)
            target = root / "target-library"

            first = register_cursor_package(package, target)
            second = register_cursor_package(package, target)

            self.assertFalse(first.reused)
            self.assertTrue(second.reused)
            self.assertEqual(first.snapshot.key, second.snapshot.key)
            self.assertEqual(first.snapshot.name, "示例方案")
            self.assertEqual(first.snapshot.hotspots, {"Arrow": (0.25, 0.75)})
            self.assertEqual(first.snapshot.manifest["cursor_size_pixels"], 48)
            self.assertEqual(len(first.snapshot.extras), 1)
            self.assertEqual(len(first.snapshot.source_files), 1)
            self.assertEqual(
                first.snapshot.manifest["package_id"],
                json.loads((package / CURSOR_PACKAGE_MANIFEST).read_text(encoding="utf-8"))["package_id"],
            )

    def test_blank_display_names_use_the_validated_package_key(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            package = self._package(root)
            manifest_path = package / CURSOR_PACKAGE_MANIFEST
            manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
            for index, blank in enumerate(("", None, " ", "\t", "\u3000")):
                with self.subTest(blank=blank):
                    manifest["name"] = blank
                    identity = {key: value for key, value in manifest.items() if key != "package_id"}
                    manifest["package_id"] = hashlib.sha256(
                        json.dumps(identity, ensure_ascii=False, sort_keys=True, separators=(",", ":")).encode("utf-8")
                    ).hexdigest()
                    manifest_path.write_text(json.dumps(manifest, ensure_ascii=False), encoding="utf-8")
                    result = register_cursor_package(package, root / f"target-{index}")
                    self.assertEqual(result.snapshot.name, "sample-key")

    def test_changed_installed_content_does_not_false_match_package_id(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            package = self._package(root)
            target = root / "target-library"
            first = register_cursor_package(package, target)
            (first.snapshot.scheme_dir / first.snapshot.files["Arrow"]).write_bytes(b"locally changed")

            second = register_cursor_package(package, target)

            self.assertFalse(second.reused)
            self.assertEqual(second.snapshot.key, "sample-key_2")
            self.assertEqual(
                (second.snapshot.scheme_dir / second.snapshot.files["Arrow"]).read_bytes(),
                b"cursor",
            )

    def test_concurrent_registration_creates_only_one_scheme(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            package = self._package(root)
            target = root / "target-library"

            with ThreadPoolExecutor(max_workers=4) as pool:
                results = list(pool.map(lambda _index: register_cursor_package(package, target), range(4)))

            self.assertEqual(sum(not result.reused for result in results), 1)
            self.assertEqual({result.snapshot.key for result in results}, {"sample-key"})
            manifests = list(target.glob("*/scheme.json"))
            self.assertEqual([path.parent.name for path in manifests], ["sample-key"])

    def test_corrupt_or_unfingerprinted_payload_is_rejected(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            package = self._package(root)
            manifest = json.loads((package / CURSOR_PACKAGE_MANIFEST).read_text(encoding="utf-8"))
            (package / manifest["files"]["Arrow"]).write_bytes(b"corrupt")
            with self.assertRaisesRegex(RuntimeError, "校验失败"):
                load_cursor_package(package)

            package = self._package(root / "second")
            manifest_path = package / CURSOR_PACKAGE_MANIFEST
            manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
            manifest["fingerprints"].pop(manifest["files"]["Arrow"])
            identity = {key: value for key, value in manifest.items() if key != "package_id"}
            manifest["package_id"] = hashlib.sha256(
                json.dumps(identity, ensure_ascii=False, sort_keys=True, separators=(",", ":")).encode("utf-8")
            ).hexdigest()
            manifest_path.write_text(json.dumps(manifest, ensure_ascii=False), encoding="utf-8")
            with self.assertRaisesRegex(RuntimeError, "缺少指纹"):
                load_cursor_package(package)

    def test_configured_storage_root_is_honored_without_silent_fallback(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            app_data = root / "app-data"
            app_data.mkdir()
            custom = root / "custom-store"
            (app_data / "settings.json").write_text(
                json.dumps({"storage_root": str(custom)}),
                encoding="utf-8",
            )
            self.assertEqual(configured_storage_root(app_data), custom.resolve())

            blocked = root / "blocked"
            blocked.write_bytes(b"not a directory")
            (app_data / "settings.json").write_text(
                json.dumps({"storage_root": str(blocked)}),
                encoding="utf-8",
            )
            with self.assertRaises(OSError):
                configured_storage_root(app_data)

    def test_apply_failure_keeps_registered_scheme(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            package = self._package(root)
            app_data = root / "app-data"
            target = root / "target-library"
            with mock.patch(
                "cursor_core.package_installer.windows.apply_refreshed_cursor_scheme",
                side_effect=OSError("registry unavailable"),
            ):
                with self.assertRaises(PackageApplyError) as captured:
                    install_cursor_package(
                        package,
                        app_data=app_data,
                        scheme_library=target,
                        apply_scheme=True,
                        notify_manager=False,
                    )

            installed = load_scheme(target, captured.exception.result.snapshot.key, ROLE_BY_REG)
            self.assertEqual(installed.name, "示例方案")
            self.assertEqual((installed.scheme_dir / installed.files["Arrow"]).read_bytes(), b"cursor")

    def test_resource_fingerprint_is_order_and_filename_independent(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            first = root / "first.cur"
            second = root / "second.ani"
            renamed = root / "renamed.cur"
            first.write_bytes(b"first")
            second.write_bytes(b"second")
            renamed.write_bytes(b"first")

            self.assertEqual(
                resource_content_fingerprint([first, second]),
                resource_content_fingerprint([second, renamed]),
            )
            self.assertNotEqual(
                resource_content_fingerprint([first]),
                resource_content_fingerprint([first, second]),
            )

    def test_zip_round_trip_registers_the_same_package(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            package = self._package(root)
            archive = write_zip_from_directory(package, root / "theme.zip")
            extracted = root / "extracted"

            safe_extract_zip(archive, extracted)
            result = register_cursor_package(extracted, root / "target-library")

            source_manifest = load_cursor_package(package)
            self.assertEqual(result.package_id, source_manifest["package_id"])
            self.assertEqual(result.snapshot.hotspots["Arrow"], (0.25, 0.75))
            self.assertEqual(result.snapshot.manifest["cursor_size_pixels"], 48)


if __name__ == "__main__":
    unittest.main()
