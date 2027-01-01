#!/usr/bin/env python3
"""Verify packaged binary compile-time identity without launching native UI."""
import argparse
import json
import re
import subprocess
from pathlib import Path

APP_ID = "cc.sidalikharef.RouteRune"
EXPECTED_KEYS = {"app_id", "version", "revision", "platform", "architecture", "build_mode"}
SIDECAR_KEYS = (EXPECTED_KEYS - {"build_mode"}) | {"distribution"}


def verify_payload(binary_info, sidecar, revision, platform):
    if not re.fullmatch(r"[0-9a-f]{40}", revision):
        raise ValueError("Invalid expected checkout revision.")
    if platform not in ("linux", "windows"):
        raise ValueError("Invalid preview platform.")
    if not isinstance(binary_info, dict) or set(binary_info) != EXPECTED_KEYS:
        raise ValueError("Unexpected binary metadata shape.")
    if not isinstance(sidecar, dict) or set(sidecar) != SIDECAR_KEYS:
        raise ValueError("Unexpected preview sidecar.")
    expected = {
        "app_id": APP_ID,
        "version": sidecar.get("version"),
        "revision": revision,
        "platform": platform,
        "architecture": "x86_64",
        "build_mode": "release",
    }
    if not isinstance(expected["version"], str) or not expected["version"]:
        raise ValueError("Missing package version.")
    if binary_info != expected:
        raise ValueError("Binary identity differs from expected preview.")
    if any(sidecar.get(k) != v for k, v in expected.items() if k != "build_mode"):
        raise ValueError("Sidecar identity differs from expected checkout.")
    if sidecar.get("distribution") != "unsigned-development-preview":
        raise ValueError("Unexpected preview distribution marker.")


def verify_bundle(bundle, revision, platform):
    binary = bundle / ("routerune-desktop.exe" if platform == "windows" else "routerune-desktop")
    # This is the just-built, staged CI artifact, not an arbitrary downloaded program.
    result = subprocess.run(
        [str(binary.resolve()), "--build-info"], capture_output=True, timeout=15, check=False
    )
    if result.returncode != 0 or result.stderr or len(result.stdout) > 4096:
        raise ValueError("Binary build-info command failed.")
    try:
        binary_info = json.loads(result.stdout)
        sidecar = json.loads((bundle / "build-info.json").read_text(encoding="utf-8"))
    except (ValueError, OSError):
        raise ValueError("Invalid preview metadata.") from None
    verify_payload(binary_info, sidecar, revision, platform)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bundle", required=True, type=Path)
    parser.add_argument("--revision", required=True)
    parser.add_argument("--platform", choices=("linux", "windows"), required=True)
    args = parser.parse_args()
    try:
        verify_bundle(args.bundle, args.revision, args.platform)
    except (ValueError, OSError, subprocess.SubprocessError):
        # Never echo raw stdout, stderr, environment or filesystem paths.
        parser.exit(2, "Build identity verification failed: binary, checkout or sidecar mismatch.\n")
    print("Preview binary identity matches exact checkout and package sidecar.")


if __name__ == "__main__":
    main()
