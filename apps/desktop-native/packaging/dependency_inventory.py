"""Build a redacted declared dependency/license inventory, not an SBOM.

Input must be cargo metadata --locked --format-version 1 --filter-platform
for the intended build and its exact Cargo.lock. No dependency installation,
network, downloaded code execution or source/license file reads occur here.
"""
import argparse
import hashlib
import json
from pathlib import Path
import re
import tomllib

MAX_METADATA = 64 * 1024 * 1024
MAX_LOCK = 8 * 1024 * 1024
MAX_PACKAGES = 4096
CRATES_IO = "registry+https://github.com/rust-lang/crates.io-index"
TARGETS = ("x86_64-unknown-linux-gnu", "x86_64-pc-windows-msvc")
DEFAULT_FEATURES = ["default", "gui", "tray"]
ROOT_NAME = "routerune-desktop-native"


def unique_object(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError("Duplicate JSON key.")
        result[key] = value
    return result


def read_bounded(path, limit):
    if path.is_symlink() or not path.is_file() or not 0 < path.stat().st_size <= limit:
        raise ValueError("Invalid input file.")
    with path.open("rb") as stream:
        data = stream.read(limit + 1)
    if not 0 < len(data) <= limit:
        raise ValueError("Input exceeds limit.")
    return data


def valid_identity(name, version):
    if (not isinstance(name, str) or not re.fullmatch(r"[A-Za-z0-9_-]{1,128}", name)
            or not isinstance(version, str)
            or not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?", version)
            or len(version) > 128):
        raise ValueError("Invalid package identity.")


def source_class(source):
    if source == CRATES_IO:
        return "crates.io"
    if source is None:
        return "local-workspace"
    # Do not publish arbitrary registry URLs, git remotes, user info or paths.
    raise ValueError("Unsupported package source; review before publishing.")


def safe_declaration(package):
    license_value = package.get("license")
    file_value = package.get("license_file")
    if file_value is not None and not isinstance(file_value, str):
        raise ValueError("Invalid license file metadata.")
    legacy = {"MIT/Apache-2.0", "Apache-2.0/MIT"}
    if license_value is None:
        return None, "not-declared", file_value is not None
    if not isinstance(license_value, str):
        raise ValueError("Invalid license declaration.")
    # This is Cargo's declared expression, not validated SPDX or license proof.
    if len(license_value) <= 256 and (license_value in legacy or re.fullmatch(
            r"[A-Za-z0-9(][A-Za-z0-9 .+()\-]{0,255}", license_value)):
        return license_value, "declared", file_value is not None
    return None, "unrecognized", file_value is not None


def lock_records(lock_bytes):
    lock = tomllib.loads(lock_bytes.decode("utf-8"))
    entries = lock.get("package")
    if not isinstance(entries, list) or not 0 < len(entries) <= MAX_PACKAGES:
        raise ValueError("Invalid lock package inventory.")
    result = {}
    for entry in entries:
        if not isinstance(entry, dict):
            raise ValueError("Invalid lock entry.")
        name, version = entry.get("name"), entry.get("version")
        valid_identity(name, version)
        source = source_class(entry.get("source"))
        key = (name, version, source)
        checksum = entry.get("checksum")
        if source == "crates.io":
            if not isinstance(checksum, str) or not re.fullmatch(r"[0-9a-f]{64}", checksum):
                raise ValueError("Registry lock checksum missing.")
        elif checksum is not None:
            raise ValueError("Unexpected local package checksum.")
        if key in result:
            raise ValueError("Duplicate lock identity.")
        result[key] = checksum
    return result


def package_index(rows):
    if not isinstance(rows, list) or not 0 < len(rows) <= MAX_PACKAGES:
        raise ValueError("Invalid metadata package count.")
    mapping = {}
    for row in rows:
        if not isinstance(row, dict):
            raise ValueError("Invalid metadata row.")
        identity = row.get("id")
        if not isinstance(identity, str) or not 0 < len(identity) <= 4096 or identity in mapping:
            raise ValueError("Invalid or duplicate graph identity.")
        mapping[identity] = row
    return mapping


def inventory(metadata_bytes, lock_bytes, revision, target, *, require_default=True):
    if not isinstance(revision, str) or not re.fullmatch(r"[0-9a-f]{40}", revision) or target not in TARGETS:
        raise ValueError("Invalid expected build identity.")
    if not 0 < len(metadata_bytes) <= MAX_METADATA or not 0 < len(lock_bytes) <= MAX_LOCK:
        raise ValueError("Invalid input size.")
    metadata = json.loads(metadata_bytes.decode("utf-8"), object_pairs_hook=unique_object)
    if not isinstance(metadata, dict) or metadata.get("version") != 1:
        raise ValueError("Unsupported Cargo metadata version.")
    packages = package_index(metadata.get("packages"))
    resolve = metadata.get("resolve")
    if not isinstance(resolve, dict):
        raise ValueError("Missing resolved graph.")
    nodes = package_index(resolve.get("nodes"))
    root = resolve.get("root")
    if not isinstance(root, str) or root not in packages or root not in nodes:
        raise ValueError("Missing app graph root.")
    if packages[root].get("name") != ROOT_NAME or packages[root].get("source") is not None:
        raise ValueError("Unexpected app root.")
    features = nodes[root].get("features")
    if not isinstance(features, list) or not all(isinstance(x, str) for x in features):
        raise ValueError("Missing root feature data.")
    expected = DEFAULT_FEATURES if require_default else ["gui"]
    if sorted(features) != expected:
        raise ValueError("Unexpected build feature set.")
    locked = lock_records(lock_bytes)
    visited = set()
    queued = {root}
    while queued:
        node_id = queued.pop()
        if node_id in visited:
            continue
        if node_id not in nodes or node_id not in packages:
            raise ValueError("Unresolved graph dependency.")
        visited.add(node_id)
        deps = nodes[node_id].get("dependencies")
        if not isinstance(deps, list) or len(deps) > MAX_PACKAGES:
            raise ValueError("Invalid dependency edge list.")
        for dep in deps:
            if not isinstance(dep, str) or dep not in nodes or dep not in packages:
                raise ValueError("Unresolved graph dependency.")
            if dep not in visited:
                queued.add(dep)
        if len(queued) + len(visited) > MAX_PACKAGES:
            raise ValueError("Resolved graph exceeds limit.")
    records = []
    emitted = set()
    for node_id in visited:
        package = packages[node_id]
        name, version = package.get("name"), package.get("version")
        valid_identity(name, version)
        source = source_class(package.get("source"))
        key = (name, version, source)
        if key not in locked or key in emitted:
            raise ValueError("Graph/lock identity mismatch.")
        emitted.add(key)
        license_value, status, file_declared = safe_declaration(package)
        records.append({
            "name": name, "version": version, "source": source,
            "lock_checksum_sha256": locked[key],
            "declared_license": license_value,
            "declaration_status": status,
            "license_file_declared": file_declared,
        })
    records.sort(key=lambda record: (record["name"], record["version"], record["source"]))
    return {
        "schema_version": 1,
        "kind": "cargo-resolved-dependency-license-declarations",
        "revision": revision,
        "requested_target": target,
        "root_features": sorted(features),
        "cargo_lock_sha256": hashlib.sha256(lock_bytes).hexdigest(),
        "package_count": len(records),
        "scope": "reachable Cargo resolution graph; includes build/dev edges when present; not binary linkage or an SBOM",
        "license_notice": "Declared metadata only; not license text, verified SPDX, compliance or signature evidence.",
        "packages": records,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--metadata", required=True, type=Path)
    parser.add_argument("--lockfile", required=True, type=Path)
    parser.add_argument("--revision", required=True)
    parser.add_argument("--target", required=True, choices=TARGETS)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--gui-only", action="store_true", help="Inventory a no-tray GUI-only local build instead of the CI default.")
    args = parser.parse_args()
    try:
        report = inventory(read_bounded(args.metadata, MAX_METADATA),
                           read_bounded(args.lockfile, MAX_LOCK),
                           args.revision, args.target, require_default=not args.gui_only)
        payload = json.dumps(report, indent=2, sort_keys=True) + "\n"
        # Never overwrite an existing report, and never include input paths.
        with args.output.open("x", encoding="utf-8", newline="\n") as stream:
            stream.write(payload)
    except (OSError, ValueError, RecursionError, OverflowError):
        parser.exit(2, "Dependency inventory failed: invalid graph, lock, build identity or destination.\n")
    print(f"Dependency inventory generated: {report['package_count']} resolved packages; declarations only.")


if __name__ == "__main__":
    main()
