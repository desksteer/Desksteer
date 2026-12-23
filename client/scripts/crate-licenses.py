#!/usr/bin/env python3
"""Print the licenses of the Rust crates a release build of the programs is made from.

    crate-licenses.py CARGO MANIFEST [TARGET ...]

For every crate that the two programs depend on when built for the targets (not what only the tests use): its name,
version, the license it declares, where it comes from, and the text of every license or notice file that is in its
package. Nothing is fetched: the crates are read where cargo keeps them. A crate without such a file is still
listed, with what it declares.
"""
import json
import os
import subprocess
import sys

NAMES = ("license", "licence", "copying", "notice", "unlicense", "copyright")


def metadata(cargo, manifest, target):
    cmd = [cargo, "metadata", "--format-version", "1", "--offline", "--locked", "--features", "app", "--manifest-path", manifest]
    if target:
        cmd += ["--filter-platform", target]
    return json.loads(subprocess.run(cmd, check=True, capture_output=True, text=True).stdout)


def used(meta):
    """The ids of the packages the root package is built from: its normal and build dependencies, all the way down."""
    nodes = {node["id"]: node for node in meta["resolve"]["nodes"]}
    root = meta["resolve"]["root"]
    seen, todo = set(), [root]
    while todo:
        for dep in nodes[todo.pop()]["deps"]:
            kinds = {kind.get("kind") for kind in dep.get("dep_kinds", [{}])}
            if kinds <= {"dev"} or dep["pkg"] in seen:
                continue
            seen.add(dep["pkg"])
            todo.append(dep["pkg"])
    seen.discard(root)
    return seen


def main():
    cargo, manifest, targets = sys.argv[1], sys.argv[2], sys.argv[3:] or [None]
    packages = {}
    for target in targets:
        meta = metadata(cargo, manifest, target)
        ids = used(meta)
        packages.update({(p["name"], p["version"]): p for p in meta["packages"] if p["id"] in ids})
    print("The programs in this app are built from these Rust crates. Each is listed with the license it declares")
    print("and the license and notice files of its package.")
    for (name, version), package in sorted(packages.items()):
        print("\n" + "=" * 78)
        print(f"{name} {version}")
        print(f"License: {package.get('license') or 'see the files below'}")
        if package.get("repository"):
            print(f"Source: {package['repository']}")
        folder = os.path.dirname(package["manifest_path"])
        files = sorted(f for f in os.listdir(folder) if f.lower().startswith(NAMES) and os.path.isfile(os.path.join(folder, f)))
        for file in files:
            print(f"\n--- {file} ---")
            with open(os.path.join(folder, file), encoding="utf-8", errors="replace") as text:
                print(text.read().rstrip())
        if not files:
            print("\n(no license file in the package)")


if __name__ == "__main__":
    main()
