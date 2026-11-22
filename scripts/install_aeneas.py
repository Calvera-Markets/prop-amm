#!/usr/bin/env python3
"""Download the pinned prebuilt Aeneas/Charon release into verification/.aeneas."""

from __future__ import annotations

import hashlib
import json
import os
import platform
import shutil
import subprocess
import sys
import tarfile
import tempfile
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
PINS = ROOT / "verification" / "pins.json"
INSTALL_DIR = ROOT / "verification" / ".aeneas"
REQUIRED_BINARIES = ("aeneas", "charon", "charon-driver")


def fail(message: str) -> None:
    print(f"install_aeneas: {message}", file=sys.stderr)
    raise SystemExit(1)


def host_key() -> str:
    system = platform.system()
    machine = platform.machine().lower()
    if machine in {"x86_64", "amd64"}:
        arch = "x86_64"
    elif machine in {"aarch64", "arm64"}:
        arch = "aarch64"
    else:
        fail(f"unsupported CPU architecture {machine!r}")

    if system == "Linux":
        os_name = "linux"
    elif system == "Darwin":
        os_name = "macos"
    else:
        fail(f"unsupported operating system {system!r}")
    return f"{os_name}-{arch}"


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        while True:
            chunk = handle.read(1024 * 1024)
            if not chunk:
                break
            digest.update(chunk)
    return digest.hexdigest()


def install_rust_toolchain(channel: str) -> None:
    rustup = shutil.which("rustup")
    if rustup is None:
        fail("rustup is required to install the Charon rustc toolchain")
    command = [
        rustup,
        "toolchain",
        "install",
        channel,
        "--component",
        "rustc-dev",
        "--component",
        "llvm-tools",
        "--component",
        "rust-src",
        "--component",
        "miri",
    ]
    result = subprocess.run(command, check=False)
    if result.returncode != 0:
        fail(f"rustup failed to install {channel}")


def main() -> None:
    if not PINS.is_file():
        fail(f"missing {PINS}")
    pins = json.loads(PINS.read_text(encoding="utf-8"))

    repository = pins.get("aeneas", {}).get("repository")
    release = pins.get("aeneas", {}).get("release")
    rust_channel = pins.get("charon_rust_toolchain", {}).get("channel")
    prebuilt = pins.get("prebuilt")
    if not repository or not release:
        fail("pins.json must record the Aeneas repository and release tag")
    if not rust_channel:
        fail("pins.json must record the Charon rustc channel")
    if not isinstance(prebuilt, dict):
        fail("pins.json must record prebuilt release assets")

    key = host_key()
    asset_info = prebuilt.get(key)
    if not isinstance(asset_info, dict):
        fail(f"no prebuilt Aeneas asset is pinned for {key}")
    asset = asset_info.get("asset")
    expected_sha = asset_info.get("sha256")
    if not asset or not expected_sha or len(expected_sha) != 64:
        fail(f"pins.json is missing a SHA-256 pin for {key}")

    url = f"{repository}/releases/download/{release}/{asset}"
    INSTALL_DIR.mkdir(parents=True, exist_ok=True)

    with tempfile.TemporaryDirectory(prefix="propamm-aeneas-") as tmp:
        archive = Path(tmp) / asset
        print(f"install_aeneas: downloading {url}")
        try:
            urllib.request.urlretrieve(url, archive)
        except OSError as error:
            fail(f"download failed: {error}")

        actual_sha = sha256_file(archive)
        if actual_sha != expected_sha:
            fail(f"SHA-256 mismatch for {asset}: {actual_sha} != {expected_sha}")

        extract_dir = Path(tmp) / "extract"
        extract_dir.mkdir()
        with tarfile.open(archive, "r:gz") as tar:
            tar.extractall(extract_dir, filter="data")

        for name in REQUIRED_BINARIES:
            source = extract_dir / name
            if not source.is_file():
                fail(f"release archive is missing {name}")
            destination = INSTALL_DIR / name
            shutil.copy2(source, destination)
            destination.chmod(destination.stat().st_mode | 0o111)

        rust_toolchain = extract_dir / "rust-toolchain"
        if rust_toolchain.is_file():
            shutil.copy2(rust_toolchain, INSTALL_DIR / "rust-toolchain")

        backends = extract_dir / "backends"
        if backends.is_dir():
            destination_backends = INSTALL_DIR / "backends"
            if destination_backends.exists():
                shutil.rmtree(destination_backends)
            shutil.copytree(backends, destination_backends)

        # The Aeneas binary loads GMP from `@executable_path/libs`.
        libs = extract_dir / "libs"
        if not libs.is_dir():
            fail("release archive is missing libs/")
        destination_libs = INSTALL_DIR / "libs"
        if destination_libs.exists():
            shutil.rmtree(destination_libs)
        shutil.copytree(libs, destination_libs)

    install_rust_toolchain(rust_channel)

    print("install_aeneas: ok")
    print(f"  release {release}")
    print(f"  install {INSTALL_DIR}")
    print(f"  PATH    {INSTALL_DIR}:$PATH")


if __name__ == "__main__":
    os.chdir(ROOT)
    main()
