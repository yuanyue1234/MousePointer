"""Verify local package hashes, archive contents and bundled runtimes (no install)."""
from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
import zipfile

import psutil


def verify(directory: Path, version: str) -> dict:
    result = {"version": version, "artifacts": [], "runtime_checks": [], "ui_verified": False}
    entries = (directory / "SHA256SUMS.local.txt").read_text(encoding="utf-8-sig").splitlines()
    if len(entries) != 3:
        raise RuntimeError("Expected portable EXE, fast-start ZIP and installer hashes")
    portable = None
    fast_exe = None
    for line in entries:
        expected, name = line.split("  ", 1)
        path = directory / name
        if path.resolve().parent != directory.resolve():
            raise RuntimeError("Manifest entry escapes release directory")
        with path.open("rb") as source:
            actual = hashlib.file_digest(source, "sha256").hexdigest()
        if actual.lower() != expected.lower():
            raise RuntimeError(f"Hash mismatch: {name}")
        result["artifacts"].append({"name": name, "bytes": path.stat().st_size, "sha256": actual})
        if path.suffix.lower() == ".zip":
            with zipfile.ZipFile(path) as archive:
                if archive.testzip() is not None:
                    raise RuntimeError("ZIP integrity check failed")
                if any(Path(n).name.lower() in {"icuuc.dll", "icudt78.dll"} for n in archive.namelist()):
                    raise RuntimeError("Conflicting Python ICU libraries included")
                names = [n for n in archive.namelist() if n.endswith(".exe") and "/" not in n]
                if len(names) != 1:
                    raise RuntimeError("Expected one main executable at ZIP root")
                fast_exe = directory / path.stem / names[0]
                portable = directory / names[0]
    if portable is None or fast_exe is None:
        raise RuntimeError("Missing fast-start package")
    for label, executable in (("onefile", portable), ("onedir", fast_exe)):
        with tempfile.TemporaryDirectory(prefix="mouse-release-check-") as isolated:
            environment = dict(os.environ, APPDATA=isolated)
            startup = subprocess.STARTUPINFO()
            startup.dwFlags |= subprocess.STARTF_USESHOWWINDOW
            startup.wShowWindow = 0
            process = subprocess.Popen([str(executable), "--runtime-check"], env=environment, startupinfo=startup)
            try:
                code = process.wait(timeout=60)
            except subprocess.TimeoutExpired:
                try:
                    children = psutil.Process(process.pid).children(recursive=True)
                    for child in children:
                        child.kill()
                except psutil.NoSuchProcess:
                    pass
                process.kill()
                process.wait()
                raise
            report = (Path(isolated) / "MouseCursorThemeBuilder" / "runtime_check.txt").read_text(encoding="utf-8")
            required = [f"app_version={version}", "frozen=True", "python_with_pyinstaller=OK", "7zip=OK", "runtime_write=OK"]
            if code != 0 or "=FAIL" in report or any(value not in report for value in required):
                raise RuntimeError(f"{label} runtime check failed (exit {code}): {report}")
            result["runtime_checks"].append({"kind": label, "exit_code": code, "checks": required})
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("--version", required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    result = verify(args.directory.resolve(), args.version)
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(result, ensure_ascii=False, indent=2), encoding="utf-8")
    print(json.dumps(result, ensure_ascii=True, indent=2))
