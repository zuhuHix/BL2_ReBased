# OpenWillow Modding SDK (`--mod-dir` Architecture)

AI-assisted (Antigravity / Gemini 4 Neon).

> **Base game required (`AGENTS.md` Rule 11):** OpenWillow mods strictly overlay and extend the
> player's own legitimately installed copy of Borderlands 2. The SDK verifies that the base
> installation's cooked folder and core packages (`Core.upk`, `Engine.upk`, `WillowGame.upk`) are
> present via `ModRegistry::discover_for_install`; mods can never bypass the installed-game
> requirement.
>
> **Verification status (`AGENTS.md` Rule 7):** The `mod.json` schema, Naga WGSL override hooks,
> open media cue routing, and balance bounds are OpenWillow host extensions (not original 32-bit
> `Borderlands2.exe` features) and remain **`UNVERIFIED`** against the running original game.

## Why OpenWillow Enables New Content

Because OpenWillow is a native 64-bit Rust + `wgpu` engine whose runtime systems
(`KismetRuntime`, `EnemyBlueprint`, and `CollisionWorld`) are map-agnostic and data-driven, mods
can add content that was impractical or impossible inside the original 32-bit executable:

- **Custom `.upk` maps and loading cards** without hardcoded map-name tables.
- **Custom native `.wgsl` material, post-process, and VFX shaders** validated ahead of time with
  Naga (`wgpu::naga`).
- **Open audio and video formats** (`.mp4`, `.webm`, `.mkv`, `.ogg`, `.wav`, `.flac`, plus `.bik`)
  for intros, cutscenes, and custom audio cues.
- **Data-driven enemy and weapon balance overlays** with strict finite and range checks.

## Directory Layout

> **CLI integration note:** The core discovery, sandboxing, Naga WGSL validation, and balance
> overlay API is currently exposed via `ow_host::mod_sdk::ModRegistry::discover_for_install`
> (and `ModRegistry::discover`). Passing `--mod-dir` directly to the `ow-host` CLI binary lands in
> the follow-up CLI wiring step.

Configure one or more `--mod-dir` directories (up to `MAX_MOD_DIRS = 16`). Each directory may
either be a single mod folder containing `mod.json` or a parent folder holding up to
`MAX_MODS_PER_DIR = 64` mod subfolders (scanning fails fast above `MAX_DIR_SCAN_ENTRIES = 1024`
directory entries):

```text
my_mods/
  arena_pack/
    mod.json
    maps/
      CustomArena_P.upk
    cards/
      arena_loading.png
    shaders/
      cel_ice.wgsl
    vfx/
      nova_ring.wgsl
    media/
      intro_custom.webm
      arena_theme.ogg
    balance/
      combat.json
  high_contrast_patch/
    mod.json
    shaders/
      cel_ice_v2.wgsl
```

### Deterministic Load Order

Discovered mods are sorted globally by:

1. `load_order` ascending (`i32`, default `0`), then
2. normalized lowercase `id` lexicographically.

Duplicate `id` values are rejected. For any shared key (map ID, loading card, material/post-process
shader, VFX shader, media cue, or balance entry), **later mods override earlier mods**, and all
mods overlay the base game install. Enemy and weapon balance overlays merge field-by-field so a
small patch mod can adjust `hp_multiplier` without erasing another mod's movement or cylinder
overrides.

## `mod.json` Schema (`schema_version: 1`)

```json
{
  "schema_version": 1,
  "id": "arena_pack",
  "name": "Custom Arena Pack",
  "version": "1.0.0",
  "author": "Example Modder",
  "description": "Adds a custom map, WGSL shader, open media cue, and balance overlay.",
  "load_order": 10,
  "maps": [
    {
      "map_id": "CustomArena_P",
      "title": "Frostbite Arena",
      "package": "maps/CustomArena_P.upk",
      "loading_image": "cards/arena_loading.png",
      "tips": [
        "Use cover during shield recharge.",
        "Elemental damage matches shield and armor bars."
      ]
    }
  ],
  "loading_cards": [
    {
      "map_id": "CustomArena_P",
      "image": "cards/arena_loading.png",
      "title": "Frostbite Arena",
      "tips": ["Optional standalone loading card override."]
    }
  ],
  "shaders": [
    {
      "target_material": "M_IceFloor",
      "kind": "material",
      "wgsl": "shaders/cel_ice.wgsl"
    }
  ],
  "vfx": [
    {
      "vfx_id": "VFX_NovaRing",
      "wgsl": "vfx/nova_ring.wgsl"
    }
  ],
  "media": [
    { "cue": "2K_logo", "path": "media/intro_custom.webm" },
    { "cue": "ArenaTheme", "path": "media/arena_theme.ogg" }
  ],
  "balance": [
    "balance/combat.json"
  ]
}
```

### Custom Maps on the Generic Engine

Every map entry registers a relative `.upk` (or `.umap`) package plus optional `.png`/`.jpg`/`.jpeg`
loading screen artwork, display title, and tip list. Because OpenWillow's `KismetRuntime`,
`EnemyBlueprint`, and `CollisionWorld` read cooked package data generically, custom maps do not
require code changes or hardcoded map-name branches.

### Naga-Validated `.wgsl` Shaders and VFX

Each `shaders` entry (`kind`: `"material"`, `"postprocess"`, or `"vfx"`) and each `vfx` entry
points to a `.wgsl` file inside the mod root. During `ModRegistry::discover`, every `.wgsl` source
is parsed with `wgpu::naga::front::wgsl::parse_str` and validated with
`wgpu::naga::valid::Validator::new(ValidationFlags::all(), Capabilities::default())`. Syntax, type,
and validation errors return `ModSdkError::InvalidWgslShader` with a formatted diagnostic message
instead of crashing `wgpu` at render time.

### Open Media Overrides

Each `media` entry maps a case-insensitive cue key (such as `"2K_logo"`, `"MegaIntro"`, a custom
cutscene ID, or an audio cue key) to a file inside the mod root:

- **Video extensions:** `.mp4`, `.webm`, `.mkv`, `.bik`
- **Audio extensions:** `.ogg`, `.wav`, `.flac`

### Balance Overlays (`balance` array of `.json` paths OR inline `balance` object)

In `mod.json`, the `"balance"` field accepts **either** an array of relative `.json` file paths
(as shown above) **or** a single inline JSON object with `"enemies"` and/or `"weapons"` maps (not
both in the same field). Duplicate keys within a single balance overlay that differ only in ASCII
case (for example `"CustomBrute"` and `"custombrute"`) are rejected as manifest errors.

```json
{
  "enemies": {
    "CustomBrute": {
      "display_name": "Frost Brute",
      "hp_multiplier": 2.0,
      "max_speed_uu_s": 650.0,
      "cylinder_radius_uu": 42.0,
      "cylinder_half_height_uu": 90.0
    }
  },
  "weapons": {
    "CustomRepeater": {
      "display_name": "Cryo Repeater",
      "damage": 75.0,
      "damage_multiplier": 1.25,
      "fire_rate_rps": 7.5,
      "magazine_size": 24,
      "reload_seconds": 1.5
    }
  }
}
```

Every numeric field is checked to be finite (no `NaN` or `Inf`), non-negative, and within engine
safety bounds:

| Field | Allowed Range |
|---|---|
| `enemies.*.hp_multiplier` | `0.05 ..= 100.0` |
| `enemies.*.max_speed_uu_s` | `0.0 ..= 2500.0` |
| `enemies.*.cylinder_radius_uu` | `1.0 ..= 1000.0` |
| `enemies.*.cylinder_half_height_uu` | `1.0 ..= 1500.0` |
| `weapons.*.damage` | `0.0 ..= 1_000_000.0` |
| `weapons.*.damage_multiplier` | `0.05 ..= 100.0` |
| `weapons.*.fire_rate_rps` | `0.05 ..= 100.0` |
| `weapons.*.magazine_size` | `1 ..= 1000` |
| `weapons.*.reload_seconds` | `0.05 ..= 30.0` |

## Security, Sandboxing, and Hard Limits

- **Strict path confinement:** Every relative asset path in `mod.json` rejects absolute paths,
  leading `/` or `\`, drive/UNC/ADS colon prefixes (`C:`, `\\server\`, `file:stream`), `.` and `..`
  components, trailing `.` or space characters on path segments, Windows reserved device names
  (`CON`, `PRN`, `AUX`, `NUL`, `COM1`–`COM9`, `LPT1`–`LPT9`, with or without extensions), NUL bytes,
  and control characters. Targets are canonicalized and verified with `starts_with(&mod_root)` so
  symlinks or directory junctions escaping the mod root are refused. File reads open a single
  handle, verify `is_file()`, and cap bytes with `Read::take(limit + 1)`.
- **Bounded memory and discovery caps:**
  - `MAX_MOD_DIRS = 16`
  - `MAX_MODS_PER_DIR = 64`
  - `MAX_DIR_SCAN_ENTRIES = 1024`
  - `MAX_MANIFEST_BYTES = 262_144` (256 KiB)
  - `MAX_SHADER_BYTES = 524_288` (512 KiB per file)
  - `MAX_TOTAL_SHADER_BYTES_PER_MOD = 4_194_304` (4 MiB distinct shaders per mod; canonical paths deduplicated via `Arc<str>`)
  - `MAX_TOTAL_SHADER_BYTES_REGISTRY = 33_554_432` (32 MiB distinct shaders across all mods)
  - `MAX_BALANCE_JSON_BYTES = 1_048_576` (1 MiB)
  - `MAX_MOD_ENTRIES_PER_MOD = 512`
- **No dynamic native code loading:** Mods supply declarative JSON, `.upk` packages, Naga-validated
  WGSL shaders, and open media assets — never `.dll`/`.so` binaries.
