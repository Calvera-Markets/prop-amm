#!/usr/bin/env python3
"""Fail if Charon, Aeneas, and Lean pins are missing or inconsistent.

CORE-05 acceptance: charon_aeneas_lean_pins_recorded.
"""

from __future__ import annotations

import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
PINS = ROOT / "verification" / "pins.json"
LEAN_TOOLCHAIN = ROOT / "verification" / "lean-toolchain"
LAKEFILE = ROOT / "verification" / "lakefile.toml"
LAKE_MANIFEST = ROOT / "verification" / "lake-manifest.json"
INSTALL_SCRIPT = ROOT / "scripts" / "install_aeneas.py"
EXPECTED_HOSTS = ("linux-x86_64", "linux-aarch64", "macos-aarch64")


def fail(message: str) -> None:
    print(f"check_aeneas_pins: {message}", file=sys.stderr)
    raise SystemExit(1)


def main() -> None:
    if not PINS.is_file():
        fail(f"missing {PINS}")
    pins = json.loads(PINS.read_text(encoding="utf-8"))

    aeneas = pins.get("aeneas", {}).get("commit")
    release = pins.get("aeneas", {}).get("release")
    charon = pins.get("charon", {}).get("commit")
    lean = pins.get("lean", {}).get("toolchain")
    rust_channel = pins.get("charon_rust_toolchain", {}).get("channel")
    prebuilt = pins.get("prebuilt")
    if not aeneas or len(aeneas) != 40:
        fail("pins.json must record a 40-character Aeneas commit")
    if not release:
        fail("pins.json must record the Aeneas release tag")
    if not aeneas.startswith(release.rsplit("-", 1)[-1]):
        fail(f"release tag {release!r} does not match Aeneas commit {aeneas}")
    if not charon or len(charon) != 40:
        fail("pins.json must record a 40-character Charon commit")
    if lean != "leanprover/lean4:v4.36.0":
        fail(f"unexpected Lean toolchain pin: {lean!r}")
    if not rust_channel:
        fail("pins.json must record the Charon rustc channel")
    if not isinstance(prebuilt, dict):
        fail("pins.json must record prebuilt release assets")

    for host in EXPECTED_HOSTS:
        asset_info = prebuilt.get(host)
        if not isinstance(asset_info, dict):
            fail(f"pins.json is missing a prebuilt asset for {host}")
        asset = asset_info.get("asset")
        sha256 = asset_info.get("sha256")
        if not asset:
            fail(f"pins.json is missing the asset name for {host}")
        if not sha256 or len(sha256) != 64:
            fail(f"pins.json is missing a SHA-256 pin for {host}")

    if not LEAN_TOOLCHAIN.is_file():
        fail(f"missing {LEAN_TOOLCHAIN}")
    recorded = LEAN_TOOLCHAIN.read_text(encoding="utf-8").strip()
    if recorded != lean:
        fail(f"{LEAN_TOOLCHAIN} is {recorded!r}, expected {lean!r}")

    if not LAKEFILE.is_file():
        fail(f"missing {LAKEFILE}")
    lakefile_text = LAKEFILE.read_text(encoding="utf-8")
    if aeneas not in lakefile_text:
        fail(f"{LAKEFILE} does not pin Aeneas commit {aeneas}")

    if not LAKE_MANIFEST.is_file():
        fail(f"missing {LAKE_MANIFEST}")
    manifest = json.loads(LAKE_MANIFEST.read_text(encoding="utf-8"))
    packages = manifest.get("packages")
    if not isinstance(packages, list):
        fail(f"{LAKE_MANIFEST} is missing packages")
    locked_aeneas = None
    for package in packages:
        if isinstance(package, dict) and package.get("name") == "aeneas":
            locked_aeneas = package.get("rev")
            break
    if locked_aeneas != aeneas:
        fail(f"lake-manifest Aeneas rev {locked_aeneas!r} != pins.json {aeneas!r}")

    if not INSTALL_SCRIPT.is_file():
        fail(f"missing {INSTALL_SCRIPT}")

    print("check_aeneas_pins: ok")
    print(f"  aeneas  {aeneas}")
    print(f"  release {release}")
    print(f"  charon  {charon}")
    print(f"  lean    {lean}")
    print(f"  rustc   {rust_channel}")


if __name__ == "__main__":
    main()
