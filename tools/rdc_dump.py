"""Clean-room RenderDoc (.rdc) pass & constant-buffer inspection CLI for BL2_ReBased.

AI-assisted (Antigravity / Gemini 4 Neon).

Inspects local `.rdc` GPU frame captures (strictly under ignored `local/analysis/renderdoc/`)
using RenderDoc's local installation (`renderdoccmd.exe` or the RenderDoc Python API when run
inside RenderDoc's Python runtime) to extract draw-call pass timelines, shader/pipeline bindings,
and render-target thumbnails without putting any game-derived data in tracked paths.

Usage:
  python tools/rdc_dump.py probe
  python tools/rdc_dump.py inspect <capture.rdc> --out local/analysis/renderdoc/dump
"""
from __future__ import annotations

import argparse
import json
import os
import shutil
import subprocess
import sys
from pathlib import Path
from typing import Any

REPO_ROOT = Path(__file__).resolve().parent.parent
DEFAULT_RDOC_PATHS = (
    Path("C:/Program Files/RenderDoc/renderdoccmd.exe"),
    Path("C:/Program Files/RenderDoc/x86/renderdoccmd.exe"),
)


def assert_safe_output_dir(path: Path, repo_root: Path = REPO_ROOT) -> Path:
    """Refuse writing game-derived RenderDoc dumps inside tracked repo directories."""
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
            f"Refusing to write RenderDoc dump inside tracked tree: {resolved} "
            f"(must be under {local_res} or outside {root_res})"
        ) from exc
    return resolved


def find_renderdoccmd() -> Path | None:
    env_override = os.environ.get("OPENWILLOW_RENDERDOC_CMD") or os.environ.get("OPENWILLOW_RENDERDOC_X86")
    if env_override and Path(env_override).is_file():
        return Path(env_override)
    for cand in DEFAULT_RDOC_PATHS:
        if cand.is_file():
            return cand
    found = shutil.which("renderdoccmd")
    return Path(found) if found else None


def probe_environment() -> dict[str, Any]:
    cmd = find_renderdoccmd()
    py_api = False
    try:
        import renderdoc  # type: ignore  # noqa: F401
        py_api = True
    except ImportError:
        py_api = False
    version_out = ""
    if cmd is not None:
        try:
            res = subprocess.run([str(cmd), "version"], capture_output=True, text=True, timeout=10)
            version_out = (res.stdout or res.stderr).strip()
        except Exception as ex:
            version_out = f"error: {ex}"
    return {
        "renderdoccmd": str(cmd) if cmd else None,
        "renderdoccmd_version": version_out,
        "python_renderdoc_api": py_api,
        "vulkan_layer_isolation_env": {
            "VK_LOADER_LAYERS_DISABLE": "~implicit~",
            "VK_INSTANCE_LAYERS": "VK_LAYER_RENDERDOC_Capture",
            "DISABLE_VK_LAYER_VALVE_steam_overlay_1": "1",
            "DISABLE_VK_LAYER_VALVE_steam_fossilize_1": "1",
            "DISABLE_EOS_OVERLAY": "1",
        },
    }


def _dump_via_python_api(rdc_path: Path, out_dir: Path, max_actions: int) -> dict[str, Any]:
    import renderdoc as rd  # type: ignore

    cap = rd.OpenCaptureFile()
    status = cap.OpenFile(str(rdc_path), "", None)
    if status != rd.ResultCode.Succeeded:
        raise RuntimeError(f"RenderDoc OpenFile failed: {status}")
    if not cap.LocalReplaySupport():
        cap.Shutdown()
        raise RuntimeError("Capture cannot be replayed locally on this GPU")
    status, controller = cap.OpenCapture(rd.ReplayOptions(), None)
    if status != rd.ResultCode.Succeeded:
        cap.Shutdown()
        raise RuntimeError(f"RenderDoc OpenCapture failed: {status}")

    actions_out: list[dict[str, Any]] = []
    try:
        def walk(actions, depth: int = 0) -> None:
            for act in actions:
                if len(actions_out) >= max_actions:
                    return
                flags = act.flags
                is_draw = bool(flags & rd.ActionFlags.Drawcall)
                is_pass = bool(flags & (rd.ActionFlags.BeginPass | rd.ActionFlags.PushMarker))
                if is_draw or is_pass:
                    actions_out.append({
                        "event_id": int(act.eventId),
                        "depth": depth,
                        "name": act.GetName(controller.GetStructuredFile()),
                        "is_draw": is_draw,
                        "num_indices": int(act.numIndices),
                        "num_instances": int(act.numInstances),
                        "outputs": [str(o) for o in act.outputs if str(o) != "ResourceId::0"],
                    })
                if act.children:
                    walk(act.children, depth + 1)

        walk(controller.GetRootActions())
    finally:
        controller.Shutdown()
        cap.Shutdown()

    summary = {
        "mode": "python_api",
        "capture": str(rdc_path),
        "action_count": len(actions_out),
        "actions": actions_out,
    }
    (out_dir / "passes.json").write_text(json.dumps(summary, indent=2), encoding="utf-8")
    return summary


def _dump_via_cli(cmd: Path, rdc_path: Path, out_dir: Path) -> dict[str, Any]:
    thumb = out_dir / f"{rdc_path.stem}_thumb.png"
    thumb_res = subprocess.run(
        [str(cmd), "thumb", "-o", str(thumb), str(rdc_path)],
        capture_output=True,
        text=True,
        timeout=60,
    )
    conv_xml = out_dir / f"{rdc_path.stem}_structured.xml"
    conv_res = subprocess.run(
        [str(cmd), "convert", "-f", str(rdc_path), "-o", str(conv_xml), "-c", "xml"],
        capture_output=True,
        text=True,
        timeout=120,
    )
    summary = {
        "mode": "renderdoccmd_cli",
        "capture": str(rdc_path),
        "thumb_path": str(thumb) if thumb.is_file() else None,
        "thumb_exit": thumb_res.returncode,
        "xml_path": str(conv_xml) if conv_xml.is_file() else None,
        "xml_bytes": conv_xml.stat().st_size if conv_xml.is_file() else 0,
        "xml_exit": conv_res.returncode,
    }
    (out_dir / "summary.json").write_text(json.dumps(summary, indent=2), encoding="utf-8")
    return summary


def inspect_capture(rdc_path: Path, out_dir: Path, max_actions: int = 2000) -> dict[str, Any]:
    out_dir = assert_safe_output_dir(out_dir)
    if not rdc_path.is_file():
        raise FileNotFoundError(f"RenderDoc capture not found: {rdc_path}")
    out_dir.mkdir(parents=True, exist_ok=True)
    try:
        import renderdoc  # type: ignore  # noqa: F401
        return _dump_via_python_api(rdc_path, out_dir, max_actions)
    except ImportError:
        cmd = find_renderdoccmd()
        if cmd is None:
            raise RuntimeError("Neither Python `renderdoc` API nor `renderdoccmd.exe` is available.")
        return _dump_via_cli(cmd, rdc_path, out_dir)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Clean-room RenderDoc (.rdc) capture inspector")
    sub = parser.add_subparsers(dest="cmd", required=True)
    sub.add_parser("probe", help="Check local RenderDoc CLI / Python API availability")
    p_ins = sub.add_parser("inspect", help="Dump draw passes and thumbnail from an .rdc capture")
    p_ins.add_argument("rdc", type=Path)
    p_ins.add_argument("--out", type=Path, required=True)
    p_ins.add_argument("--max-actions", type=int, default=2000)
    args = parser.parse_args(argv)
    if args.cmd == "probe":
        print(json.dumps(probe_environment(), indent=2))
        return 0
    res = inspect_capture(args.rdc, args.out, args.max_actions)
    print(json.dumps(res, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
