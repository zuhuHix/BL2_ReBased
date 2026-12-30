"""Reusable bl-sdk feature timeline & state probe (run inside Borderlands 2 via openwillow_realgame).

AI-assisted (Antigravity / Gemini 4 Neon).

Captures a single clean JSON snapshot of:
  - Active camera POV (Location, Rotation, FOV)
  - Matching world actors (location, rotation, hidden flag, active AnimSequence name & time)
  - Active GFxMoviePlayer clip visibility/positions/text for requested movie & clip paths
  - Current map name and WorldInfo.TimeSeconds

Local developer use only; outputs belong strictly under ignored `local/realgame/specs/`.
"""
import json


def capture_feature_snapshot(actor_filters=None, gfx_clips=None):
    """Return a JSON-serializable dict of live BL2 camera, actors, and GFx HUD/menu state."""
    pc = get_pc()  # noqa: F821 (provided by openwillow_realgame scope)
    wi = pc.WorldInfo if pc else None
    map_name = wi.GetMapName(True) if wi else ""
    time_sec = float(wi.TimeSeconds) if wi else 0.0

    cam = {}
    if pc and pc.PlayerCamera:
        pov = pc.PlayerCamera.CameraCache.POV
        cam = {
            "location": [float(pov.Location.X), float(pov.Location.Y), float(pov.Location.Z)],
            "rotation_uu": [int(pov.Rotation.Pitch), int(pov.Rotation.Yaw), int(pov.Rotation.Roll)],
            "rotation_deg": {
                "pitch": round(int(pov.Rotation.Pitch) * 360.0 / 65536.0, 4),
                "yaw": round(int(pov.Rotation.Yaw) * 360.0 / 65536.0, 4),
                "roll": round(int(pov.Rotation.Roll) * 360.0 / 65536.0, 4),
            },
            "fov": float(pov.FOV),
        }

    actors_out = []
    filters = [f.lower() for f in (actor_filters or [])]
    if filters:
        for actor in find_all("Engine.Actor"):  # noqa: F821
            p = actor._path_name()
            if p.startswith("Default__") or not any(f in p.lower() for f in filters):
                continue
            anim_name = ""
            anim_time = 0.0
            try:
                mesh = getattr(actor, "Mesh", None)
                if mesh and getattr(mesh, "Animations", None):
                    seq = mesh.Animations.FindAnimNode("None")
                    if seq is None and hasattr(mesh, "AnimSets"):
                        pass
                if mesh and hasattr(mesh, "FindAnimSequence"):
                    for node in getattr(mesh, "AnimNodes", []) or []:
                        if getattr(node, "bPlaying", False) and getattr(node, "AnimSeqName", None):
                            anim_name = str(node.AnimSeqName)
                            anim_time = float(getattr(node, "CurrentTime", 0.0))
                            break
            except Exception:
                pass
            actors_out.append({
                "name": p,
                "class": actor.Class.Name,
                "hidden": bool(getattr(actor, "bHidden", False)),
                "location": [float(actor.Location.X), float(actor.Location.Y), float(actor.Location.Z)],
                "rotation_uu": [int(actor.Rotation.Pitch), int(actor.Rotation.Yaw), int(actor.Rotation.Roll)],
                "anim": anim_name,
                "anim_time": round(anim_time, 4),
            })
            if len(actors_out) >= 64:
                break

    gfx_out = []
    clips = list(gfx_clips or [])
    if clips:
        for movie in find_all("GFxUI.GFxMoviePlayer"):  # noqa: F821
            if not getattr(movie, "bMovieIsOpen", False):
                continue
            mname = movie.Class.Name
            for clip_path in clips:
                try:
                    obj = movie.GetVariableObject(clip_path)
                    if obj is None:
                        continue
                    gfx_out.append({
                        "movie": mname,
                        "path": clip_path,
                        "visible": bool(obj.GetBool("_visible")),
                        "x": round(float(obj.GetFloat("_x")), 2),
                        "y": round(float(obj.GetFloat("_y")), 2),
                        "xscale": round(float(obj.GetFloat("_xscale")), 2),
                        "yscale": round(float(obj.GetFloat("_yscale")), 2),
                        "frame": int(obj.GetFloat("_currentframe")),
                    })
                except Exception:
                    continue

    return {
        "map": map_name,
        "time_sec": round(time_sec, 4),
        "camera": cam,
        "actors": actors_out,
        "gfx": gfx_out,
    }


def record_snapshot_json(out_path, actor_filters=None, gfx_clips=None):
    snap = capture_feature_snapshot(actor_filters=actor_filters, gfx_clips=gfx_clips)
    with open(out_path, "a", encoding="utf-8") as fh:
        fh.write(json.dumps(snap) + "\n")
    print(f"OK frames_appended=1 actors={len(snap['actors'])} gfx={len(snap['gfx'])}")
