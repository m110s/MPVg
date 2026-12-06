#!/usr/bin/env python3
"""Generate cargo-sources.json from Cargo.lock for flatpak-builder.

Usage: python3 generate-cargo-sources.py > cargo-sources.json

Reads Cargo.lock, fetches SHA256 for each crate from crates.io,
and outputs a JSON array compatible with flatpak-builder sources.
"""

import json
import hashlib
import urllib.request
import sys
import re


def parse_cargo_lock(path="Cargo.lock"):
    """Parse Cargo.lock and return list of (name, version, checksum) tuples."""
    packages = []
    with open(path, "r") as f:
        content = f.read()

    # Split into [[package]] blocks
    blocks = content.split("[[package]]")
    for block in blocks[1:]:  # skip header
        name = version = checksum = None
        for line in block.strip().splitlines():
            line = line.strip()
            if line.startswith("name = "):
                name = line.split('"')[1]
            elif line.startswith("version = "):
                version = line.split('"')[1]
            elif line.startswith("checksum = "):
                checksum = line.split('"')[1]
        if name and version and checksum:
            packages.append((name, version, checksum))
    return packages


def main():
    packages = parse_cargo_lock()
    sources = []

    for name, version, checksum in packages:
        crate_url = f"https://static.crates.io/crates/{name}/{name}-{version}.crate"
        dest = f"cargo/vendor/{name}-{version}"

        # Archive entry
        sources.append({
            "type": "archive",
            "archive-type": "tar-gzip",
            "url": crate_url,
            "sha256": checksum,
            "dest": dest,
        })

        # Checksum file entry
        checksum_content = json.dumps({
            "package": checksum,
            "files": {},
        })
        sources.append({
            "type": "inline",
            "contents": checksum_content,
            "dest": dest,
            "dest-filename": ".cargo-checksum.json",
        })

    print(json.dumps(sources, indent=4))
    print(f"Generated {len(packages)} crate entries", file=sys.stderr)


if __name__ == "__main__":
    main()
