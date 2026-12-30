"""Synthetic unit tests for tools/bl2_truth.py (zero game payloads; AGENTS.md Rules 1 & 9).

AI-assisted (Antigravity / Gemini 4 Neon).
"""
import json
import pathlib
import struct
import sys
import tempfile
import unittest
import zlib

ROOT = pathlib.Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "tools"))
import bl2_truth as bt  # noqa: E402


def _make_synthetic_ctab(entries):
    # entries: [(name, reg_set_int, base_idx, num_regs)]
    info_off = 28
    strings_off = info_off + len(entries) * 20
    str_blob = bytearray()
    table = bytearray()
    for name, reg_set, base_idx, num_regs in entries:
        name_off = strings_off + len(str_blob)
        str_blob.extend(name.encode("ascii") + b"\x00")
        table.extend(struct.pack("<IHHH10x", name_off, reg_set, base_idx, num_regs))
    header = struct.pack("<IIIIIII", 28, 0, 0, len(entries), info_off, 0, 0)
    return bytes(header + table + str_blob)


def _make_synthetic_sm3_ps(entries):
    ctab = b"CTAB" + _make_synthetic_ctab(entries)
    while len(ctab) % 4:
        ctab += b"\x00"
    comment_tok = 0xFFFE | ((len(ctab) // 4) << 16)
    return struct.pack("<II", 0xFFFF0300, comment_tok) + ctab + struct.pack("<I", 0x0000FFFF)


def _make_synthetic_global_shader_cache(shader_name, entries):
    code = _make_synthetic_sm3_ps(entries)
    body = struct.pack("<BBI", 0, 1, len(code)) + code
    out = bytearray(b"BMSG")
    out.extend(struct.pack("<IIB", 832, 46, 0))
    out.extend(struct.pack("<I", 0))  # 0 type CRCs
    out.extend(struct.pack("<I", 1))  # 1 shader
    name_b = shader_name.encode("ascii") + b"\x00"
    out.extend(struct.pack("<i", len(name_b)) + name_b)
    out.extend(b"\x11" * 16)  # synthetic GUID
    skip_off = len(out) + 4 + len(body)
    out.extend(struct.pack("<I", skip_off))
    out.extend(body)
    return bytes(out)


def _swf_tag(tag_type, body):
    if len(body) < 63:
        return struct.pack("<H", (tag_type << 6) | len(body)) + body
    return struct.pack("<HI", (tag_type << 6) | 0x3F, len(body)) + body


def _make_synthetic_cfx():
    # Minimal SWF body: 1-byte RECT (nbits=0) + framerate (2) + framecount (2)
    header_rest = b"\x00" + struct.pack("<HH", 0x1E00, 2)
    # FrameLabel "synth_boot"
    lbl = _swf_tag(43, b"synth_boot\x00")
    # PlaceObject2: flags=0x26 (HasName|HasMatrix|HasCharacter), depth=1, char_id=7, identity matrix (1 byte 0x00), name "synthClip"
    po2 = _swf_tag(26, struct.pack("<BHH", 0x26, 1, 7) + b"\x00" + b"synthClip\x00")
    # ShowFrame + End
    body = header_rest + lbl + po2 + _swf_tag(1, b"") + _swf_tag(0, b"")
    comp = zlib.compress(body)
    return b"CFX" + bytes([9]) + struct.pack("<I", 8 + len(body)) + comp


class Bl2TruthTests(unittest.TestCase):
    def test_safe_output_path_refuses_tracked_repo_location(self):
        with self.assertRaises(ValueError):
            bt.assert_safe_output_path(ROOT / "docs" / "forbidden.db")
        ok_local = bt.assert_safe_output_path(ROOT / "local" / "analysis" / "test.db")
        self.assertTrue(str(ok_local).endswith("test.db"))
        with tempfile.TemporaryDirectory() as td:
            outside = pathlib.Path(td) / "outside.db"
            self.assertEqual(bt.assert_safe_output_path(outside), outside.resolve())

    def test_global_shader_cache_and_ctab_parse(self):
        raw = _make_synthetic_global_shader_cache(
            "FSynthFogPixelShader",
            [("SynthFogColor", 2, 4, 1), ("SynthDepthTex", 3, 0, 1)],
        )
        parsed = bt.parse_global_shader_cache(raw)
        self.assertEqual(len(parsed), 1)
        sh = parsed[0]
        self.assertEqual(sh["shader_type"], "FSynthFogPixelShader")
        self.assertEqual(sh["stage"], "ps")
        self.assertEqual(len(sh["params"]), 2)
        self.assertEqual(sh["params"][0], {"name": "SynthFogColor", "reg_set": "float4", "base": 4, "count": 1})
        self.assertEqual(sh["params"][1], {"name": "SynthDepthTex", "reg_set": "sampler", "base": 0, "count": 1})

    def test_swf_cfx_tag_parser(self):
        sig, ver, items = bt.parse_swf_bytes(_make_synthetic_cfx())
        self.assertEqual(sig, "CFX")
        self.assertEqual(ver, 9)
        kinds = {it["item_kind"]: it for it in items}
        self.assertIn("label", kinds)
        self.assertEqual(kinds["label"]["name"], "synth_boot")
        self.assertIn("instance", kinds)
        self.assertEqual(kinds["instance"]["name"], "synthClip")
        self.assertIn("char=7", kinds["instance"]["detail"])

    def test_sqlite_fts_queries_and_bundle(self):
        with tempfile.TemporaryDirectory() as td:
            db = pathlib.Path(td) / "synth_truth.db"
            conn = bt.open_db(db)
            try:
                conn.execute(
                    "INSERT INTO scripts(package,class_name,func_name,full_name,flags,inative,decoded_ok,calls_json,body) "
                    "VALUES('SynthPkg','SynthHud','SynthBoot','SynthHud.SynthBoot',0,0,1,'[]','0000: Return(True)')"
                )
                conn.execute(
                    "INSERT INTO layouts(package,class_name,kind,total_size,alignment,field_offset,field_size,field_type,field_name,bit_index,detail) "
                    "VALUES('SynthPkg','SynthPkg.SynthHud','Class',64,4,40,4,'FloatProperty','SynthAlpha',NULL,'')"
                )
                conn.execute(
                    "INSERT INTO natives(raw_name,cpp_class,script_class,func_name,address,inative,decomp_file,callers_json,callees_json) "
                    "VALUES('USynthHudexecSynthBoot','USynthHud','SynthHud','SynthBoot','00401000',NULL,'','[]','[]')"
                )
                conn.execute(
                    "INSERT INTO swf_items(movie_path,package,item_kind,sprite_id,frame_idx,name,detail) "
                    "VALUES('UI_Synth.Hud','UI_Synth.upk','instance',0,1,'synthClip','x=10.0 y=20.0')"
                )
                conn.execute(
                    "INSERT INTO global_shaders(shader_type,stage,platform,frequency,bytecode_bytes,params_json,params_text) "
                    "VALUES('FSynthFogPixelShader','ps',0,1,32,?,'SynthFogColor:float4[4..+1]')",
                    (json.dumps([{"name": "SynthFogColor", "reg_set": "float4", "base": 4, "count": 1}]),),
                )
                bt.rebuild_fts(conn)

                bundle = bt.query_bundle(conn, ["SynthHud"])
                self.assertEqual(len(bundle["hits"]["scripts"]), 1)
                self.assertEqual(len(bundle["hits"]["layouts"]), 1)
                self.assertEqual(len(bundle["hits"]["natives"]), 1)

                by_off = bt.query_layout(conn, "SynthHud", offset=0x28)
                self.assertEqual(len(by_off), 1)
                self.assertEqual(by_off[0]["field_name"], "SynthAlpha")

                swf_hits = bt.query_swf(conn, "synthClip")
                self.assertEqual(len(swf_hits), 1)

                sh_hits = bt.query_shader(conn, "SynthFog")
                self.assertEqual(len(sh_hits), 1)
                self.assertEqual(sh_hits[0]["params"][0]["name"], "SynthFogColor")
            finally:
                conn.close()


if __name__ == "__main__":
    unittest.main()
