import json
import pathlib
import subprocess
import sys


def main(out, target):
    meta = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--format-version", "1", "--filter-platform", target, "--locked"]))
    resolve = {n["id"]: n for n in meta["resolve"]["nodes"]}
    root = meta["resolve"]["root"]
    used, todo = set(), [root]
    while todo:
        node = resolve[todo.pop()]
        for dep in node["deps"]:
            kinds = [k["kind"] for k in dep["dep_kinds"]]
            if None in kinds and dep["pkg"] not in used:
                used.add(dep["pkg"])
                todo.append(dep["pkg"])
    packages = sorted((p for p in meta["packages"] if p["id"] in used), key=lambda p: p["name"])
    parts = ["Mountwise includes these Rust libraries. Their licenses follow.\n"]
    for p in packages:
        folder = pathlib.Path(p["manifest_path"]).parent
        texts = sorted(f for f in folder.iterdir()
                       if f.is_file() and f.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE")))
        parts.append("=" * 78)
        parts.append(f"{p['name']} {p['version']}  ({p.get('license') or 'see below'})")
        parts.append(p.get("repository") or "")
        parts.append("=" * 78)
        if not texts:
            parts.append(f"License: {p.get('license')} (no license file in the published crate)\n")
        for f in texts:
            parts.append(f"--- {f.name} ---")
            parts.append(f.read_text(encoding="utf-8", errors="replace").strip() + "\n")
    pathlib.Path(out).write_text("\n".join(parts), encoding="utf-8")
    print(f"{len(packages)} libraries -> {out}")


if __name__ == "__main__":
    target = sys.argv[sys.argv.index("--target") + 1] if "--target" in sys.argv else "x86_64-pc-windows-msvc"
    main(sys.argv[1], target)
