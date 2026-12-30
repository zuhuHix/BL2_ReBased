"""Synthetic unit tests for tools/parity_oracle.py and tools/rdc_dump.py (zero game data).

AI-assisted (Antigravity / Gemini 4 Neon).
"""
import json
import pathlib
import sys
import tempfile
import unittest

import numpy as np
from PIL import Image

ROOT = pathlib.Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "tools"))
import parity_oracle as po  # noqa: E402
import rdc_dump as rd  # noqa: E402


class ParityOracleTests(unittest.TestCase):
    def test_safe_output_guards_refuse_tracked_paths(self):
        with self.assertRaises(ValueError):
            po.assert_safe_output_path(ROOT / "docs" / "bad.png")
        with self.assertRaises(ValueError):
            rd.assert_safe_output_dir(ROOT / "crates" / "bad_rdc")

    def test_image_compare_identical_and_divergent_regions(self):
        with tempfile.TemporaryDirectory() as td:
            d = pathlib.Path(td)
            arr = np.zeros((64, 64, 3), dtype=np.uint8)
            arr[:, :, 1] = 120
            ref_p = d / "ref.png"
            same_p = d / "same.png"
            diff_p = d / "diff.png"
            Image.fromarray(arr).save(ref_p)
            Image.fromarray(arr).save(same_p)

            arr2 = arr.copy()
            # Brighten only the top sky region (rows 0..16)
            arr2[0:16, 6:58, 0] = 240
            Image.fromarray(arr2).save(diff_p)

            res_same = po.compare_image_pair(ref_p, same_p, out_dir=d / "out1", min_ssim=0.99, max_mad=0.1)
            self.assertTrue(res_same["pass"])
            self.assertAlmostEqual(res_same["overall"]["ssim"], 1.0, places=4)
            self.assertEqual(res_same["overall"]["mad"], 0.0)
            self.assertTrue(pathlib.Path(res_same["triptych"]).is_file())

            res_diff = po.compare_image_pair(ref_p, diff_p, out_dir=d / "out2", min_ssim=0.99, max_mad=1.0)
            self.assertFalse(res_diff["pass"])
            self.assertEqual(res_diff["worst_region"]["name"], "sky_top")
            self.assertGreater(res_diff["regions"]["sky_top"]["mad"], 50.0)

    def test_timeline_diff_and_emit_live_tune(self):
        with tempfile.TemporaryDirectory() as td:
            d = pathlib.Path(td)
            ref_tl = d / "ref.jsonl"
            act_tl = d / "act.jsonl"
            row_r = {
                "camera": {"location": [10.0, 20.0, 30.0]},
                "actors": [{"name": "SynthPawn_0", "location": [100.0, 0.0, 0.0], "anim": "SynthIdle"}],
                "gfx": [{"path": "_root.p1", "visible": True}],
            }
            row_a = {
                "camera": {"location": [10.0, 20.0, 30.0]},
                "actors": [{"name": "SynthPawn_0", "location": [103.0, 4.0, 0.0], "anim": "SynthIdle"}],
                "gfx": [{"path": "_root.p1", "visible": False}],
            }
            ref_tl.write_text(json.dumps(row_r) + "\n", encoding="utf-8")
            act_tl.write_text(json.dumps(row_a) + "\n", encoding="utf-8")

            tl = po.compare_timelines(ref_tl, act_tl)
            self.assertEqual(tl["compared_frames"], 1)
            self.assertAlmostEqual(tl["actor_max_err_uu"]["SynthPawn_0"], 5.0, places=3)
            self.assertEqual(tl["anim_match_rate"], 1.0)
            self.assertEqual(tl["gfx_mismatch_count"], 1)

            cam_json = d / "cam.json"
            cam_json.write_text(
                json.dumps({"location": [1.0, 2.0, 3.0], "rotation_deg": {"pitch": -5.0, "yaw": 90.0}}),
                encoding="utf-8",
            )
            lt_out = d / "live_tune.json"
            lt = po.emit_live_tune_from_camera(cam_json, lt_out, capture_path="local/out.png")
            self.assertTrue(lt["capture_now"])
            self.assertEqual(lt["teleport_camera"]["yaw_deg"], 90.0)
            self.assertTrue(lt_out.is_file())


if __name__ == "__main__":
    unittest.main()
