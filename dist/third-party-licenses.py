"""Writes the license notices of every crate built into the Deck binary.

Usage: python3 dist/third-party-licenses.py > THIRD-PARTY-LICENSES.txt

Walks the normal (non-dev, non-build) dependency graph for the Deck's target
and copies each crate's license files from Cargo's registry. Most crates
are MIT/BSD-style, whose terms ask that the notice travel with binaries.
"""
import json
import os
import subprocess
import sys

TARGET = "x86_64-unknown-linux-gnu"
NAMES = ("LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE")

meta = json.loads(subprocess.check_output(
    ["cargo", "metadata", "--format-version", "1", "--filter-platform", TARGET],
    cwd=os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."),
))
packages = {p["id"]: p for p in meta["packages"]}
nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
root = meta["resolve"]["root"]

seen, todo = set(), [root]
while todo:
    pid = todo.pop()
    if pid in seen:
        continue
    seen.add(pid)
    for dep in nodes[pid]["deps"]:
        if any(k["kind"] is None for k in dep["dep_kinds"]):
            todo.append(dep["pkg"])
seen.discard(root)

out = sys.stdout
out.write("Deckpad includes the following crates. Their licenses follow.\n\n")
missing = []
for pid in sorted(seen, key=lambda i: (packages[i]["name"], packages[i]["version"])):
    p = packages[pid]
    folder = os.path.dirname(p["manifest_path"])
    files = sorted(
        f for f in os.listdir(folder)
        if f.upper().startswith(NAMES) and os.path.isfile(os.path.join(folder, f))
    )
    out.write("=" * 78 + "\n")
    out.write(f"{p['name']} {p['version']} ({p.get('license') or 'see below'})\n")
    if p.get("repository"):
        out.write(f"{p['repository']}\n")
    if not files:
        missing.append(p["name"])
        out.write("\nNo license file in the published crate; licensed as stated above.\n")
    for f in files:
        out.write(f"\n--- {f} ---\n\n")
        with open(os.path.join(folder, f), encoding="utf-8", errors="replace") as fh:
            out.write(fh.read().rstrip() + "\n")
    out.write("\n")

print(f"{len(seen)} crates, {len(missing)} without a license file: {', '.join(missing)}", file=sys.stderr)
