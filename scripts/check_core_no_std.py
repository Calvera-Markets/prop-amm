#!/usr/bin/env python3
"""Fail if core is not no_std, alloc-free, and dependency-free.

CORE-01 acceptance: core_crate_is_no_std.
"""

from __future__ import annotations

import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CORE_DIR = ROOT / "crates" / "core"
LIB_RS = CORE_DIR / "src" / "lib.rs"
CARGO_TOML = CORE_DIR / "Cargo.toml"

FORBIDDEN_SOURCE = (
    (re.compile(r"\bextern\s+crate\s+alloc\b"), "extern crate alloc"),
    (re.compile(r"(?<![:\w])alloc::"), "alloc::"),
    (re.compile(r"(?<![:\w])std::"), "std::"),
    (re.compile(r"\bextern\s+crate\s+std\b"), "extern crate std"),
    (re.compile(r"\bf32\b"), "f32"),
    (re.compile(r"\bf64\b"), "f64"),
)


def fail(message: str) -> None:
    print(f"check_core_no_std: {message}", file=sys.stderr)
    raise SystemExit(1)


def run_cargo(args: list[str]) -> subprocess.CompletedProcess[str]:
    proc = subprocess.run(
        ["cargo", *args, "--offline"],
        cwd=ROOT,
        check=False,
        capture_output=True,
        text=True,
    )
    if proc.returncode == 0:
        return proc
    return subprocess.run(
        ["cargo", *args],
        cwd=ROOT,
        check=False,
        capture_output=True,
        text=True,
    )


def crate_sources() -> list[Path]:
    src = CORE_DIR / "src"
    if not src.is_dir():
        fail(f"missing {src}")
    return sorted(path for path in src.rglob("*.rs") if path.is_file())


def strip_cfg_test_modules(text: str) -> str:
    """Drop #[cfg(test)] modules so the std test harness is not flagged."""
    pattern = re.compile(r"#\[cfg\(test\)\]\s*mod\s+\w+\s*\{", re.M)
    pieces: list[str] = []
    pos = 0
    for match in pattern.finditer(text):
        pieces.append(text[pos : match.start()])
        depth = 0
        i = match.end() - 1
        while i < len(text):
            char = text[i]
            if char == "{":
                depth += 1
            elif char == "}":
                depth -= 1
                if depth == 0:
                    i += 1
                    break
            i += 1
        pos = i
    pieces.append(text[pos:])
    return "".join(pieces)


def check_lib_attrs() -> None:
    if not LIB_RS.is_file():
        fail(f"missing {LIB_RS}")
    text = LIB_RS.read_text(encoding="utf-8")
    if "#![no_std]" not in text:
        fail(f"{LIB_RS} must contain #![no_std]")
    if "#![forbid(unsafe_code)]" not in text:
        fail(f"{LIB_RS} must contain #![forbid(unsafe_code)]")


def check_sources() -> None:
    sources = crate_sources()
    if not sources:
        fail(f"no Rust sources under {CORE_DIR / 'src'}")
    for path in sources:
        production = strip_cfg_test_modules(path.read_text(encoding="utf-8"))
        for pattern, label in FORBIDDEN_SOURCE:
            if pattern.search(production):
                fail(f"{path} contains forbidden {label}")


def check_manifest() -> None:
    if not CARGO_TOML.is_file():
        fail(f"missing {CARGO_TOML}")
    text = CARGO_TOML.read_text(encoding="utf-8")
    for section in ("[dependencies]", "[dev-dependencies]", "[build-dependencies]"):
        if section in text:
            fail(f"{CARGO_TOML} must not declare {section}")


def check_cargo_metadata() -> None:
    proc = run_cargo(["metadata", "--format-version", "1", "--no-deps"])
    if proc.returncode != 0:
        fail(f"cargo metadata failed:\n{proc.stderr}")
    metadata = json.loads(proc.stdout)
    packages = {pkg["name"]: pkg for pkg in metadata["packages"]}
    core = packages.get("core")
    if core is None:
        fail("workspace is missing package core")
    deps = core.get("dependencies") or []
    if deps:
        names = ", ".join(sorted(dep["name"] for dep in deps))
        fail(f"core has non-core dependencies: {names}")


def check_cargo_tree() -> None:
    proc = run_cargo(
        [
            "tree",
            "-p",
            "core",
            "--edges",
            "normal,build,dev",
            "--prefix",
            "none",
        ]
    )
    if proc.returncode != 0:
        fail(f"cargo tree failed:\n{proc.stderr}")
    lines = [line.strip() for line in proc.stdout.splitlines() if line.strip()]
    unexpected = [line for line in lines if not line.startswith("core ")]
    if unexpected:
        fail("core depends on crates outside core: " + "; ".join(unexpected))
    if not lines:
        fail("cargo tree produced no output for core")


def check_builds() -> None:
    proc = run_cargo(["build", "-p", "core"])
    if proc.returncode != 0:
        fail(f"core failed to compile as no_std:\n{proc.stderr}")


def main() -> None:
    check_lib_attrs()
    check_sources()
    check_manifest()
    check_cargo_metadata()
    check_cargo_tree()
    check_builds()
    print("check_core_no_std: ok (no_std, no alloc, no external deps)")


if __name__ == "__main__":
    main()
