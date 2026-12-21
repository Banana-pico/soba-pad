"""SVG の原本から icon.ico と assets/icon.png を作り直す(絵を変えたときだけ実行する)。

    python scripts/build-icon.py

必要なもの: Pillow、Microsoft Edge(SVG の描画に使う)
"""
import io
import struct
import subprocess
import sys
import tempfile
from pathlib import Path

from PIL import Image

ASSETS = Path(__file__).resolve().parent.parent / "crates" / "sobapad-win" / "assets"
# リポジトリの一覧などで使う PNG。Orca は assets/icon.png を src-tauri/icons/icon.png(旧版のロゴ)より先に探す
REPO_PNG = Path(__file__).resolve().parent.parent / "assets" / "icon.png"
EDGE = Path(r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe")
SMALL = (16, 20, 24)
LARGE = (32, 40, 48, 64, 128, 256)


def render(svg: Path, size: int) -> Image.Image:
    """透過のまま size px で描く"""
    # Edge の子プロセスが少し遅れて終わるため、一時フォルダの削除失敗は無視する
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as tmp:
        page, shot = Path(tmp, "p.html"), Path(tmp, "p.png")
        body = svg.read_text("utf-8").replace("<svg ", f'<svg width="{size}" height="{size}" style="display:block" ', 1)
        page.write_text(f'<!doctype html><meta charset="utf-8"><body style="margin:0">{body}', "utf-8")
        subprocess.run(
            [str(EDGE), "--headless", "--disable-gpu", "--hide-scrollbars", "--force-device-scale-factor=1",
             "--default-background-color=00000000", f"--user-data-dir={Path(tmp, 'profile')}",
             f"--window-size={size},{size}", f"--screenshot={shot}", page.as_uri()],
            check=True, timeout=60, capture_output=True,
        )
        return Image.open(shot).convert("RGBA").copy()


def frame(img: Image.Image) -> bytes:
    """ICO の 1 枚分。256px だけ PNG、ほかは古い読み手でも確実に読める BMP にする"""
    buf = io.BytesIO()
    if img.width == 256:
        img.save(buf, "PNG", optimize=True)
        return buf.getvalue()
    img.save(buf, "ICO", sizes=[img.size], bitmap_format="bmp")
    length, offset = struct.unpack_from("<II", buf.getvalue(), 14)
    return buf.getvalue()[offset : offset + length]


def main() -> None:
    frames = []
    for name, sizes in (("icon-small.svg", SMALL), ("icon.svg", LARGE)):
        master = render(ASSETS / name, 1920 if sizes is SMALL else 1024)
        frames += [(s, frame(master.resize((s, s), Image.Resampling.BOX if sizes is SMALL else Image.Resampling.LANCZOS))) for s in sizes]
    head, body = struct.pack("<HHH", 0, 1, len(frames)), b""
    for size, data in frames:
        head += struct.pack("<BBBBHHII", size % 256, size % 256, 0, 0, 1, 32, len(data), 6 + 16 * len(frames) + len(body))
        body += data
    (ASSETS / "icon.ico").write_bytes(head + body)
    REPO_PNG.parent.mkdir(exist_ok=True)
    render(ASSETS / "icon.svg", 1024).resize((256, 256), Image.Resampling.LANCZOS).save(REPO_PNG, optimize=True)
    print(f"OK: {ASSETS / 'icon.ico'} ({len(head + body):,} bytes)")


if __name__ == "__main__":
    # 日本語を表示できない環境(GitHub Actions など)でも止まらないようにする
    sys.stdout.reconfigure(encoding="utf-8")
    main()
