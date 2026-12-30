"""Local SQLite + FTS5 Truth Index & sub-50ms query CLI for Borderlands 2 reverse engineering.

AI-assisted (Antigravity / Gemini 4 Neon).

Builds a strictly gitignored local SQLite database (`local/analysis/bl2_truth.db` by default) from
the player's own installed Borderlands 2 packages and local Ghidra analysis tables so agents can
query exact ground truth in milliseconds before writing a single line of Rust:
  1. UnrealScript functions across all 9 code packages (disassembled via `research/script_disasm.py`)
  2. 32-bit MSVC class & struct field offsets (computed via `tools/ghidra/class_layout.py`)
  3. Registered C++ natives, iNative bindings, and cached decomp caller/callee metadata
  4. Scaleform SWF UI clip hierarchies, exact coordinates, frame labels, and ActionScript strings
  5. GlobalShaderCache-PC-D3D-SM3.bin shaders and D3D9 CTAB uniform/sampler register tables

Clean-room rules (`AGENTS.md` Rules 1, 2, 4, 7):
  - Refuses writing any database or output file inside the repository outside ignored `local/`.
  - Contains zero game data, zero hardcoded game offsets beyond existing verified readers, and
    zero third-party Python dependencies (stdlib only).

Usage:
  python tools/bl2_truth.py build [--cooked <dir>] [--analysis <dir>] [--db local/analysis/bl2_truth.db]
  python tools/bl2_truth.py stats [--db ...]
  python tools/bl2_truth.py search <query> [--kind script|layout|native|swf|shader] [--limit 20] [--json]
  python tools/bl2_truth.py script <Class.Function|pattern> [--limit 10] [--json]
  python tools/bl2_truth.py layout <Class> [--offset 0x44] [--json]
  python tools/bl2_truth.py native <Class.Function|pattern> [--limit 20] [--json]
  python tools/bl2_truth.py swf <movie_or_clip_pattern> [--limit 25] [--json]
  python tools/bl2_truth.py shader <name_pattern> [--limit 25] [--json]
  python tools/bl2_truth.py bundle <keyword> [keyword ...] [--limit 8] [--json]
"""
from __future__ import annotations

import argparse
import json
import os
import re
import sqlite3
import struct
import sys
import time
import zlib
from pathlib import Path
from typing import Any

REPO_ROOT = Path(__file__).resolve().parent.parent
DEFAULT_DB_PATH = REPO_ROOT / "local" / "analysis" / "bl2_truth.db"

sys.path.insert(0, str(REPO_ROOT / "research"))
sys.path.insert(0, str(REPO_ROOT / "tools" / "ghidra"))

# D3D9 CTAB register sets (public Microsoft d3d9types.h / D3DXSHADER_CONSTANTTABLE)
CTAB_REG_SETS = {
    0: "bool",
    1: "int4",
    2: "float4",
    3: "sampler",
}

SCHEMA_SQL = """
PRAGMA journal_mode=WAL;
PRAGMA synchronous=NORMAL;

CREATE TABLE IF NOT EXISTS meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS scripts (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    package TEXT NOT NULL,
    class_name TEXT NOT NULL,
    func_name TEXT NOT NULL,
    full_name TEXT NOT NULL,
    flags INTEGER NOT NULL,
    inative INTEGER NOT NULL,
    decoded_ok INTEGER NOT NULL,
    calls_json TEXT NOT NULL,
    body TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_scripts_full ON scripts(full_name COLLATE NOCASE);
CREATE INDEX IF NOT EXISTS idx_scripts_class ON scripts(class_name COLLATE NOCASE);

CREATE VIRTUAL TABLE IF NOT EXISTS scripts_fts USING fts5(
    full_name, package, class_name, func_name, calls_json, body,
    content='scripts', content_rowid='id'
);

CREATE TABLE IF NOT EXISTS layouts (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    package TEXT NOT NULL,
    class_name TEXT NOT NULL,
    kind TEXT NOT NULL,
    total_size INTEGER NOT NULL,
    alignment INTEGER NOT NULL,
    field_offset INTEGER NOT NULL,
    field_size INTEGER NOT NULL,
    field_type TEXT NOT NULL,
    field_name TEXT NOT NULL,
    bit_index INTEGER,
    detail TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_layouts_class ON layouts(class_name COLLATE NOCASE);
CREATE INDEX IF NOT EXISTS idx_layouts_offset ON layouts(class_name COLLATE NOCASE, field_offset);

CREATE VIRTUAL TABLE IF NOT EXISTS layouts_fts USING fts5(
    class_name, field_name, field_type, detail,
    content='layouts', content_rowid='id'
);

CREATE TABLE IF NOT EXISTS natives (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    raw_name TEXT NOT NULL,
    cpp_class TEXT NOT NULL,
    script_class TEXT NOT NULL,
    func_name TEXT NOT NULL,
    address TEXT NOT NULL,
    inative INTEGER,
    decomp_file TEXT NOT NULL,
    callers_json TEXT NOT NULL,
    callees_json TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_natives_cls_fn ON natives(script_class COLLATE NOCASE, func_name COLLATE NOCASE);
CREATE INDEX IF NOT EXISTS idx_natives_inative ON natives(inative);

CREATE VIRTUAL TABLE IF NOT EXISTS natives_fts USING fts5(
    raw_name, cpp_class, script_class, func_name, callers_json, callees_json,
    content='natives', content_rowid='id'
);

CREATE TABLE IF NOT EXISTS swf_movies (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    package TEXT NOT NULL,
    movie_path TEXT NOT NULL,
    signature TEXT NOT NULL,
    swf_version INTEGER NOT NULL,
    raw_bytes INTEGER NOT NULL,
    sprite_count INTEGER NOT NULL,
    label_count INTEGER NOT NULL,
    instance_count INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_swf_movies_path ON swf_movies(movie_path COLLATE NOCASE);

CREATE TABLE IF NOT EXISTS swf_items (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    movie_path TEXT NOT NULL,
    package TEXT NOT NULL,
    item_kind TEXT NOT NULL,
    sprite_id INTEGER NOT NULL,
    frame_idx INTEGER NOT NULL,
    name TEXT NOT NULL,
    detail TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_swf_items_movie ON swf_items(movie_path COLLATE NOCASE);
CREATE INDEX IF NOT EXISTS idx_swf_items_name ON swf_items(name COLLATE NOCASE);

CREATE VIRTUAL TABLE IF NOT EXISTS swf_fts USING fts5(
    movie_path, item_kind, name, detail,
    content='swf_items', content_rowid='id'
);

CREATE TABLE IF NOT EXISTS global_shaders (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    shader_type TEXT NOT NULL,
    stage TEXT NOT NULL,
    platform INTEGER NOT NULL,
    frequency INTEGER NOT NULL,
    bytecode_bytes INTEGER NOT NULL,
    params_json TEXT NOT NULL,
    params_text TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_shaders_type ON global_shaders(shader_type COLLATE NOCASE);

CREATE VIRTUAL TABLE IF NOT EXISTS shaders_fts USING fts5(
    shader_type, stage, params_text,
    content='global_shaders', content_rowid='id'
);
"""


def assert_safe_output_path(path: Path, repo_root: Path = REPO_ROOT) -> Path:
    """Refuse writing game-derived indexes inside the repository outside ignored `local/`."""
    resolved = path.resolve()
    root_res = repo_root.resolve()
    local_res = (root_res / "local").resolve()
    try:
        resolved.relative_to(root_res)
    except ValueError:
        return resolved  # Outside the repository entirely: allowed.
    try:
        resolved.relative_to(local_res)
    except ValueError as exc:
        raise ValueError(
            f"Refusing to write game-derived truth index inside tracked repo tree: {resolved} "
            f"(must be under {local_res} or outside {root_res})"
        ) from exc
    return resolved


# ---------------------------------------------------------------------------
# D3D9 CTAB & GlobalShaderCache-PC-D3D-SM3.bin parser (mirrors ow-host/src/sm3_wgsl.rs)
# ---------------------------------------------------------------------------

def parse_ctab_comment(blob: bytes) -> list[dict[str, Any]]:
    """Parse a D3DX CTAB constant table payload (bytes immediately after b'CTAB')."""
    if len(blob) < 28:
        return []
    header_size = struct.unpack_from("<I", blob, 0)[0]
    if header_size != 28:
        return []
    count = struct.unpack_from("<I", blob, 12)[0]
    info_offset = struct.unpack_from("<I", blob, 16)[0]
    if count > 65_536 or info_offset + count * 20 > len(blob):
        return []
    out: list[dict[str, Any]] = []
    for i in range(count):
        entry = info_offset + i * 20
        name_off, reg_set_raw, base_idx, num_regs = struct.unpack_from("<IHHH", blob, entry)
        reg_set = CTAB_REG_SETS.get(reg_set_raw)
        if reg_set is None or name_off >= len(blob):
            continue
        nul = blob.find(b"\x00", name_off)
        if nul < 0:
            continue
        name = blob[name_off:nul].decode("utf-8", errors="replace")
        out.append({
            "name": name,
            "reg_set": reg_set,
            "base": base_idx,
            "count": num_regs,
        })
    return out


def extract_ctab_from_sm3(bytecode: bytes) -> tuple[str, list[dict[str, Any]]]:
    """Extract shader stage ('vs'/'ps') and CTAB parameter bindings from D3D9 SM3 bytecode."""
    if len(bytecode) < 8 or len(bytecode) % 4 != 0:
        return "unknown", []
    ver = struct.unpack_from("<I", bytecode, 0)[0]
    hi = (ver >> 16) & 0xFFFF
    stage = "vs" if hi == 0xFFFE else ("ps" if hi == 0xFFFF else "unknown")
    pos = 4
    bindings: list[dict[str, Any]] = []
    while pos + 4 <= len(bytecode):
        tok = struct.unpack_from("<I", bytecode, pos)[0]
        pos += 4
        if tok == 0x0000FFFF:
            break
        op = tok & 0xFFFF
        if op == 0xFFFE:  # D3DSIO_COMMENT
            n_dwords = (tok >> 16) & 0x7FFF
            end = pos + n_dwords * 4
            if end > len(bytecode):
                break
            comment = bytecode[pos:end]
            if comment[:4] == b"CTAB":
                bindings = parse_ctab_comment(comment[4:])
            pos = end
        else:
            # SM3 instruction length is in bits [24..27]
            inst_len = (tok >> 24) & 0xF
            pos += inst_len * 4
    return stage, bindings


def _locate_sm3_in_fshader_body(body: bytes) -> tuple[int, int, bytes] | None:
    """Find embedded D3D9 SM3 bytecode inside a GlobalShaderCache FShader body."""
    # UE3 FShader body begins with platform (u8), frequency (u8), then compressed/raw SM3 blob
    # with a u32 length prefix before the 0xFFFE0300 / 0xFFFF0300 version token.
    if len(body) < 12:
        return None
    for magic in (b"\x00\x03\xff\xff", b"\x00\x03\xfe\xff", b"\x00\x02\xff\xff", b"\x00\x02\xfe\xff"):
        idx = body.find(magic)
        while idx >= 4:
            code_len = struct.unpack_from("<I", body, idx - 4)[0]
            if 8 <= code_len <= len(body) - idx and code_len % 4 == 0:
                blob = body[idx:idx + code_len]
                if struct.unpack_from("<I", blob, len(blob) - 4)[0] == 0x0000FFFF:
                    return body[0], body[1], blob
            idx = body.find(magic, idx + 4)
    return None


def parse_global_shader_cache(raw: bytes) -> list[dict[str, Any]]:
    """Parse GlobalShaderCache-PC-D3D-SM3.bin into shader dicts with CTAB bindings."""
    if len(raw) < 17 or raw[:4] != b"BMSG":
        raise ValueError("Invalid GlobalShaderCache magic (expected BMSG)")
    pos = 4
    _engine_ver, _lic_word, _platform = struct.unpack_from("<IIB", raw, pos)
    pos += 9

    def read_fstring() -> str:
        nonlocal pos
        n = struct.unpack_from("<i", raw, pos)[0]
        pos += 4
        if n == 0:
            return ""
        if n > 0:
            s = raw[pos:pos + n]
            pos += n
            return s.rstrip(b"\x00").decode("latin-1", errors="replace")
        n_chars = -n
        s = raw[pos:pos + n_chars * 2]
        pos += n_chars * 2
        return s.decode("utf-16le", errors="replace").rstrip("\x00")

    num_types = struct.unpack_from("<I", raw, pos)[0]
    pos += 4
    if num_types > 500_000:
        raise ValueError(f"Unreasonable shader type count: {num_types}")
    for _ in range(num_types):
        read_fstring()
        pos += 4  # CRC

    num_shaders = struct.unpack_from("<I", raw, pos)[0]
    pos += 4
    if num_shaders > 500_000:
        raise ValueError(f"Unreasonable shader count: {num_shaders}")

    out: list[dict[str, Any]] = []
    for _ in range(num_shaders):
        shader_type = read_fstring()
        pos += 16  # GUID
        skip_off = struct.unpack_from("<I", raw, pos)[0]
        pos += 4
        if skip_off < pos or skip_off > len(raw):
            raise ValueError(f"SkipOffset {skip_off} out of bounds [{pos}..{len(raw)}]")
        body = raw[pos:skip_off]
        pos = skip_off
        located = _locate_sm3_in_fshader_body(body)
        if located is None:
            continue
        sh_plat, sh_freq, bytecode = located
        stage, params = extract_ctab_from_sm3(bytecode)
        out.append({
            "shader_type": shader_type,
            "stage": stage,
            "platform": sh_plat,
            "frequency": sh_freq,
            "bytecode_bytes": len(bytecode),
            "params": params,
        })
    return out


# ---------------------------------------------------------------------------
# Scaleform SWF / GFX / CFX tag parser (clip tree, labels, coordinates, AS2 strings)
# ---------------------------------------------------------------------------

class _BitReader:
    def __init__(self, data: bytes, offset: int = 0):
        self.data = data
        self.byte_pos = offset
        self.bit_pos = 0

    def read_ub(self, n: int) -> int:
        val = 0
        for _ in range(n):
            if self.byte_pos >= len(self.data):
                return val
            bit = (self.data[self.byte_pos] >> (7 - self.bit_pos)) & 1
            val = (val << 1) | bit
            self.bit_pos += 1
            if self.bit_pos == 8:
                self.bit_pos = 0
                self.byte_pos += 1
        return val

    def read_sb(self, n: int) -> int:
        if n == 0:
            return 0
        u = self.read_ub(n)
        if u & (1 << (n - 1)):
            u -= 1 << n
        return u

    def align(self) -> None:
        if self.bit_pos:
            self.bit_pos = 0
            self.byte_pos += 1


def _read_swf_matrix(data: bytes, offset: int) -> tuple[dict[str, float], int]:
    br = _BitReader(data, offset)
    sx, sy = 1.0, 1.0
    if br.read_ub(1):
        nbits = br.read_ub(5)
        sx = br.read_sb(nbits) / 65536.0
        sy = br.read_sb(nbits) / 65536.0
    if br.read_ub(1):
        nbits = br.read_ub(5)
        br.read_sb(nbits)
        br.read_sb(nbits)
    tx_nbits = br.read_ub(5)
    tx = br.read_sb(tx_nbits) / 20.0  # twips -> pixels
    ty = br.read_sb(tx_nbits) / 20.0
    br.align()
    return {"x": round(tx, 2), "y": round(ty, 2), "sx": round(sx, 3), "sy": round(sy, 3)}, br.byte_pos


def _skip_swf_cxform(data: bytes, offset: int) -> int:
    br = _BitReader(data, offset)
    has_add = br.read_ub(1)
    has_mul = br.read_ub(1)
    nbits = br.read_ub(4)
    if has_mul:
        for _ in range(4):
            br.read_sb(nbits)
    if has_add:
        for _ in range(4):
            br.read_sb(nbits)
    br.align()
    return br.byte_pos


def _extract_as2_const_pool(payload: bytes) -> list[str]:
    """Extract readable identifiers/strings from AS2 ActionConstantPool (opcode 0x88)."""
    strings: list[str] = []
    pos = 0
    while pos < len(payload):
        op = payload[pos]
        pos += 1
        if op == 0:
            break
        if op < 0x80:
            continue
        if pos + 2 > len(payload):
            break
        length = struct.unpack_from("<H", payload, pos)[0]
        pos += 2
        if pos + length > len(payload):
            break
        body = payload[pos:pos + length]
        pos += length
        if op == 0x88 and len(body) >= 2:  # ActionConstantPool
            count = struct.unpack_from("<H", body, 0)[0]
            p = 2
            for _ in range(min(count, 512)):
                nul = body.find(b"\x00", p)
                if nul < 0:
                    break
                s = body[p:nul].decode("utf-8", errors="replace").strip()
                p = nul + 1
                if 2 <= len(s) <= 120:
                    strings.append(s)
    return strings


def _walk_swf_tags(buf: bytes, start: int, sprite_id: int, items: list[dict[str, Any]]) -> None:
    pos = start
    frame = 1
    n = len(buf)
    while pos + 2 <= n:
        code_len = struct.unpack_from("<H", buf, pos)[0]
        pos += 2
        tag_type = code_len >> 6
        tag_len = code_len & 0x3F
        if tag_len == 0x3F:
            if pos + 4 > n:
                break
            tag_len = struct.unpack_from("<I", buf, pos)[0]
            pos += 4
        if pos + tag_len > n:
            break
        body = buf[pos:pos + tag_len]
        pos += tag_len

        if tag_type == 0:  # End
            break
        elif tag_type == 1:  # ShowFrame
            frame += 1
        elif tag_type == 43:  # FrameLabel
            nul = body.find(b"\x00")
            lbl = (body[:nul] if nul >= 0 else body).decode("utf-8", errors="replace")
            if lbl:
                items.append({
                    "item_kind": "label",
                    "sprite_id": sprite_id,
                    "frame_idx": frame,
                    "name": lbl,
                    "detail": f"sprite={sprite_id} frame={frame}",
                })
        elif tag_type == 56 and len(body) >= 2:  # ExportAssets
            count = struct.unpack_from("<H", body, 0)[0]
            p = 2
            for _ in range(min(count, 4096)):
                if p + 2 > len(body):
                    break
                cid = struct.unpack_from("<H", body, p)[0]
                p += 2
                nul = body.find(b"\x00", p)
                if nul < 0:
                    break
                ename = body[p:nul].decode("utf-8", errors="replace")
                p = nul + 1
                items.append({
                    "item_kind": "export",
                    "sprite_id": cid,
                    "frame_idx": 0,
                    "name": ename,
                    "detail": f"char_id={cid}",
                })
        elif tag_type == 39 and len(body) >= 4:  # DefineSprite
            cid, fcount = struct.unpack_from("<HH", body, 0)
            items.append({
                "item_kind": "sprite",
                "sprite_id": cid,
                "frame_idx": fcount,
                "name": f"Sprite_{cid}",
                "detail": f"frames={fcount}",
            })
            _walk_swf_tags(body, 4, cid, items)
        elif tag_type in (26, 70) and len(body) >= 3:  # PlaceObject2 / PlaceObject3
            flags = body[0]
            p = 2 if tag_type == 70 else 1
            if p + 2 > len(body):
                continue
            depth = struct.unpack_from("<H", body, p)[0]
            p += 2
            if tag_type == 70 and len(body) >= 2:
                flags2 = body[1]
                if flags2 & 0x08:  # HasClassName
                    nul = body.find(b"\x00", p)
                    if nul < 0:
                        continue
                    p = nul + 1
            char_id = 0
            if flags & 0x02:  # HasCharacter
                if p + 2 > len(body):
                    continue
                char_id = struct.unpack_from("<H", body, p)[0]
                p += 2
            mat = {"x": 0.0, "y": 0.0, "sx": 1.0, "sy": 1.0}
            if flags & 0x04:  # HasMatrix
                mat, p = _read_swf_matrix(body, p)
            if flags & 0x08:  # HasColorTransform
                p = _skip_swf_cxform(body, p)
            if flags & 0x10:  # HasRatio
                p += 2
            if flags & 0x20:  # HasName
                nul = body.find(b"\x00", p)
                if nul >= 0:
                    inst = body[p:nul].decode("utf-8", errors="replace")
                    if inst:
                        items.append({
                            "item_kind": "instance",
                            "sprite_id": sprite_id,
                            "frame_idx": frame,
                            "name": inst,
                            "detail": (
                                f"char={char_id} depth={depth} "
                                f"x={mat['x']} y={mat['y']} sx={mat['sx']} sy={mat['sy']}"
                            ),
                        })
        elif tag_type in (12, 59):  # DoAction / DoInitAction
            payload = body[2:] if tag_type == 59 else body
            pool = _extract_as2_const_pool(payload)
            if pool:
                # Deduplicate preserving order; keep bounded concise summary
                seen: set[str] = set()
                uniq = [s for s in pool if not (s in seen or seen.add(s))]
                items.append({
                    "item_kind": "as2_strings",
                    "sprite_id": sprite_id,
                    "frame_idx": frame,
                    "name": f"as2_s{sprite_id}_f{frame}",
                    "detail": " | ".join(uniq[:80]),
                })


def parse_swf_bytes(raw: bytes) -> tuple[str, int, list[dict[str, Any]]]:
    """Decompress CFX/CWS or read GFX/FWS SWF movie bytes and extract clip tree items."""
    if len(raw) < 12:
        raise ValueError("SWF payload too short")
    sig = raw[:3].decode("latin-1")
    ver = raw[3]
    if sig in ("CFX", "CWS"):
        body = zlib.decompress(raw[8:])
    elif sig in ("GFX", "FWS"):
        body = raw[8:]
    else:
        raise ValueError(f"Unsupported SWF/GFX signature: {sig!r}")
    # Skip RECT (Nbits 5 bits + 4*Nbits, byte aligned) + FrameRate (2) + FrameCount (2)
    br = _BitReader(body, 0)
    nbits = br.read_ub(5)
    for _ in range(4):
        br.read_sb(nbits)
    br.align()
    tag_start = br.byte_pos + 4
    items: list[dict[str, Any]] = []
    _walk_swf_tags(body, tag_start, 0, items)
    return sig, ver, items


def _find_swf_rawdata_in_export(blob: bytes) -> bytes | None:
    """Locate embedded CFX/GFX/CWS/FWS RawData inside a SwfMovie export payload."""
    for sig in (b"CFX", b"GFX", b"CWS", b"FWS"):
        idx = blob.find(sig)
        while idx >= 4:
            elem_count = struct.unpack_from("<I", blob, idx - 4)[0]
            if 12 <= elem_count <= len(blob) - idx:
                ver = blob[idx + 3]
                if 1 <= ver <= 50:
                    return blob[idx:idx + elem_count]
            idx = blob.find(sig, idx + 3)
    return None


# ---------------------------------------------------------------------------
# Database initialization & ingestion
# ---------------------------------------------------------------------------

def open_db(db_path: Path) -> sqlite3.Connection:
    db_path.parent.mkdir(parents=True, exist_ok=True)
    conn = sqlite3.connect(str(db_path))
    conn.row_factory = sqlite3.Row
    conn.executescript(SCHEMA_SQL)
    return conn


def rebuild_fts(conn: sqlite3.Connection) -> None:
    for tbl in ("scripts_fts", "layouts_fts", "natives_fts", "swf_fts", "shaders_fts"):
        conn.execute(f"INSERT INTO {tbl}({tbl}) VALUES('rebuild')")
    conn.commit()


def _index_scripts(conn: sqlite3.Connection, cooked: Path) -> tuple[int, int]:
    import native_count as nc
    import script_disasm as sd

    pkgs = []
    natives: dict[int, str] = {}
    for pname in sd.ALL_PACKAGES:
        ppath = cooked / pname
        if not ppath.is_file():
            continue
        p = sd.Package(str(ppath))
        pkgs.append(p)
        natives.update(p.native_table())

    total = 0
    ok = 0
    rows = []
    for p in pkgs:
        stem = p.stem()
        for idx, e, flags in p.functions():
            total += 1
            cls = p.qualified(e["outer"])
            fn = e["name"]
            full = f"{cls}.{fn}"
            inative = 0
            if flags & nc.FUNC_NATIVE:
                end = e["off"] + e["size"]
                tail = 15 + (2 if flags & nc.FUNC_NET else 0)
                inative = struct.unpack_from("<H", p.b, end - tail)[0]
                rows.append((stem, cls, fn, full, flags, inative, 1, "[]", f"native({inative}) {full}"))
                ok += 1
                continue
            try:
                dec, lines = sd.decode_function(p, e, flags, natives)
                body = "\n".join(f"{off:04x}: {txt}" for off, txt in lines)
                calls = [
                    (kind, p.qualified(callee) if isinstance(callee, int) else str(callee))
                    for kind, callee, _argc, _has_new in dec.calls
                ]
                rows.append((stem, cls, fn, full, flags, 0, 1, json.dumps(calls), body))
                ok += 1
            except Exception as ex:
                rows.append((stem, cls, fn, full, flags, 0, 0, "[]", f"<decode_error: {ex}>"))
    conn.executemany(
        "INSERT INTO scripts(package,class_name,func_name,full_name,flags,inative,decoded_ok,calls_json,body) "
        "VALUES(?,?,?,?,?,?,?,?,?)",
        rows,
    )
    conn.commit()
    return total, ok


def _index_layouts(conn: sqlite3.Connection, cooked: Path) -> tuple[int, int]:
    import class_layout as cl

    pkgs = cl.Packages(str(cooked))
    for p in cl.PACKAGES:
        if (cooked / f"{p}.upk").is_file():
            pkgs.load(p)
    layout = cl.Layout(pkgs)

    # Structural oracle: Core.Object must be 0x3C bytes
    obj_pkg, obj_idx = pkgs.find("Core.Object")
    obj_size, _ = layout.size_of(obj_pkg, obj_idx)
    if obj_size != 0x3C:
        raise RuntimeError(f"class_layout oracle failed: Core.Object size=0x{obj_size:x}, expected 0x3c")

    class_count = 0
    field_rows = []
    for full_lower, (pkg, idx) in pkgs.by_path.items():
        kind = pkgs.class_name(pkg, idx)
        if kind not in ("Class", "ScriptStruct"):
            continue
        qname = f"{pkg['name']}.{pkgs.export_path(pkg, idx)}"
        try:
            fields = layout.fields(pkg, idx)
        except BaseException:
            continue
        if not fields:
            continue
        total_size, align = fields[-1]
        class_count += 1
        for off, sz, ftype, fname, bit, detail in fields[:-1]:
            field_rows.append((
                pkg["name"], qname, kind, total_size, align, off, sz, ftype, fname, bit, detail or ""
            ))
    conn.executemany(
        "INSERT INTO layouts(package,class_name,kind,total_size,alignment,field_offset,"
        "field_size,field_type,field_name,bit_index,detail) VALUES(?,?,?,?,?,?,?,?,?,?,?)",
        field_rows,
    )
    conn.commit()
    return class_count, len(field_rows)


def _index_natives(conn: sqlite3.Connection, analysis_out: Path) -> int:
    natives_tsv = analysis_out / "natives.tsv"
    if not natives_tsv.is_file():
        return 0
    gnatives_map: dict[str, int] = {}
    gnatives_tsv = analysis_out / "gnatives.tsv"
    if gnatives_tsv.is_file():
        for line in gnatives_tsv.read_text(encoding="utf-8", errors="replace").splitlines():
            parts = line.split("\t")
            if len(parts) >= 3 and parts[0].isdigit() and parts[2]:
                gnatives_map[parts[2]] = int(parts[0])

    # Scan existing decomp/*.c header comments for caller/callee xrefs (never storing decomp body)
    decomp_meta: dict[str, tuple[str, list[str], list[str]]] = {}
    decomp_dir = analysis_out / "decomp"
    if decomp_dir.is_dir():
        for cfile in decomp_dir.glob("*.c"):
            callers: list[str] = []
            callees: list[str] = []
            addr_key = ""
            try:
                with cfile.open("r", encoding="utf-8", errors="replace") as fh:
                    for _ in range(40):
                        ln = fh.readline()
                        if not ln or not ln.startswith("//"):
                            break
                        if "// query:" in ln and " @ " in ln:
                            addr_key = ln.rsplit(" @ ", 1)[1].strip().lower()
                        elif ln.startswith("// caller: "):
                            callers.append(ln[11:].strip())
                        elif ln.startswith("// callee: "):
                            callees.append(ln[11:].strip())
            except OSError:
                continue
            if addr_key:
                decomp_meta[addr_key] = (cfile.name, callers[:24], callees[:24])

    rows = []
    for line in natives_tsv.read_text(encoding="utf-8", errors="replace").splitlines():
        parts = line.split("\t")
        if len(parts) < 4 or parts[0] == "raw":
            continue
        raw_name, cpp_class, func_name, addr = parts[0], parts[1], parts[2], parts[3].strip().lower()
        script_class = cpp_class[1:] if len(cpp_class) > 1 and cpp_class[0] in "AUFI" else cpp_class
        inative = gnatives_map.get(raw_name)
        dfile, callers, callees = decomp_meta.get(addr, ("", [], []))
        rows.append((
            raw_name, cpp_class, script_class, func_name, addr, inative,
            dfile, json.dumps(callers), json.dumps(callees),
        ))
    conn.executemany(
        "INSERT INTO natives(raw_name,cpp_class,script_class,func_name,address,inative,"
        "decomp_file,callers_json,callees_json) VALUES(?,?,?,?,?,?,?,?,?)",
        rows,
    )
    conn.commit()
    return len(rows)


def _index_swf_movies(conn: sqlite3.Connection, cooked: Path) -> tuple[int, int]:
    import native_count as nc

    candidates = sorted(
        list(cooked.glob("UI_*.upk"))
        + list(cooked.glob("ui_*.upk"))
        + [p for p in (cooked / "Startup.upk",) if p.is_file()]
    )
    seen_files: set[Path] = set()
    movie_rows = []
    item_rows = []

    for upk in candidates:
        res = upk.resolve()
        if res in seen_files:
            continue
        seen_files.add(res)
        try:
            data = nc.unwrap_fully_compressed(str(upk))
            _, _, _names, imports, exports = nc.parse_package(data)
        except Exception:
            continue
        for idx, e in enumerate(exports, 1):
            cname = nc.objname(e["class"], imports, exports) or ""
            if cname != "SwfMovie":
                continue
            parts = []
            cur = idx
            while cur > 0 and len(parts) < 12:
                ex = exports[cur - 1]
                parts.append(ex["name"])
                cur = ex["outer"]
            mpath = f"{upk.stem}." + ".".join(reversed(parts))
            blob = data[e["off"]:e["off"] + e["size"]]
            swf_raw = _find_swf_rawdata_in_export(blob)
            if swf_raw is None:
                continue
            try:
                sig, ver, items = parse_swf_bytes(swf_raw)
            except Exception:
                continue
            sprites = sum(1 for it in items if it["item_kind"] == "sprite")
            labels = sum(1 for it in items if it["item_kind"] == "label")
            insts = sum(1 for it in items if it["item_kind"] == "instance")
            movie_rows.append((upk.name, mpath, sig, ver, len(swf_raw), sprites, labels, insts))
            for it in items:
                item_rows.append((
                    mpath, upk.name, it["item_kind"], it["sprite_id"],
                    it["frame_idx"], it["name"], it["detail"],
                ))

    conn.executemany(
        "INSERT INTO swf_movies(package,movie_path,signature,swf_version,raw_bytes,"
        "sprite_count,label_count,instance_count) VALUES(?,?,?,?,?,?,?,?)",
        movie_rows,
    )
    conn.executemany(
        "INSERT INTO swf_items(movie_path,package,item_kind,sprite_id,frame_idx,name,detail) "
        "VALUES(?,?,?,?,?,?,?)",
        item_rows,
    )
    conn.commit()
    return len(movie_rows), len(item_rows)


def _index_global_shaders(conn: sqlite3.Connection, cooked: Path) -> int:
    cache_path = cooked / "GlobalShaderCache-PC-D3D-SM3.bin"
    if not cache_path.is_file():
        return 0
    shaders = parse_global_shader_cache(cache_path.read_bytes())
    rows = []
    for sh in shaders:
        params_text = " ".join(
            f"{p['name']}:{p['reg_set']}[{p['base']}..+{p['count']}]" for p in sh["params"]
        )
        rows.append((
            sh["shader_type"], sh["stage"], sh["platform"], sh["frequency"],
            sh["bytecode_bytes"], json.dumps(sh["params"]), params_text,
        ))
    conn.executemany(
        "INSERT INTO global_shaders(shader_type,stage,platform,frequency,bytecode_bytes,"
        "params_json,params_text) VALUES(?,?,?,?,?,?,?)",
        rows,
    )
    conn.commit()
    return len(rows)


def build_index(cooked: Path, analysis_out: Path, db_path: Path) -> dict[str, Any]:
    db_path = assert_safe_output_path(db_path)
    t0 = time.perf_counter()
    if db_path.exists():
        db_path.unlink()
    conn = open_db(db_path)
    try:
        scripts_total, scripts_ok = _index_scripts(conn, cooked)
        classes_total, fields_total = _index_layouts(conn, cooked)
        natives_total = _index_natives(conn, analysis_out)
        swf_movies, swf_items = _index_swf_movies(conn, cooked)
        shaders_total = _index_global_shaders(conn, cooked)
        rebuild_fts(conn)
        elapsed = round(time.perf_counter() - t0, 2)
        summary = {
            "db": str(db_path),
            "elapsed_sec": elapsed,
            "scripts_total": scripts_total,
            "scripts_ok": scripts_ok,
            "layout_classes": classes_total,
            "layout_fields": fields_total,
            "natives": natives_total,
            "swf_movies": swf_movies,
            "swf_items": swf_items,
            "global_shaders": shaders_total,
        }
        conn.executemany(
            "INSERT OR REPLACE INTO meta(key,value) VALUES(?,?)",
            [(k, str(v)) for k, v in summary.items()],
        )
        conn.commit()
        return summary
    finally:
        conn.close()


# ---------------------------------------------------------------------------
# Fast query engine (<50ms)
# ---------------------------------------------------------------------------

def _fts_sanitize(query: str) -> str:
    tokens = re.findall(r"[A-Za-z0-9_]+", query)
    if not tokens:
        return '""'
    return " AND ".join(f'"{t}"*' for t in tokens)


def query_search(conn: sqlite3.Connection, query: str, kind: str | None = None, limit: int = 20) -> dict[str, Any]:
    fts = _fts_sanitize(query)
    out: dict[str, Any] = {}
    kinds = [kind] if kind else ["script", "layout", "native", "swf", "shader"]
    if "script" in kinds:
        rows = conn.execute(
            "SELECT s.package, s.full_name, s.inative, s.decoded_ok, substr(s.body, 1, 240) AS snippet "
            "FROM scripts_fts f JOIN scripts s ON s.id = f.rowid "
            "WHERE scripts_fts MATCH ? LIMIT ?",
            (fts, limit),
        ).fetchall()
        out["scripts"] = [dict(r) for r in rows]
    if "layout" in kinds:
        rows = conn.execute(
            "SELECT l.class_name, l.field_offset, l.field_size, l.field_type, l.field_name, l.bit_index, l.detail "
            "FROM layouts_fts f JOIN layouts l ON l.id = f.rowid "
            "WHERE layouts_fts MATCH ? LIMIT ?",
            (fts, limit),
        ).fetchall()
        out["layouts"] = [dict(r) for r in rows]
    if "native" in kinds:
        rows = conn.execute(
            "SELECT n.raw_name, n.script_class, n.func_name, n.address, n.inative, n.decomp_file "
            "FROM natives_fts f JOIN natives n ON n.id = f.rowid "
            "WHERE natives_fts MATCH ? LIMIT ?",
            (fts, limit),
        ).fetchall()
        out["natives"] = [dict(r) for r in rows]
    if "swf" in kinds:
        rows = conn.execute(
            "SELECT i.movie_path, i.item_kind, i.sprite_id, i.frame_idx, i.name, i.detail "
            "FROM swf_fts f JOIN swf_items i ON i.id = f.rowid "
            "WHERE swf_fts MATCH ? LIMIT ?",
            (fts, limit),
        ).fetchall()
        out["swf"] = [dict(r) for r in rows]
    if "shader" in kinds:
        rows = conn.execute(
            "SELECT g.shader_type, g.stage, g.bytecode_bytes, g.params_text "
            "FROM shaders_fts f JOIN global_shaders g ON g.id = f.rowid "
            "WHERE shaders_fts MATCH ? LIMIT ?",
            (fts, limit),
        ).fetchall()
        out["shaders"] = [dict(r) for r in rows]
    return out


def query_script(conn: sqlite3.Connection, pattern: str, limit: int = 10) -> list[dict[str, Any]]:
    rows = conn.execute(
        "SELECT package, class_name, func_name, full_name, flags, inative, decoded_ok, calls_json, body "
        "FROM scripts WHERE full_name LIKE ? OR func_name LIKE ? ORDER BY length(full_name) LIMIT ?",
        (f"%{pattern}%", f"%{pattern}%", limit),
    ).fetchall()
    return [dict(r) for r in rows]


def query_layout(conn: sqlite3.Connection, cls: str, offset: int | None = None) -> list[dict[str, Any]]:
    if offset is not None:
        rows = conn.execute(
            "SELECT class_name, total_size, alignment, field_offset, field_size, field_type, "
            "field_name, bit_index, detail FROM layouts "
            "WHERE (class_name LIKE ? OR class_name LIKE ?) AND field_offset = ? "
            "ORDER BY class_name, field_offset, bit_index",
            (cls, f"%.{cls}", offset),
        ).fetchall()
        if not rows:
            rows = conn.execute(
                "SELECT class_name, total_size, alignment, field_offset, field_size, field_type, "
                "field_name, bit_index, detail FROM layouts "
                "WHERE class_name LIKE ? AND field_offset = ? "
                "ORDER BY class_name, field_offset, bit_index LIMIT 50",
                (f"%{cls}%", offset),
            ).fetchall()
        return [dict(r) for r in rows]
    rows = conn.execute(
        "SELECT class_name, total_size, alignment, field_offset, field_size, field_type, "
        "field_name, bit_index, detail FROM layouts "
        "WHERE class_name = ? OR class_name LIKE ? "
        "ORDER BY class_name, field_offset, bit_index",
        (cls, f"%.{cls}"),
    ).fetchall()
    if not rows:
        rows = conn.execute(
            "SELECT class_name, total_size, alignment, field_offset, field_size, field_type, "
            "field_name, bit_index, detail FROM layouts "
            "WHERE class_name LIKE ? ORDER BY class_name, field_offset, bit_index LIMIT 200",
            (f"%{cls}%",),
        ).fetchall()
    return [dict(r) for r in rows]


def query_native(conn: sqlite3.Connection, pattern: str, limit: int = 25) -> list[dict[str, Any]]:
    if "." in pattern:
        cls, fn = pattern.rsplit(".", 1)
        rows = conn.execute(
            "SELECT raw_name, cpp_class, script_class, func_name, address, inative, "
            "decomp_file, callers_json, callees_json FROM natives "
            "WHERE script_class LIKE ? AND func_name LIKE ? LIMIT ?",
            (f"%{cls}%", f"%{fn}%", limit),
        ).fetchall()
    else:
        rows = conn.execute(
            "SELECT raw_name, cpp_class, script_class, func_name, address, inative, "
            "decomp_file, callers_json, callees_json FROM natives "
            "WHERE raw_name LIKE ? OR func_name LIKE ? OR script_class LIKE ? LIMIT ?",
            (f"%{pattern}%", f"%{pattern}%", f"%{pattern}%", limit),
        ).fetchall()
    return [dict(r) for r in rows]


def query_swf(conn: sqlite3.Connection, pattern: str, limit: int = 40) -> list[dict[str, Any]]:
    rows = conn.execute(
        "SELECT movie_path, package, item_kind, sprite_id, frame_idx, name, detail "
        "FROM swf_items WHERE movie_path LIKE ? OR name LIKE ? OR detail LIKE ? "
        "ORDER BY movie_path, sprite_id, frame_idx LIMIT ?",
        (f"%{pattern}%", f"%{pattern}%", f"%{pattern}%", limit),
    ).fetchall()
    return [dict(r) for r in rows]


def query_shader(conn: sqlite3.Connection, pattern: str, limit: int = 25) -> list[dict[str, Any]]:
    rows = conn.execute(
        "SELECT shader_type, stage, platform, frequency, bytecode_bytes, params_json "
        "FROM global_shaders WHERE shader_type LIKE ? OR params_text LIKE ? "
        "ORDER BY shader_type LIMIT ?",
        (f"%{pattern}%", f"%{pattern}%", limit),
    ).fetchall()
    out = []
    for r in rows:
        d = dict(r)
        d["params"] = json.loads(d.pop("params_json"))
        out.append(d)
    return out


def query_bundle(conn: sqlite3.Connection, keywords: list[str], limit: int = 8) -> dict[str, Any]:
    combined = " ".join(keywords)
    return {
        "keywords": keywords,
        "hits": query_search(conn, combined, kind=None, limit=limit),
    }


def _default_cooked() -> Path:
    bl2 = os.environ.get("OPENWILLOW_BL2", "")
    if bl2:
        return Path(bl2) / "WillowGame" / "CookedPCConsole"
    return Path("C:/Program Files (x86)/Steam/steamapps/common/Borderlands 2/WillowGame/CookedPCConsole")


def _default_analysis_out() -> Path:
    base = os.environ.get("OPENWILLOW_ANALYSIS", "")
    if base:
        return Path(base) / "out"
    return Path.home() / "bl2-analysis" / "out"


def _print_result(data: Any, as_json: bool) -> None:
    if as_json:
        print(json.dumps(data, indent=2))
        return
    if isinstance(data, dict):
        for k, v in data.items():
            if isinstance(v, list):
                print(f"=== {k} ({len(v)}) ===")
                for row in v:
                    print(" ", json.dumps(row))
            else:
                print(f"{k}: {v}")
    elif isinstance(data, list):
        print(f"({len(data)} matches)")
        for row in data:
            if isinstance(row, dict) and "body" in row:
                print(f"--- {row['package']}: {row['full_name']} (inative={row['inative']}) ---")
                print(row["body"])
            elif isinstance(row, dict) and "field_offset" in row:
                bit = f" bit {row['bit_index']}" if row["bit_index"] is not None else ""
                print(
                    f"  +0x{row['field_offset']:04x} ({row['field_size']:>2}B) "
                    f"{row['field_type']:<22} {row['field_name']}{bit}  {row['detail']}"
                )
            else:
                print(" ", json.dumps(row))
    else:
        print(data)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="BL2_ReBased local SQLite+FTS5 Truth Index & query CLI")
    parser.add_argument("--db", type=Path, default=DEFAULT_DB_PATH, help="SQLite DB path (under local/)")
    sub = parser.add_subparsers(dest="cmd", required=True)

    p_build = sub.add_parser("build", help="Build the local SQLite+FTS5 Truth Index")
    p_build.add_argument("--cooked", type=Path, default=_default_cooked())
    p_build.add_argument("--analysis", type=Path, default=_default_analysis_out())
    p_build.add_argument("--json", action="store_true")

    p_stats = sub.add_parser("stats", help="Show Truth Index counts")
    p_stats.add_argument("--json", action="store_true")

    p_search = sub.add_parser("search", help="Unified FTS5 search across all 5 truth layers")
    p_search.add_argument("query")
    p_search.add_argument("--kind", choices=["script", "layout", "native", "swf", "shader"])
    p_search.add_argument("--limit", type=int, default=15)
    p_search.add_argument("--json", action="store_true")

    p_script = sub.add_parser("script", help="Query disassembled UnrealScript functions")
    p_script.add_argument("pattern")
    p_script.add_argument("--limit", type=int, default=5)
    p_script.add_argument("--json", action="store_true")

    p_layout = sub.add_parser("layout", help="Query 32-bit class/struct field offsets")
    p_layout.add_argument("cls")
    p_layout.add_argument("--offset", default=None, help="Filter by hex or dec offset (e.g. 0x44)")
    p_layout.add_argument("--json", action="store_true")

    p_native = sub.add_parser("native", help="Query registered C++ natives")
    p_native.add_argument("pattern")
    p_native.add_argument("--limit", type=int, default=25)
    p_native.add_argument("--json", action="store_true")

    p_swf = sub.add_parser("swf", help="Query Scaleform SWF UI clip hierarchies, coords & labels")
    p_swf.add_argument("pattern")
    p_swf.add_argument("--limit", type=int, default=40)
    p_swf.add_argument("--json", action="store_true")

    p_shader = sub.add_parser("shader", help="Query GlobalShaderCache SM3 shaders & CTAB bindings")
    p_shader.add_argument("pattern")
    p_shader.add_argument("--limit", type=int, default=25)
    p_shader.add_argument("--json", action="store_true")

    p_bundle = sub.add_parser("bundle", help="One-shot multi-layer Feature Truth Bundle")
    p_bundle.add_argument("keywords", nargs="+")
    p_bundle.add_argument("--limit", type=int, default=8)
    p_bundle.add_argument("--json", action="store_true")

    args = parser.parse_args(argv)
    if args.cmd == "build":
        res = build_index(args.cooked, args.analysis, args.db)
        _print_result(res, args.json)
        return 0

    if not args.db.is_file():
        print(f"Truth index missing: {args.db}. Run: python tools/bl2_truth.py build", file=sys.stderr)
        return 2

    conn = sqlite3.connect(str(args.db))
    conn.row_factory = sqlite3.Row
    try:
        if args.cmd == "stats":
            rows = conn.execute("SELECT key, value FROM meta ORDER BY key").fetchall()
            _print_result({r["key"]: r["value"] for r in rows}, args.json)
        elif args.cmd == "search":
            _print_result(query_search(conn, args.query, args.kind, args.limit), args.json)
        elif args.cmd == "script":
            _print_result(query_script(conn, args.pattern, args.limit), args.json)
        elif args.cmd == "layout":
            off = int(args.offset, 0) if args.offset is not None else None
            _print_result(query_layout(conn, args.cls, off), args.json)
        elif args.cmd == "native":
            _print_result(query_native(conn, args.pattern, args.limit), args.json)
        elif args.cmd == "swf":
            _print_result(query_swf(conn, args.pattern, args.limit), args.json)
        elif args.cmd == "shader":
            _print_result(query_shader(conn, args.pattern, args.limit), args.json)
        elif args.cmd == "bundle":
            _print_result(query_bundle(conn, args.keywords, args.limit), args.json)
    finally:
        conn.close()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
