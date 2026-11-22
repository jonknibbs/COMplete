#!/usr/bin/env python3
"""Real-hardware reference video toolkit for the Game.com emulator.

Turns the real-hardware videos in ``reference/`` (git-ignored) into rectified
200x160 LCD reference frames and compares emulator screenshots against them.
Keyframe definitions and calibrated LCD corners live in ``manifest.json`` next
to this script. See emulator/docs/hardware-reference-videos.md.

Commands (run from anywhere inside the repository, or pass --root):

  sheet    [VIDEO...] [--step S]     contact sheets for browsing a video
  grid     VIDEO TIME [--quad ...]   full-resolution frame with a pixel grid,
                                     used to pick LCD corners for the manifest
  extract  [--id ID...]              rectify every manifest keyframe
  check                              montage of all rectified keyframes
  compare  ID SCREENSHOT [--diff P]  score an emulator screenshot (PPM/PNG)
                                     against a reference keyframe
  calibrate ID SCREENSHOT [--write]  refine a keyframe's corners against an
                                     emulator screenshot of the same screen
  timeline VIDEO --quad ID --start S --end E --emu DUMP
                                     match every video frame to an emulator
                                     frame (gc-cli run --dump-frames) and fit
                                     the relative speed
  activity [VIDEO --quad ID | --emu DUMP] [--roi ...] [--motion]
                                     per-frame change events / scroll speed in a
                                     region, for a video or an emulator dump
  dumpsheet DUMP [--every N]         contact sheet of an emulator frame dump

Requires: python 3.9+, opencv-python, numpy.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path

import cv2
import numpy as np

LCD_W, LCD_H = 200, 160
WORK_SCALE = 4  # rectify at 800x640 before downsampling
# MAME pens (gc_core::system::PENS), RGB.
PENS = [(0x00, 0x00, 0x00), (0x0F, 0x4F, 0x2F), (0x6F, 0x8F, 0x4F), (0x8F, 0xCF, 0x8F), (0xDF, 0xFF, 0x8F)]
# Tracked in git beside this script; the videos and extracted output stay in the ignored reference/ folder.
MANIFEST = Path(__file__).resolve().parent / "manifest.json"


def find_root(start: Path) -> Path:
    for p in [start, *start.parents, *MANIFEST.parents]:
        if (p / "reference").is_dir() and (p / "emulator").is_dir():
            return p
    sys.exit("could not find the repository root containing reference/; pass --root")


def load_manifest(root: Path) -> dict:
    return json.loads(MANIFEST.read_text(encoding="utf-8"))


def out_dir(root: Path, *parts: str) -> Path:
    d = root / "reference" / "extracted"
    for part in parts:
        d = d / part
    d.mkdir(parents=True, exist_ok=True)
    return d


def open_video(root: Path, name: str) -> cv2.VideoCapture:
    path = root / "reference" / (name if name.endswith(".mp4") else name + ".mp4")
    cap = cv2.VideoCapture(str(path))
    if not cap.isOpened():
        sys.exit(f"cannot open {path}")
    return cap


def read_at(cap: cv2.VideoCapture, t: float, count: int = 1) -> list[np.ndarray]:
    fps = cap.get(cv2.CAP_PROP_FPS)
    cap.set(cv2.CAP_PROP_POS_FRAMES, int(round(t * fps)))
    frames = []
    for _ in range(count):
        ok, fr = cap.read()
        if not ok:
            break
        frames.append(fr)
    if not frames:
        sys.exit(f"no frame at t={t}")
    return frames


def rectify(frame: np.ndarray, quad) -> np.ndarray:
    """Warp the LCD quad (TL, TR, BR, BL) to an 800x640 BGR image."""
    w, h = LCD_W * WORK_SCALE, LCD_H * WORK_SCALE
    src = np.float32(quad)
    dst = np.float32([[0, 0], [w - 1, 0], [w - 1, h - 1], [0, h - 1]])
    m = cv2.getPerspectiveTransform(src, dst)
    return cv2.warpPerspective(frame, m, (w, h), flags=cv2.INTER_CUBIC, borderMode=cv2.BORDER_REPLICATE)


def to_lcd_luma(big_bgr: np.ndarray) -> np.ndarray:
    """800x640 rectified BGR -> 200x160 float luma, contrast-normalised to 0..1.

    A median filter removes the touch-screen spacer dots and camera noise
    before area-downsampling to native resolution.
    """
    g = cv2.cvtColor(big_bgr, cv2.COLOR_BGR2GRAY)
    g = cv2.medianBlur(g, 5)
    small = cv2.resize(g, (LCD_W, LCD_H), interpolation=cv2.INTER_AREA).astype(np.float32)
    lo, hi = np.percentile(small, 1), np.percentile(small, 99)
    return np.clip((small - lo) / max(hi - lo, 1.0), 0, 1)


def shade_levels(luma: np.ndarray, k: int = 4) -> list[float]:
    """Cluster centres of the luma histogram (rough estimate of the 4 LCD shades)."""
    data = luma.reshape(-1, 1).astype(np.float32)
    crit = (cv2.TERM_CRITERIA_EPS + cv2.TERM_CRITERIA_MAX_ITER, 50, 1e-4)
    _, _, centres = cv2.kmeans(data, k, None, crit, 5, cv2.KMEANS_PP_CENTERS)
    return sorted(round(float(c), 3) for c in centres.ravel())


def quantise(luma: np.ndarray, levels: list[float]) -> np.ndarray:
    """Map luma to the nearest shade index 0 (darkest) .. 3 (lightest)."""
    c = np.array(levels, dtype=np.float32)
    return np.abs(luma[..., None] - c).argmin(axis=-1).astype(np.uint8)


def keyframes(manifest: dict) -> dict[str, dict]:
    out = {}
    for video in manifest["videos"]:
        for kf in video["keyframes"]:
            out[kf["id"]] = {**kf, "video": video["file"]}
    return out


def parse_quad(text: str):
    v = [float(x) for x in text.split(",")]
    if len(v) != 8:
        sys.exit("quad needs 8 numbers: x0,y0,x1,y1,x2,y2,x3,y3 (TL,TR,BR,BL)")
    return [v[0:2], v[2:4], v[4:6], v[6:8]]


# ---------------------------------------------------------------- commands


def cmd_sheet(root: Path, args) -> None:
    manifest = load_manifest(root)
    names = args.videos or [v["file"] for v in manifest["videos"]]
    d = out_dir(root, "sheets")
    for name in names:
        cap = open_video(root, name)
        fps, n = cap.get(cv2.CAP_PROP_FPS), int(cap.get(cv2.CAP_PROP_FRAME_COUNT))
        tiles = []
        for t in np.arange(0, n / fps, args.step):
            fr = cv2.resize(read_at(cap, float(t))[0], (268, 258))
            cv2.putText(fr, f"{t:.1f}s", (5, 20), cv2.FONT_HERSHEY_SIMPLEX, 0.6, (0, 0, 255), 2)
            tiles.append(fr)
        cols = 8
        rows = (len(tiles) + cols - 1) // cols
        tiles += [np.zeros_like(tiles[0])] * (rows * cols - len(tiles))
        sheet = np.vstack([np.hstack(tiles[r * cols:(r + 1) * cols]) for r in range(rows)])
        path = d / (Path(name).stem + ".jpg")
        cv2.imwrite(str(path), sheet, [cv2.IMWRITE_JPEG_QUALITY, 80])
        print(path)


def cmd_grid(root: Path, args) -> None:
    fr = read_at(open_video(root, args.video), args.time)[0]
    h, w = fr.shape[:2]
    for x in range(0, w, 25):
        colour = (0, 0, 255) if x % 100 == 0 else (255, 0, 0) if x % 50 == 0 else (90, 90, 90)
        cv2.line(fr, (x, 0), (x, h - 1), colour, 1)
        if x % 100 == 0:
            cv2.putText(fr, str(x), (x + 2, 14), cv2.FONT_HERSHEY_SIMPLEX, 0.45, (0, 0, 255), 1)
    for y in range(0, h, 25):
        colour = (0, 0, 255) if y % 100 == 0 else (255, 0, 0) if y % 50 == 0 else (90, 90, 90)
        cv2.line(fr, (0, y), (w - 1, y), colour, 1)
        if y % 100 == 0:
            cv2.putText(fr, str(y), (2, y - 3), cv2.FONT_HERSHEY_SIMPLEX, 0.45, (0, 0, 255), 1)
    if args.quad:
        cv2.polylines(fr, [np.int32(parse_quad(args.quad))], True, (0, 255, 0), 2)
    path = out_dir(root, "grid") / f"{Path(args.video).stem}_{args.time:g}.png"
    cv2.imwrite(str(path), fr)
    print(path)


def extract_one(root: Path, kf: dict) -> dict:
    frames = read_at(open_video(root, kf["video"]), kf["t"], kf.get("avg", 1))
    big = np.mean([rectify(f, kf["quad"]) for f in frames], axis=0).astype(np.uint8)
    luma = to_lcd_luma(big)
    levels = shade_levels(luma)
    q = quantise(luma, levels)
    d = out_dir(root)
    cv2.imwrite(str(d / f"{kf['id']}.png"), (luma * 255).astype(np.uint8))
    cv2.imwrite(str(d / f"{kf['id']}_x4.png"), big)
    pens = np.array([PENS[i] for i in (0, 1, 3, 4)], dtype=np.uint8)[:, ::-1]  # RGB -> BGR
    cv2.imwrite(str(d / f"{kf['id']}_q.png"),
                cv2.resize(pens[q], (LCD_W * 2, LCD_H * 2), interpolation=cv2.INTER_NEAREST))
    return {"id": kf["id"], "levels": levels}


def cmd_extract(root: Path, args) -> None:
    kfs = keyframes(load_manifest(root))
    ids = args.id or list(kfs)
    results = []
    for i in ids:
        if i not in kfs:
            sys.exit(f"unknown keyframe id {i}")
        r = extract_one(root, kfs[i])
        results.append(r)
        print(f"{i:34s} levels={r['levels']}")
    if not args.id:
        (out_dir(root) / "levels.json").write_text(json.dumps(results, indent=2), encoding="utf-8")


def cmd_check(root: Path, args) -> None:
    d = out_dir(root)
    tiles = []
    for i in keyframes(load_manifest(root)):
        img = cv2.imread(str(d / f"{i}.png"))
        if img is None:
            continue
        img = cv2.resize(img, (LCD_W * 2, LCD_H * 2), interpolation=cv2.INTER_NEAREST)
        img = cv2.copyMakeBorder(img, 18, 2, 2, 2, cv2.BORDER_CONSTANT, value=(40, 40, 40))
        cv2.putText(img, i, (4, 13), cv2.FONT_HERSHEY_SIMPLEX, 0.4, (0, 255, 255), 1)
        tiles.append(img)
    if not tiles:
        sys.exit("nothing extracted yet; run `extract` first")
    cols = 5
    rows = (len(tiles) + cols - 1) // cols
    tiles += [np.zeros_like(tiles[0])] * (rows * cols - len(tiles))
    sheet = np.vstack([np.hstack(tiles[r * cols:(r + 1) * cols]) for r in range(rows)])
    path = d / "check.png"
    cv2.imwrite(str(path), sheet)
    print(path)


def load_screenshot(path: Path) -> np.ndarray:
    """Emulator screenshot (PPM/PNG, 200x160 RGB) -> float luma 0..1."""
    img = cv2.imread(str(path), cv2.IMREAD_COLOR)
    if img is None:
        sys.exit(f"cannot read {path}")
    if img.shape[:2] != (LCD_H, LCD_W):
        img = cv2.resize(img, (LCD_W, LCD_H), interpolation=cv2.INTER_AREA)
    g = cv2.cvtColor(img, cv2.COLOR_BGR2GRAY).astype(np.float32)
    lo, hi = g.min(), g.max()
    return (g - lo) / max(hi - lo, 1.0)


def ncc(a: np.ndarray, b: np.ndarray, mask: np.ndarray) -> float:
    a, b = a[mask], b[mask]
    a = a - a.mean()
    b = b - b.mean()
    den = np.sqrt((a * a).sum() * (b * b).sum())
    return float((a * b).sum() / den) if den > 0 else 0.0


def build_mask(kf: dict) -> np.ndarray:
    m = np.ones((LCD_H, LCD_W), bool)
    for x0, y0, x1, y1 in kf.get("mask", []):
        m[y0:y1, x0:x1] = False
    return m


def affine(sx: float, sy: float, dx: float, dy: float) -> np.ndarray:
    return np.float32([[sx, 0, dx + (1 - sx) * LCD_W / 2], [0, sy, dy + (1 - sy) * LCD_H / 2]])


def cmd_compare(root: Path, args) -> None:
    kfs = keyframes(load_manifest(root))
    if args.id not in kfs:
        sys.exit(f"unknown keyframe id {args.id}")
    kf = kfs[args.id]
    ref_path = out_dir(root) / f"{args.id}.png"
    if not ref_path.exists():
        extract_one(root, kf)
    ref = cv2.imread(str(ref_path), cv2.IMREAD_GRAYSCALE).astype(np.float32) / 255
    emu = load_screenshot(Path(args.screenshot))
    mask = build_mask(kf)
    # The video is soft and the corner picks are approximate, so blur both
    # and search a small range of scale/offset for the best alignment.
    ref_b = cv2.GaussianBlur(ref, (0, 0), args.blur)
    emu_b = cv2.GaussianBlur(emu, (0, 0), args.blur)

    def score(sx, sy, dx, dy):
        warped = cv2.warpAffine(emu_b, affine(sx, sy, dx, dy), (LCD_W, LCD_H), borderMode=cv2.BORDER_REPLICATE)
        return ncc(ref_b, warped, mask)

    best = (-2.0, 1.0, 1.0, 0, 0)
    for sx in np.arange(0.92, 1.0801, 0.02):
        for sy in np.arange(0.92, 1.0801, 0.02):
            for dx in range(-args.search, args.search + 1, 2):
                for dy in range(-args.search, args.search + 1, 2):
                    s = score(sx, sy, dx, dy)
                    if s > best[0]:
                        best = (s, sx, sy, dx, dy)
    _, sx, sy, dx0, dy0 = best
    for dx in (dx0 - 1, dx0, dx0 + 1):
        for dy in (dy0 - 1, dy0, dy0 + 1):
            s = score(sx, sy, dx, dy)
            if s > best[0]:
                best = (s, sx, sy, dx, dy)
    s, sx, sy, dx, dy = best
    verdict = "MATCH" if s >= args.threshold else "MISMATCH"
    print(f"{args.id}: ncc={s:.3f} ({verdict}, threshold {args.threshold}) "
          f"scale=({sx:.2f},{sy:.2f}) offset=({dx},{dy})")
    if args.diff:
        emu_w = cv2.warpAffine(emu, affine(sx, sy, dx, dy), (LCD_W, LCD_H), borderMode=cv2.BORDER_REPLICATE)
        diff = np.abs(cv2.GaussianBlur(emu_w, (0, 0), args.blur) - ref_b)
        diff[~mask] = 0
        heat = cv2.applyColorMap((np.clip(diff * 2, 0, 1) * 255).astype(np.uint8), cv2.COLORMAP_INFERNO)
        row = np.hstack([cv2.cvtColor((ref * 255).astype(np.uint8), cv2.COLOR_GRAY2BGR),
                         cv2.cvtColor((emu_w * 255).astype(np.uint8), cv2.COLOR_GRAY2BGR), heat])
        cv2.imwrite(args.diff, cv2.resize(row, (row.shape[1] * 2, row.shape[0] * 2), interpolation=cv2.INTER_NEAREST))
        print(f"diff (reference | emulator | difference) -> {args.diff}")
    sys.exit(0 if s >= args.threshold else 1)


def cmd_calibrate(root: Path, args) -> None:
    """Refine a keyframe's quad so it best matches a known-equivalent emulator screenshot."""
    manifest = load_manifest(root)
    kfs = keyframes(manifest)
    if args.id not in kfs:
        sys.exit(f"unknown keyframe id {args.id}")
    kf = kfs[args.id]
    frames = read_at(open_video(root, kf["video"]), kf["t"], kf.get("avg", 1))
    frame = np.mean(frames, axis=0).astype(np.uint8)
    emu_b = cv2.GaussianBlur(load_screenshot(Path(args.screenshot)), (0, 0), args.blur)
    mask = build_mask(kf)

    def score(q) -> float:
        luma = to_lcd_luma(rectify(frame, q))
        return ncc(cv2.GaussianBlur(luma, (0, 0), args.blur), emu_b, mask)

    quad = [list(map(float, p)) for p in kf["quad"]]
    best = score(quad)
    start = best
    for step in (16, 8, 4, 2, 1):
        improved = True
        while improved:
            improved = False
            for c in range(4):
                for axis in range(2):
                    for sign in (-1, 1):
                        trial = [p[:] for p in quad]
                        trial[c][axis] += sign * step
                        s = score(trial)
                        if s > best + 1e-4:
                            best, quad, improved = s, trial, True
    quad = [[int(round(x)), int(round(y))] for x, y in quad]
    print(f"{args.id}: ncc {start:.3f} -> {best:.3f}")
    print("quad:", json.dumps(quad))
    if args.write:
        targets = set(args.apply or []) | {args.id}
        if args.same_shot:
            targets |= {k for k, v in kfs.items() if v["video"] == kf["video"] and v["quad"] == kf["quad"]}
        write_quads(root, targets, quad)


def write_quads(root: Path, ids: set[str], quad) -> None:
    """Replace the quad of each keyframe id in place, preserving the manifest's hand formatting."""
    path = MANIFEST
    text = path.read_text(encoding="utf-8")
    new_quad = "[" + ",".join(f"[{x},{y}]" for x, y in quad) + "]"
    for kid in sorted(ids):
        pat = re.compile(r'("id":\s*"' + re.escape(kid) + r'".*?"quad":\s*)\[\s*\[.*?\]\s*\]', re.S)
        text, n = pat.subn(lambda m: m.group(1) + new_quad, text, count=1)
        print(f"{'updated' if n else 'NOT FOUND'} {kid}")
    json.loads(text)
    path.write_text(text, encoding="utf-8")


PEN_LUMA = np.float32([0.299 * r + 0.587 * g + 0.114 * b for r, g, b in PENS]) / 255
EMU_HZ = 59.732155  # gc_core::system refresh rate (MAME)


def load_frame_dump(path: Path, first: int) -> tuple[np.ndarray, int]:
    """gc-cli --dump-frames file -> (n,160,200) float luma, and the frame number of record 0."""
    raw = np.fromfile(str(path), np.uint8)
    n = raw.size // (LCD_W * LCD_H)
    if n == 0:
        sys.exit(f"{path}: no frames")
    pens = raw[: n * LCD_W * LCD_H].reshape(n, LCD_H, LCD_W)
    return PEN_LUMA[np.minimum(pens, len(PENS) - 1)], first + 1


def video_lcd_frames(root: Path, video: str, quad, start: float, end: float):
    """Rectified 200x160 luma for every decoded frame in [start, end), with presentation times."""
    cap = open_video(root, video)
    cap.set(cv2.CAP_PROP_POS_MSEC, start * 1000)
    times, frames = [], []
    while True:
        ok, fr = cap.read()
        if not ok:
            break
        t = cap.get(cv2.CAP_PROP_POS_MSEC) / 1000
        if t >= end:
            break
        if t >= start:
            times.append(t)
            frames.append(to_lcd_luma(rectify(fr, quad)))
    if not frames:
        sys.exit("no video frames in range")
    return np.array(times), np.stack(frames)


def unit_rows(frames: np.ndarray, mask: np.ndarray, blur: float) -> np.ndarray:
    """Blur, mask, zero-mean and L2-normalise each frame so a dot product is the NCC."""
    out = np.stack([cv2.GaussianBlur(f.astype(np.float32), (0, 0), blur)[mask] for f in frames])
    out -= out.mean(axis=1, keepdims=True)
    norm = np.linalg.norm(out, axis=1, keepdims=True)
    return out / np.maximum(norm, 1e-6)


def best_affine(ref: np.ndarray, emu: np.ndarray, mask: np.ndarray, blur: float, search: int = 8):
    ref_b = cv2.GaussianBlur(ref, (0, 0), blur)
    emu_b = cv2.GaussianBlur(emu, (0, 0), blur)
    best = (-2.0, 1.0, 1.0, 0, 0)
    for sx in np.arange(0.92, 1.0801, 0.02):
        for sy in np.arange(0.92, 1.0801, 0.02):
            for dx in range(-search, search + 1):
                for dy in range(-search, search + 1, 2):
                    w = cv2.warpAffine(emu_b, affine(sx, sy, dx, dy), (LCD_W, LCD_H), borderMode=cv2.BORDER_REPLICATE)
                    s = ncc(ref_b, w, mask)
                    if s > best[0]:
                        best = (s, sx, sy, dx, dy)
    return best


def monotonic_path(score: np.ndarray) -> np.ndarray:
    """Highest-scoring non-decreasing assignment of emulator frames to video frames."""
    v, e = score.shape
    acc = np.empty_like(score)
    back = np.empty((v, e), np.int64)
    acc[0] = score[0]
    for i in range(1, v):
        run_idx = np.maximum.accumulate(np.where(acc[i - 1] == np.maximum.accumulate(acc[i - 1]), np.arange(e), 0))
        acc[i] = score[i] + acc[i - 1][run_idx]
        back[i] = run_idx
    path = np.empty(v, np.int64)
    path[-1] = int(acc[-1].argmax())
    for i in range(v - 1, 0, -1):
        path[i - 1] = back[i][path[i]]
    return path


def cmd_timeline(root: Path, args) -> None:
    kfs = keyframes(load_manifest(root))
    kf = kfs[args.quad] if args.quad in kfs else {"quad": parse_quad(args.quad)}
    mask = build_mask(kf)
    times, vid = video_lcd_frames(root, args.video, kf["quad"], args.start, args.end)
    emu, emu0 = load_frame_dump(Path(args.emu), args.emu_from)
    if args.emu_range:
        lo, hi = args.emu_range
        emu = emu[max(lo - emu0, 0): hi - emu0 + 1]
        emu0 = max(lo, emu0)

    # Geometric alignment: prefer the keyframe's known emulator-equivalent frame (manifest
    # "emulator.frames"); otherwise find one confident pair with a heavily blurred, unaligned pass.
    hint = kf.get("emulator", {}).get("frames")
    if args.align:
        a_t, a_f = args.align
    elif hint and emu0 <= hint < emu0 + len(emu) and "t" in kf:
        a_t, a_f = kf["t"], hint
    else:
        a_t = a_f = None
    if a_t is not None:
        ref_frames = read_at(open_video(root, args.video), a_t, kf.get("avg", 1))
        ref = to_lcd_luma(rectify(np.mean(ref_frames, axis=0).astype(np.uint8), kf["quad"]))
        s0, sx, sy, dx, dy = best_affine(ref, emu[int(a_f) - emu0], mask, args.blur)
        how = f"t={a_t:.2f}/frame {int(a_f)}"
    else:
        rough = unit_rows(vid, mask, 3.0) @ unit_rows(emu, mask, 3.0).T
        vi, ei = np.unravel_index(int(rough.argmax()), rough.shape)
        s0, sx, sy, dx, dy = best_affine(vid[vi], emu[ei], mask, args.blur)
        how = f"t={times[vi]:.2f}/frame {emu0 + ei} (auto)"
    m = affine(sx, sy, dx, dy)
    emu_w = np.stack([cv2.warpAffine(f, m, (LCD_W, LCD_H), borderMode=cv2.BORDER_REPLICATE) for f in emu])
    print(f"{len(times)} video frames {times[0]:.2f}-{times[-1]:.2f} s vs {len(emu)} emulator frames "
          f"{emu0}-{emu0 + len(emu) - 1}; aligned on {how} "
          f"(ncc {s0:.3f}, scale {sx:.2f},{sy:.2f} offset {dx},{dy})")

    score_f = unit_rows(vid, mask, args.blur) @ unit_rows(emu_w, mask, args.blur).T
    # Collapse runs of identical emulator frames into "screens": the BIOS and many games
    # redraw only every few frames, so timing is measured from screen onsets.
    flat = emu.reshape(len(emu), -1)
    starts = np.flatnonzero(np.r_[True, np.any(flat[1:] != flat[:-1], axis=1)])
    ends = np.r_[starts[1:], len(emu)] - 1
    score = score_f[:, starts]
    path = monotonic_path(score)
    best = score[np.arange(len(times)), path]
    frames = emu0 + starts[path]

    # Onset = first video frame showing a new emulator screen with a confident match.
    onsets = []
    for i in range(1, len(times)):
        if path[i] != path[i - 1] and best[i] >= args.min_ncc:
            margin = best[i] - score[i, path[i - 1]]
            if margin >= args.tie:
                onsets.append((times[i], emu0 + starts[path[i]], emu0 + ends[path[i]], best[i], margin))
    sharp = np.isin(times, [o[0] for o in onsets])

    out = Path(args.csv) if args.csv else out_dir(root, "timeline") / f"{Path(args.video).stem}_{args.start:g}.csv"
    with open(out, "w", encoding="utf-8") as f:
        f.write("video_s,emu_frame,emu_hold_end,ncc\n")
        for t, p, s in zip(times, path, best):
            f.write(f"{t:.4f},{emu0 + starts[p]},{emu0 + ends[p]},{s:.3f}\n")
    ev_path = out.with_name(out.stem + "_onsets.csv")
    with open(ev_path, "w", encoding="utf-8") as f:
        f.write("video_s,emu_frame,emu_hold_end,ncc,margin\n")
        for t, a, b, s, mg in onsets:
            f.write(f"{t:.4f},{a},{b},{s:.3f},{mg:.3f}\n")
    holds = np.diff(starts)
    print("screen map (emulator screen -> video interval it matches best):")
    i = 0
    while i < len(times):
        j = i
        while j + 1 < len(times) and path[j + 1] == path[i]:
            j += 1
        a, b = emu0 + starts[path[i]], emu0 + ends[path[i]]
        print(f"  frames {a:5d}-{b:<5d} ({b - a + 1:3d} f)  video {times[i]:7.3f}-{times[j]:7.3f} s  "
              f"ncc {best[i:j + 1].max():.2f}")
        i = j + 1
    print(f"emulator: {len(starts)} distinct screens, median hold {np.median(holds) if len(holds) else 0:.0f} frames "
          f"({EMU_HZ / max(np.median(holds), 1) if len(holds) else 0:.1f} screen updates/s)")

    summary = {"video": args.video, "start": args.start, "end": args.end, "onsets": len(onsets)}
    if len(onsets) >= 3:
        t = np.array([o[0] for o in onsets])
        fr = np.array([o[1] for o in onsets], float)
        slopes = [(fr[j] - fr[i]) / (t[j] - t[i]) for i in range(len(t)) for j in range(i + 1, len(t))
                  if t[j] - t[i] > 0.5]
        slope = float(np.median(slopes)) if slopes else float("nan")
        icpt = float(np.median(fr - slope * t))
        resid = fr - (icpt + slope * t)
        lag = float(np.median(fr - EMU_HZ * t))
        summary.update(frames_per_s=round(slope, 2), speed_vs_hw=round(slope / EMU_HZ, 4),
                       resid_frames_mad=round(float(np.median(np.abs(resid))), 2),
                       emu_frame_at_video_0=round(lag, 1))
        print(f"fit: {slope:.2f} emulator frames per video second = {slope / EMU_HZ:.3f}x real speed "
              f"(1.000 = identical); median |residual| {np.median(np.abs(resid)):.1f} frames over {len(onsets)} onsets")
        print("onsets (video s -> emulator frame, residual vs 59.73 f/s line):")
        for (tt, a, b, s, mg) in onsets:
            print(f"  {tt:7.3f} s  frame {a:5d}-{b:<5d} ncc {s:.2f}  {a - (lag + EMU_HZ * tt):+6.1f}")
        if args.plot:
            plot_timeline(Path(args.plot), times, frames, best, sharp, slope, icpt)
    else:
        print("too few confident screen onsets to fit a rate")
    print(json.dumps(summary))
    print(out)


def plot_timeline(path: Path, times, frames, best, sharp, slope, icpt) -> None:
    w, h, pad = 900, 500, 50
    img = np.full((h, w, 3), 255, np.uint8)
    t0, t1 = float(times[0]), float(times[-1])
    f0, f1 = float(frames.min()), float(frames.max()) + 1

    def pt(t, f):
        return (int(pad + (t - t0) / max(t1 - t0, 1e-6) * (w - 2 * pad)),
                int(h - pad - (f - f0) / max(f1 - f0, 1e-6) * (h - 2 * pad)))

    cv2.line(img, pt(t0, icpt + slope * t0), pt(t1, icpt + slope * t1), (0, 160, 0), 1)
    ideal_icpt = icpt + slope * (t0 + t1) / 2 - EMU_HZ * (t0 + t1) / 2
    cv2.line(img, pt(t0, ideal_icpt + EMU_HZ * t0), pt(t1, ideal_icpt + EMU_HZ * t1), (200, 200, 200), 1)
    for t, f, s, sh in zip(times, frames, best, sharp):
        cv2.circle(img, pt(t, f), 3 if sh else 2, (0, 0, 220) if sh else (180, 140, 140), -1)
    cv2.putText(img, f"video {t0:.1f}-{t1:.1f} s", (pad, h - 15), cv2.FONT_HERSHEY_SIMPLEX, 0.5, (0, 0, 0), 1)
    cv2.putText(img, f"emu frames {int(f0)}-{int(f1)}  fit {slope:.2f} f/s ({slope / EMU_HZ:.3f}x)  grey = 59.73 f/s",
                (pad, 30), cv2.FONT_HERSHEY_SIMPLEX, 0.5, (0, 0, 0), 1)
    cv2.imwrite(str(path), img)
    print(f"plot -> {path}")


def cmd_activity(root: Path, args) -> None:
    """Per-frame change (and optional motion) inside an LCD region, for a video or an emulator dump.

    Video: time = presentation timestamp. Emulator dump: time = frame / 59.732 Hz, so
    event intervals and speeds from both sources are directly comparable.
    """
    if args.emu:
        lumas, first = load_frame_dump(Path(args.emu), args.emu_from)
        times = (first + np.arange(len(lumas))) / EMU_HZ
        lo = args.start * EMU_HZ if args.start else 0
        hi = args.end * EMU_HZ if args.end else float("inf")
        sel = (times * EMU_HZ >= lo) & (times * EMU_HZ < hi)
        times, lumas = times[sel], lumas[sel] * 255
        source, rate = f"{Path(args.emu).name} (emulator)", EMU_HZ
    else:
        if not args.quad:
            sys.exit("--quad is required for a video")
        kfs = keyframes(load_manifest(root))
        quad = kfs[args.quad]["quad"] if args.quad in kfs else parse_quad(args.quad)
        times, lumas = [], []
        cap = open_video(root, args.video)
        cap.set(cv2.CAP_PROP_POS_MSEC, args.start * 1000)
        while True:
            ok, fr = cap.read()
            if not ok:
                break
            t = cap.get(cv2.CAP_PROP_POS_MSEC) / 1000
            if args.end and t >= args.end:
                break
            g = cv2.cvtColor(rectify(fr, quad), cv2.COLOR_BGR2GRAY)
            lumas.append(cv2.resize(cv2.medianBlur(g, 5), (LCD_W, LCD_H), interpolation=cv2.INTER_AREA))
            times.append(t)
        times, lumas = np.array(times), np.stack(lumas).astype(np.float32)
        source, rate = args.video, cap.get(cv2.CAP_PROP_FPS)
    x0, y0, x1, y1 = args.roi if args.roi else (0, 0, LCD_W, LCD_H)
    roi = lumas[:, y0:y1, x0:x1]

    rows = []
    for i in range(len(times)):
        d = float(np.abs(roi[i] - roi[i - 1]).mean()) if i else 0.0
        dx = dy = 0.0
        if args.motion and i:
            a = cv2.GaussianBlur(roi[i - 1], (0, 0), 1.0)
            b = cv2.GaussianBlur(roi[i], (0, 0), 1.0)
            (dx, dy), _ = cv2.phaseCorrelate(a, b, cv2.createHanningWindow(a.shape[::-1], cv2.CV_32F))
        rows.append((times[i], float(roi[i].mean()), d, dx, dy))
    out = Path(args.csv) if args.csv else out_dir(root, "activity") / f"{Path(args.emu or args.video).stem}_{args.start:g}.csv"
    with open(out, "w", encoding="utf-8") as f:
        f.write("time_s,mean_luma,mean_abs_change,dx,dy\n")
        for t, m, d, dx, dy in rows:
            f.write(f"{t:.4f},{m:.2f},{d:.3f},{dx:.3f},{dy:.3f}\n")

    changes = np.array([r[2] for r in rows[1:]])
    print(f"{source}: {len(rows)} frames @ {rate:.2f}/s, roi {x0},{y0}-{x1},{y1}")
    if len(changes):
        thr = args.threshold if args.threshold else (0.0 if args.emu else max(float(np.median(changes)) * 3, 0.5))
        hit = changes > thr
        # Merge consecutive above-threshold frames (a change blended over two video frames is one event).
        ev = [rows[i + 1][0] for i in range(len(hit)) if hit[i] and (i == 0 or not hit[i - 1])]
        print(f"median change {np.median(changes):.3f}; {len(ev)} change events above {thr:.2f}")
        if len(ev) > 1:
            gaps = np.diff(ev)
            print(f"event interval: median {np.median(gaps) * 1000:.0f} ms = {np.median(gaps) * EMU_HZ:.1f} frames, "
                  f"mean {gaps.mean() * 1000:.0f} ms = {gaps.mean() * EMU_HZ:.1f} frames over {len(gaps)} intervals "
                  f"(first {ev[0]:.3f} s, last {ev[-1]:.3f} s)")
    if args.motion and len(rows) > 2:
        dur = rows[-1][0] - rows[0][0]
        sx = sum(r[3] for r in rows[1:])
        sy = sum(r[4] for r in rows[1:])
        print(f"motion: net shift ({sx:+.1f}, {sy:+.1f}) LCD px over {dur:.2f} s = "
              f"({sx / dur:+.1f}, {sy / dur:+.1f}) px/s")
    print(out)


def cmd_dumpsheet(root: Path, args) -> None:
    """Contact sheet of an emulator --dump-frames file, for finding scenes and input timings."""
    lumas, first = load_frame_dump(Path(args.dump), args.emu_from)
    idx = range(0, len(lumas), args.every) if not args.frames else [f - first for f in args.frames]
    tiles = []
    for i in idx:
        if not 0 <= i < len(lumas):
            continue
        t = cv2.cvtColor((lumas[i] * 255).astype(np.uint8), cv2.COLOR_GRAY2BGR)
        t = cv2.copyMakeBorder(t, 14, 0, 0, 2, cv2.BORDER_CONSTANT, value=(40, 40, 40))
        cv2.putText(t, f"f{first + i}", (2, 11), cv2.FONT_HERSHEY_SIMPLEX, 0.4, (0, 255, 255), 1)
        tiles.append(t)
    if not tiles:
        sys.exit("no frames selected")
    cols = min(args.cols, len(tiles))
    while len(tiles) % cols:
        tiles.append(np.zeros_like(tiles[0]))
    sheet = np.vstack([np.hstack(tiles[r * cols:(r + 1) * cols]) for r in range(len(tiles) // cols)])
    out = Path(args.out) if args.out else out_dir(root, "sheets") / f"{Path(args.dump).stem}.png"
    cv2.imwrite(str(out), sheet)
    print(out)


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--root", type=Path, help="repository root (default: auto-detect)")
    sub = ap.add_subparsers(dest="cmd", required=True)

    p = sub.add_parser("sheet", help="contact sheets")
    p.add_argument("videos", nargs="*")
    p.add_argument("--step", type=float, default=1.0)

    p = sub.add_parser("grid", help="gridded frame for picking LCD corners")
    p.add_argument("video")
    p.add_argument("time", type=float)
    p.add_argument("--quad", help="overlay a candidate quad x0,y0,...,x3,y3 (TL,TR,BR,BL)")

    p = sub.add_parser("extract", help="rectify manifest keyframes")
    p.add_argument("--id", nargs="*")

    sub.add_parser("check", help="montage of extracted keyframes")

    p = sub.add_parser("compare", help="score an emulator screenshot against a keyframe")
    p.add_argument("id")
    p.add_argument("screenshot")
    p.add_argument("--diff", help="write a reference|emulator|difference PNG")
    p.add_argument("--blur", type=float, default=1.2)
    p.add_argument("--search", type=int, default=8, help="max offset in LCD pixels")
    p.add_argument("--threshold", type=float, default=0.6)

    p = sub.add_parser("calibrate", help="refine a keyframe quad against a matching emulator screenshot")
    p.add_argument("id")
    p.add_argument("screenshot")
    p.add_argument("--blur", type=float, default=1.2)
    p.add_argument("--write", action="store_true", help="store the refined quad in manifest.json")
    p.add_argument("--same-shot", action="store_true",
                   help="with --write, also update keyframes in the same video that share the old quad")
    p.add_argument("--apply", nargs="*", help="with --write, also update these keyframe ids")

    p = sub.add_parser("timeline", help="frame-by-frame video vs emulator timing alignment")
    p.add_argument("video")
    p.add_argument("--quad", required=True, help="keyframe id to borrow corners/mask from, or 8 numbers")
    p.add_argument("--start", type=float, required=True, help="video seconds")
    p.add_argument("--end", type=float, required=True)
    p.add_argument("--emu", required=True, help="gc-cli run --dump-frames file")
    p.add_argument("--emu-from", type=int, default=0, help="the --dump-from value used for the dump")
    p.add_argument("--emu-range", type=int, nargs=2, metavar=("FIRST", "LAST"),
                   help="restrict matching to these emulator frames")
    p.add_argument("--align", type=float, nargs=2, metavar=("VIDEO_S", "EMU_FRAME"),
                   help="video time and emulator frame showing the same screen, for geometric alignment "
                        "(default: the --quad keyframe's emulator.frames hint, else automatic)")
    p.add_argument("--blur", type=float, default=1.5)
    p.add_argument("--tie", type=float, default=0.01,
                   help="min ncc gain over the previous screen for an onset to count")
    p.add_argument("--min-ncc", type=float, default=0.5)
    p.add_argument("--csv")
    p.add_argument("--plot")

    p = sub.add_parser("activity", help="per-frame change/motion in an LCD region (video or emulator dump)")
    p.add_argument("video", nargs="?", help="video name (omit with --emu)")
    p.add_argument("--quad", help="keyframe id to borrow corners from, or 8 numbers (video only)")
    p.add_argument("--emu", help="analyse a gc-cli --dump-frames file instead of a video")
    p.add_argument("--emu-from", type=int, default=0, help="the --dump-from value used for the dump")
    p.add_argument("--start", type=float, default=0.0, help="seconds (emulator: frame / 59.732)")
    p.add_argument("--end", type=float)
    p.add_argument("--roi", type=int, nargs=4, metavar=("X0", "Y0", "X1", "Y1"),
                   help="region in 200x160 LCD pixels, e.g. a timer or one sprite's area")
    p.add_argument("--motion", action="store_true", help="also measure scroll/motion via phase correlation")
    p.add_argument("--threshold", type=float, help="change threshold for events (default: auto / any change)")
    p.add_argument("--csv")

    p = sub.add_parser("dumpsheet", help="contact sheet of an emulator frame dump")
    p.add_argument("dump")
    p.add_argument("--emu-from", type=int, default=0)
    p.add_argument("--every", type=int, default=30)
    p.add_argument("--frames", type=int, nargs="*", help="specific frame numbers instead of --every")
    p.add_argument("--cols", type=int, default=8)
    p.add_argument("--out")

    args = ap.parse_args()
    root = args.root or find_root(Path.cwd())
    {"sheet": cmd_sheet, "grid": cmd_grid, "extract": cmd_extract, "check": cmd_check,
     "compare": cmd_compare, "calibrate": cmd_calibrate, "timeline": cmd_timeline,
     "activity": cmd_activity, "dumpsheet": cmd_dumpsheet}[args.cmd](root, args)


if __name__ == "__main__":
    main()
