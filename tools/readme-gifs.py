"""把 build\\qy-itest\\readme\\<场景>\\<序号>_<毫秒>.png 合成 docs\\images\\<场景>.gif。

用法: python tools\\readme-gifs.py [帧目录] [输出目录]
帧由 crates\\app\\tests\\readme_gif_ui.rs 在沙盒里录制。需要 Pillow。
"""
import sys
from pathlib import Path
from PIL import Image

root = Path(sys.argv[1] if len(sys.argv) > 1 else "build/qy-itest/readme")
out = Path(sys.argv[2] if len(sys.argv) > 2 else "docs/images")
out.mkdir(parents=True, exist_ok=True)
WIDTH = {"popup": 420}  # 其余场景宽 1000
CROP_MAIN = (0, 48, 1672, 1081)  # 去掉标题栏(带"测试模式"字样)和底部的黑边

for scene in sorted(p for p in root.iterdir() if p.is_dir()):
    files = sorted(scene.glob("*.png"))
    if not files:
        continue
    frames, delays = [], []
    for f in files:
        im = Image.open(f).convert("RGB")
        if scene.name != "popup":
            im = im.crop(CROP_MAIN)
        w = WIDTH.get(scene.name, 1000)
        im = im.resize((w, round(im.height * w / im.width)), Image.LANCZOS)
        frames.append(im)
        delays.append(int(f.stem.split("_")[1]))
    pal = [f.quantize(colors=128, method=Image.Quantize.MEDIANCUT, dither=Image.Dither.NONE) for f in frames]
    dest = out / f"{scene.name}.gif"
    pal[0].save(dest, save_all=True, append_images=pal[1:], duration=delays, loop=0, optimize=True, disposal=1)
    print(dest, f"{dest.stat().st_size / 1024:.0f} KB", len(frames), "帧")
