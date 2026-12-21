"""配布物に同梱する THIRD_PARTY_LICENSES.txt を作り直す(依存を変えたら実行する)。

    python scripts/build-licenses.py          作り直す
    python scripts/build-licenses.py --check  最新かどうかだけを確かめる(古ければ終了コード 1)

exe に入る依存(ビルド用・テスト用を除く)のライセンス本文を、cargo が取得済みのソースから集める。
本文を同梱していない部品は scripts/licenses/<名前>.txt(配布元のリポジトリから取得)を使う。
"""
import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "THIRD_PARTY_LICENSES.txt"
EXTRA = ROOT / "scripts" / "licenses"
NAMES = ("LICENSE", "LICENCE", "COPYING", "UNLICENSE", "NOTICE", "COPYRIGHT")
RULE = "=" * 78


def metadata() -> dict:
    cmd = ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", "x86_64-pc-windows-msvc"]
    return json.loads(subprocess.run(cmd, cwd=ROOT / "crates" / "sobapad-win", check=True, capture_output=True).stdout)


def shipped(meta: dict) -> list[dict]:
    """exe に入る部品だけを、通常の依存をたどって集める"""
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    seen, todo = set(), [meta["resolve"]["root"]]
    while todo:
        pid = todo.pop()
        if pid in seen:
            continue
        seen.add(pid)
        todo += [d["pkg"] for d in nodes[pid]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
    found = [p for p in meta["packages"] if p["id"] in seen and p["source"]]
    return sorted(found, key=lambda p: (p["name"], p["version"]))


def texts(pkg: dict) -> list[str]:
    folder = Path(pkg["manifest_path"]).parent
    files = sorted(f for f in folder.iterdir() if f.is_file() and f.name.upper().startswith(NAMES))
    if not files:
        files = [EXTRA / f"{pkg['name']}.txt"]
        if not files[0].exists():
            sys.exit(f"NG: {pkg['name']} のライセンス本文がありません。{files[0]} に置いてください")
    return ["\n".join(line.rstrip() for line in f.read_text("utf-8", errors="replace").splitlines()).strip() for f in files]


def build() -> str:
    pkgs = shipped(metadata())
    bodies: dict[str, list[str]] = {}
    for p in pkgs:
        for t in texts(p):
            bodies.setdefault(t, []).append(f"{p['name']} {p['version']}")
    out = [
        "SobaPad - THIRD PARTY LICENSES",
        "",
        "SobaPad itself is licensed under GPL-3.0-or-later (see LICENSE).",
        "sobapad.exe contains the following third-party components.",
        "It also contains the Rust standard library (MIT OR Apache-2.0, (c) The Rust Project contributors).",
        "",
        *[f"- {p['name']} {p['version']} | {p['license']} | {p['repository'] or ''}".rstrip(" |") for p in pkgs],
    ]
    for body, users in bodies.items():
        out += ["", RULE, *users, RULE, "", body]
    return "\n".join(out) + "\n"


def main() -> None:
    text = build()
    if "--check" in sys.argv:
        if not OUT.exists() or OUT.read_text("utf-8") != text:
            sys.exit("NG: THIRD_PARTY_LICENSES.txt が古いままです。python scripts/build-licenses.py を実行してください")
        print("OK: THIRD_PARTY_LICENSES.txt は最新です")
        return
    OUT.write_text(text, "utf-8", newline="\n")
    print(f"OK: {OUT} ({len(text):,} 文字)")


if __name__ == "__main__":
    # 日本語を表示できない環境(GitHub Actions など)でも止まらないようにする
    sys.stdout.reconfigure(encoding="utf-8")
    main()
