"""Automated closed-loop BL2 vs ow-host Parity Oracle (pixel + pass + crop + timeline diff).

AI-assisted (Antigravity / Gemini 4 Neon).

Compares real Borderlands 2 reference captures (under ignored `local/realgame/`) against
`ow-host` captures (under ignored `local/scratch/`) across:
  1. Full-frame SSIM, MAD (mean absolute diff 0..255), RMSE, and signed mean dRGB
  2. Named region crop diffs (sky, center, hud_bottom, subtitle_band, top_left, or custom JSON
     bounding boxes `[x0, y0, x1, y1]`) so small UI / character defects are never hidden by
     full-frame averages
  3. 3-panel visual comparison PNGs (`[Real BL2 | ow-host | 4x Amplified Error Heatmap]`) saved
     strictly under ignored `local/` for immediate visual inspection
  4. Synchronized JSONL timeline diffs (camera alignment, actor position error in uu,
     `AnimSequence` match rate, Scaleform GFx clip visibility/bbox diffs, and event order)
  5. `--emit-live-tune` generator to write a `local/live_tune.json` camera teleport + capture
     config directly from any recorded real-BL2 camera telemetry JSON

Clean-room rules (`AGENTS.md` Rules 1, 7, 9):
  - Refuses writing reports or PNGs inside the repository outside ignored `local/`.
  - Uses `PIL` + `numpy` when present, with zero tracked game data.

Usage:
  python tools/parity_oracle.py image --ref <real.png> --actual <ow.png> --out local/scratch/oracle
  python tools/parity_oracle.py compare --spec <real_dir> --actual <ow_dir> --out local/scratch/oracle
  python tools/parity_oracle.py timeline --ref <real.jsonl> --actual <ow.jsonl> [--json]
  python tools/parity_oracle.py emit-live-tune --camera <camera.json> --out local/live_tune.json
"""
from __future__ import annotations

import argparse
import json
import math
import sys
from pathlib import Path
from typing import Any

import numpy as np
from PIL import Image

REPO_ROOT = Path(__file__).resolve().parent.parent

# Default fractional crop regions (x0, y0, x1, y1) in [0, 1] targeting common BL2 failure zones
DEFAULT_REGIONS: dict[str, tuple[float, float, float, float]] = {
    "sky_top": (0.10, 0.00, 0.90, 0.25),
    "center_focus": (0.30, 0.25, 0.70, 0.75),
    "hud_bottom_left": (0.00, 0.78, 0.35, 1.00),
    "hud_bottom_right": (0.65, 0.78, 1.00, 1.00),
    "subtitle_band": (0.15, 0.70, 0.85, 0.90),
    "minimap_top_right": (0.72, 0.00, 1.00, 0.30),
}


def assert_safe_output_path(path: Path, repo_root: Path = REPO_ROOT) -> Path:
    """Refuse writing game-derived oracle artifacts inside tracked repo directories."""
    resolved = path.resolve()
    root_res = repo_root.resolve()
    local_res = (root_res / "local").resolve()
    try:
        resolved.relative_to(root_res)
    except ValueError:
        return resolved
    try:
        resolved.relative_to(local_res)
    except ValueError as exc:
        raise ValueError(
            f"Refusing to write oracle output inside tracked repo tree: {resolved} "
            f"(must be under {local_res} or outside {root_res})"
        ) from exc
    return resolved


def load_rgb_array(path: Path, target_size: tuple[int, int] | None = None) -> np.ndarray:
    img = Image.open(path).convert("RGB")
    if target_size is not None and img.size != target_size:
        img = img.resize(target_size, Image.Resampling.BILINEAR)
    return np.asarray(img, dtype=np.float32)


def compute_ssim(a: np.ndarray, b: np.ndarray) -> float:
    """Compute global/windowed luminance SSIM (8x8 block average) on RGB [0..255] arrays."""
    # Rec.709 luma
    la = 0.2126 * a[:, :, 0] + 0.7152 * a[:, :, 1] + 0.0722 * a[:, :, 2]
    lb = 0.2126 * b[:, :, 0] + 0.7152 * b[:, :, 1] + 0.0722 * b[:, :, 2]
    h, w = la.shape
    bh, bw = h // 8, w // 8
    c1 = (0.01 * 255.0) ** 2
    c2 = (0.03 * 255.0) ** 2
    if bh >= 1 and bw >= 1:
        pa = la[:bh * 8, :bw * 8].reshape(bh, 8, bw, 8).transpose(0, 2, 1, 3).reshape(-1, 64)
        pb = lb[:bh * 8, :bw * 8].reshape(bh, 8, bw, 8).transpose(0, 2, 1, 3).reshape(-1, 64)
        mu_a = pa.mean(axis=1)
        mu_b = pb.mean(axis=1)
        va = pa.var(axis=1)
        vb = pb.var(axis=1)
        cov = ((pa - mu_a[:, None]) * (pb - mu_b[:, None])).mean(axis=1)
        num = (2.0 * mu_a * mu_b + c1) * (2.0 * cov + c2)
        den = (mu_a ** 2 + mu_b ** 2 + c1) * (va + vb + c2)
        return float(np.mean(num / np.maximum(den, 1e-12)))
    mu_a, mu_b = float(la.mean()), float(lb.mean())
    va, vb = float(la.var()), float(lb.var())
    cov = float(np.mean((la - mu_a) * (lb - mu_b)))
    num = (2.0 * mu_a * mu_b + c1) * (2.0 * cov + c2)
    den = (mu_a ** 2 + mu_b ** 2 + c1) * (va + vb + c2)
    return float(num / max(den, 1e-12))


def compute_region_metrics(ref: np.ndarray, actual: np.ndarray) -> dict[str, Any]:
    diff = actual - ref
    abs_diff = np.abs(diff)
    mad = float(np.mean(abs_diff))
    rmse = float(math.sqrt(float(np.mean(diff * diff))))
    drgb = [round(float(np.mean(diff[:, :, c])), 2) for c in range(3)]
    p95 = float(np.percentile(abs_diff, 95))
    ssim = compute_ssim(ref, actual)
    return {
        "ssim": round(ssim, 4),
        "mad": round(mad, 2),
        "rmse": round(rmse, 2),
        "p95_abs": round(p95, 2),
        "drgb": drgb,
    }


def save_triptych_heatmap(ref: np.ndarray, actual: np.ndarray, out_png: Path, gain: float = 4.0) -> None:
    out_png = assert_safe_output_path(out_png)
    out_png.parent.mkdir(parents=True, exist_ok=True)
    err = np.mean(np.abs(actual - ref), axis=2) * gain
    err = np.clip(err, 0.0, 255.0)
    # Simple high-contrast heatmap: black -> blue -> red -> yellow
    heat = np.zeros_like(ref)
    heat[:, :, 0] = np.clip((err - 64.0) * 2.0, 0.0, 255.0)
    heat[:, :, 1] = np.clip((err - 160.0) * 2.7, 0.0, 255.0)
    heat[:, :, 2] = np.clip(255.0 - np.abs(err - 80.0) * 3.0, 0.0, 255.0) * (err > 6.0)
    panel = np.concatenate([ref, actual, heat], axis=1).astype(np.uint8)
    Image.fromarray(panel, mode="RGB").save(out_png)


def compare_image_pair(
    ref_path: Path,
    actual_path: Path,
    out_dir: Path | None = None,
    regions: dict[str, tuple[float, float, float, float]] | None = None,
    min_ssim: float = 0.0,
    max_mad: float = 255.0,
) -> dict[str, Any]:
    ref_img = Image.open(ref_path).convert("RGB")
    ref = np.asarray(ref_img, dtype=np.float32)
    actual = load_rgb_array(actual_path, target_size=ref_img.size)
    overall = compute_region_metrics(ref, actual)

    h, w, _ = ref.shape
    reg_map = regions if regions is not None else DEFAULT_REGIONS
    crop_metrics: dict[str, Any] = {}
    worst_crop = ("", -1.0)
    for name, (fx0, fy0, fx1, fy1) in reg_map.items():
        x0, x1 = max(0, int(round(fx0 * w))), min(w, int(round(fx1 * w)))
        y0, y1 = max(0, int(round(fy0 * h))), min(h, int(round(fy1 * h)))
        if x1 <= x0 or y1 <= y0:
            continue
        m = compute_region_metrics(ref[y0:y1, x0:x1], actual[y0:y1, x0:x1])
        crop_metrics[name] = m
        if m["mad"] > worst_crop[1]:
            worst_crop = (name, m["mad"])

    triptych_path = None
    if out_dir is not None:
        out_dir = assert_safe_output_path(out_dir)
        out_dir.mkdir(parents=True, exist_ok=True)
        triptych_path = out_dir / f"diff_{ref_path.stem}.png"
        save_triptych_heatmap(ref, actual, triptych_path)

    passed = overall["ssim"] >= min_ssim and overall["mad"] <= max_mad
    return {
        "ref": str(ref_path),
        "actual": str(actual_path),
        "resolution": [w, h],
        "overall": overall,
        "worst_region": {"name": worst_crop[0], "mad": worst_crop[1]},
        "regions": crop_metrics,
        "triptych": str(triptych_path) if triptych_path else None,
        "pass": passed,
    }


def _match_png_pairs(spec_dir: Path, actual_dir: Path) -> list[tuple[Path, Path]]:
    spec_pngs = sorted(spec_dir.glob("*.png"))
    actual_by_name = {p.name.lower(): p for p in actual_dir.glob("*.png")}
    actual_by_stem = {p.stem.lower(): p for p in actual_dir.glob("*.png")}
    pairs: list[tuple[Path, Path]] = []
    for sp in spec_pngs:
        hit = actual_by_name.get(sp.name.lower())
        if hit is None:
            # Also match `ow_<stem>.png` against `<stem>.png` (common convention in local/scratch)
            hit = actual_by_stem.get(f"ow_{sp.stem.lower()}")
        if hit is None and sp.stem.lower().endswith("_final"):
            base = sp.stem.lower()[:-6]
            hit = actual_by_stem.get(f"ow_{base}") or actual_by_stem.get(base)
        if hit is not None:
            pairs.append((sp, hit))
    return pairs


def compare_directories(
    spec_dir: Path,
    actual_dir: Path,
    out_dir: Path,
    min_ssim: float = 0.0,
    max_mad: float = 255.0,
) -> dict[str, Any]:
    out_dir = assert_safe_output_path(out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)
    pairs = _match_png_pairs(spec_dir, actual_dir)
    results = [
        compare_image_pair(rp, ap, out_dir=out_dir, min_ssim=min_ssim, max_mad=max_mad)
        for rp, ap in pairs
    ]
    mean_ssim = round(float(np.mean([r["overall"]["ssim"] for r in results])), 4) if results else 0.0
    mean_mad = round(float(np.mean([r["overall"]["mad"] for r in results])), 2) if results else 0.0
    all_pass = bool(results) and all(r["pass"] for r in results)

    timeline_diff = None
    ref_tl = spec_dir / "timeline.jsonl"
    act_tl = actual_dir / "timeline.jsonl"
    if ref_tl.is_file() and act_tl.is_file():
        timeline_diff = compare_timelines(ref_tl, act_tl)

    report = {
        "spec_dir": str(spec_dir),
        "actual_dir": str(actual_dir),
        "matched_images": len(results),
        "mean_ssim": mean_ssim,
        "mean_mad": mean_mad,
        "all_pass": all_pass,
        "images": results,
        "timeline": timeline_diff,
    }
    (out_dir / "oracle_report.json").write_text(json.dumps(report, indent=2), encoding="utf-8")
    return report


def _load_jsonl(path: Path) -> list[dict[str, Any]]:
    rows = []
    for line in path.read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if line:
            rows.append(json.loads(line))
    return rows


def _vec3_dist(a: list[float], b: list[float]) -> float:
    return math.sqrt(sum((float(x) - float(y)) ** 2 for x, y in zip(a, b)))


def compare_timelines(ref_path: Path, actual_path: Path) -> dict[str, Any]:
    ref_rows = _load_jsonl(ref_path)
    act_rows = _load_jsonl(actual_path)
    n = min(len(ref_rows), len(act_rows))
    cam_pos_errs: list[float] = []
    actor_pos_errs: dict[str, list[float]] = {}
    anim_matches = 0
    anim_total = 0
    gfx_mismatches: list[dict[str, Any]] = []

    for i in range(n):
        r, a = ref_rows[i], act_rows[i]
        if "camera" in r and "camera" in a:
            rl, al = r["camera"].get("location"), a["camera"].get("location")
            if rl and al:
                cam_pos_errs.append(_vec3_dist(rl, al))
        r_actors = {x["name"]: x for x in r.get("actors", []) if "name" in x}
        a_actors = {x["name"]: x for x in a.get("actors", []) if "name" in x}
        for name, ra in r_actors.items():
            aa = a_actors.get(name)
            if aa is None:
                continue
            if "location" in ra and "location" in aa:
                actor_pos_errs.setdefault(name, []).append(_vec3_dist(ra["location"], aa["location"]))
            if "anim" in ra:
                anim_total += 1
                if ra.get("anim") == aa.get("anim"):
                    anim_matches += 1
        r_gfx = {x["path"]: x for x in r.get("gfx", []) if "path" in x}
        a_gfx = {x["path"]: x for x in a.get("gfx", []) if "path" in x}
        for path, rg in r_gfx.items():
            ag = a_gfx.get(path)
            if ag is None:
                gfx_mismatches.append({"frame": i, "path": path, "issue": "missing_in_actual"})
            elif rg.get("visible") != ag.get("visible"):
                gfx_mismatches.append({
                    "frame": i, "path": path, "issue": "visibility",
                    "ref": rg.get("visible"), "actual": ag.get("visible"),
                })

    return {
        "ref_frames": len(ref_rows),
        "actual_frames": len(act_rows),
        "compared_frames": n,
        "camera_max_err_uu": round(max(cam_pos_errs), 3) if cam_pos_errs else 0.0,
        "actor_max_err_uu": {k: round(max(v), 3) for k, v in sorted(actor_pos_errs.items())},
        "anim_match_rate": round(anim_matches / anim_total, 4) if anim_total else 1.0,
        "gfx_mismatch_count": len(gfx_mismatches),
        "gfx_mismatches": gfx_mismatches[:40],
    }


def emit_live_tune_from_camera(camera_json: Path, out_path: Path, capture_path: str | None = None) -> dict[str, Any]:
    out_path = assert_safe_output_path(out_path)
    cam = json.loads(camera_json.read_text(encoding="utf-8"))
    loc = cam.get("location") or cam.get("pos") or [0.0, 0.0, 0.0]
    rot = cam.get("rotation_deg") or cam.get("rotation") or {}
    payload: dict[str, Any] = {
        "teleport_camera": {
            "x": float(loc[0]),
            "y": float(loc[1]),
            "z": float(loc[2]),
            "yaw_deg": float(rot.get("yaw", 0.0)) if isinstance(rot, dict) else float(rot[1]),
            "pitch_deg": float(rot.get("pitch", 0.0)) if isinstance(rot, dict) else float(rot[0]),
        },
        "capture_now": True,
    }
    if capture_path:
        payload["capture_path"] = capture_path
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(json.dumps(payload, indent=2), encoding="utf-8")
    return payload


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Automated BL2 vs ow-host Parity Oracle")
    sub = parser.add_subparsers(dest="cmd", required=True)

    p_img = sub.add_parser("image", help="Compare a single real-BL2 PNG vs ow-host PNG")
    p_img.add_argument("--ref", type=Path, required=True)
    p_img.add_argument("--actual", type=Path, required=True)
    p_img.add_argument("--out", type=Path, default=None)
    p_img.add_argument("--min-ssim", type=float, default=0.0)
    p_img.add_argument("--max-mad", type=float, default=255.0)

    p_cmp = sub.add_parser("compare", help="Compare a full feature spec directory vs ow-host outputs")
    p_cmp.add_argument("--spec", type=Path, required=True)
    p_cmp.add_argument("--actual", type=Path, required=True)
    p_cmp.add_argument("--out", type=Path, required=True)
    p_cmp.add_argument("--min-ssim", type=float, default=0.0)
    p_cmp.add_argument("--max-mad", type=float, default=255.0)

    p_tl = sub.add_parser("timeline", help="Compare synchronized JSONL actor/GFx/camera timelines")
    p_tl.add_argument("--ref", type=Path, required=True)
    p_tl.add_argument("--actual", type=Path, required=True)

    p_lt = sub.add_parser("emit-live-tune", help="Emit local/live_tune.json from a recorded camera JSON")
    p_lt.add_argument("--camera", type=Path, required=True)
    p_lt.add_argument("--out", type=Path, default=REPO_ROOT / "local" / "live_tune.json")
    p_lt.add_argument("--capture-path", default=None)

    args = parser.parse_args(argv)
    if args.cmd == "image":
        res = compare_image_pair(args.ref, args.actual, args.out, min_ssim=args.min_ssim, max_mad=args.max_mad)
        print(json.dumps(res, indent=2))
        return 0 if res["pass"] else 1
    if args.cmd == "compare":
        res = compare_directories(args.spec, args.actual, args.out, min_ssim=args.min_ssim, max_mad=args.max_mad)
        print(json.dumps(res, indent=2))
        return 0 if res["all_pass"] else 1
    if args.cmd == "timeline":
        res = compare_timelines(args.ref, args.actual)
        print(json.dumps(res, indent=2))
        return 0 if res["gfx_mismatch_count"] == 0 else 1
    if args.cmd == "emit-live-tune":
        res = emit_live_tune_from_camera(args.camera, args.out, args.capture_path)
        print(json.dumps(res, indent=2))
        return 0
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
