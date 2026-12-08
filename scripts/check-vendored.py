#!/usr/bin/env python3
"""Fails if a vendored file no longer matches the SHA-256 recorded in VENDORED.md."""
import hashlib
from pathlib import Path
import re
import sys

ROOT = Path(__file__).resolve().parents[1]
text = (ROOT / "VENDORED.md").read_text(encoding="utf-8")
rows = re.findall(r"^([0-9a-f]{64})  (\S+)$", text, re.M)
assert rows, "VENDORED.md lists no hashes"
bad = [p for h, p in rows if hashlib.sha256((ROOT / p).read_bytes()).hexdigest() != h]
if bad:
    sys.exit("vendored files changed: " + ", ".join(bad))
print(f"{len(rows)} vendored files match VENDORED.md")
