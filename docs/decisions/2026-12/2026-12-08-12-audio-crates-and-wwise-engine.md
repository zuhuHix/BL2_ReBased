## 2026-12-08: Maintainer-approved audio crates, clean-room Wwise reader, and real-time audio engine

AI-assisted (Antigravity / Gemini 4 Neon). Lane `A1` (`lane/a1-wwise-audio-crates`).

### Maintainer approval and scope

On 2026-12-08 the maintainer (`zuhuHix`) explicitly approved adding three permissive audio crates ONLY to
`crates/ow-host/Cargo.toml` (`[dependencies]`), matching the precedent of `wgpu`, `winit`, and embedded Ruffle:

- `cpal = "=0.18.2"` (`Apache-2.0`, crates.io): cross-platform audio output (WASAPI on Windows);
- `lewton = "=0.10.2"` (`MIT OR Apache-2.0`, crates.io): pure-Rust Ogg Vorbis PCM decoder;
- `ww2ogg = "=0.1.0"` (`BSD-3-Clause`, crates.io): pure-Rust Wwise RIFF/RIFX `.wem` -> Ogg Vorbis converter with
  packed standard and aoTuV 6.03 codebook libraries.

No third-party crate was added to `ow-assets` or any other library crate. `LICENSE`, `ROADMAP.md`,
`crates/ow-container/`, `crates/ow-package/`, and `src/` were not modified.

### What changed

- **`crates/ow-host/Cargo.toml` and `Cargo.lock`**: added `cpal = "=0.18.2"`, `lewton = "=0.10.2"`, and
  `ww2ogg = "=0.1.0"` in `ow-host`'s `[dependencies]` only (default features). `Cargo.lock` grew from 440 to 454
  third-party packages (+14 crates.io packages, 0 existing packages changed or removed; 300 compiled on Windows,
  441 reached across all targets, 13 locked-only). Every newly added crate is permissively licensed; zero copyleft
  or copyleft-optional crates were added.
- **`THIRD_PARTY.md`**: added section "Audio playback and Wwise Vorbis decoding crates: cpal, lewton, ww2ogg
  (maintainer approval 2026-12-08)" recording exact versions, licences, crates.io sources, transitive closure counts,
  and licence audit results.
- **`tests/crate_edges_test.py`**: added `cpal`, `lewton`, and `ww2ogg` to `ENGINE_CRATES` pinned to their exact
  crates.io versions in `ow-host`'s `[dependencies]` only, and added `test_audio_crates_host_only_and_exact_pin_rule`
  proving that library crates (e.g., `ow-assets`), non-`[dependencies]` tables, unpinned versions, and git overrides
  are rejected.
- **`crates/ow-assets/src/wwise.rs` + `crates/ow-assets/src/wwise/tests.rs`** (`pub mod wwise;` in
  `crates/ow-assets/src/lib.rs`): implemented a clean-room, stdlib + `ow-core`-only Wwise `.pck`/`.bnk` reader
  following `docs/verification/SLICE_AUDIO_CHAIN.md`:
  - `fnv1_32(name: &str) -> u32`: 32-bit FNV-1 of the ASCII-lowercased name (multiply by `0x0100_0193`, XOR byte,
    offset basis `0x811c_9dc5`).
  - `PckArchive`: parses `AKPK` headers (language map, bank table, streaming table, externals table) and reads bank /
    stream / arbitrary byte ranges on demand with strict bounds checks and zero full-file copies.
  - `WwiseBank`: parses `BKHD`, `DIDX`, `DATA`, `STID`, and `HIRC` (Event `0x04`, Action `0x03`, Sound `0x02`,
    `RanSeqCntr` `0x05`, `SwitchCntr` `0x06`, `ActorMixer` `0x07`, `LayerCntr` `0x09`) for BL2 bank version 62;
    supports metadata-only indexing from a seekable reader without loading `DATA` payloads.
  - `WwiseAudioStore`: opens the four base-game archives (`Audio_Banks.pck`, `Audio_Streaming.pck`,
    `English(US)/Audio_Banks.pck`, `English(US)/Audio_Streaming.pck` via `ow_core::install::resolve`), indexes all
    banks and streaming entries, resolves events by name or ID (with fallback stripping the UE3 `AkEvent` `"Ak_"`
    prefix when the exact name is absent), and reads `.wem` bytes from either `DIDX`+`DATA` or streaming `.pck`.
- **`crates/ow-host/src/audio.rs` + `crates/ow-host/src/audio/tests.rs`** (`pub mod audio;` in
  `crates/ow-host/src/lib.rs`): implemented the real-time audio decoder, stereo software mixer, and `cpal` output
  engine:
  - `decode_wem_to_pcm`: converts Wwise Vorbis `.wem` (`0xFFFF`) via `ww2ogg` (`CodebookLibrary::aotuv_codebooks()`
    primary, with `default_codebooks()` fallback) and decodes Ogg Vorbis packets to `f32` PCM via `lewton`, plus
    plain uncompressed PCM/float WAV (`0x0001` / `0x0003`) fallback and linear resampling to the output device rate.
  - `AudioMixer`: mutex-guarded stereo `f32` mixer with up to 32 concurrent one-shot voices (gain, pan, oldest-voice
    eviction, `[-1.0, 1.0]` clamping) and named looping ambience voices (`BTreeMap<String, _>`).
  - `AudioEngine`: wraps `Option<cpal::Stream>`, `Arc<Mutex<AudioMixer>>`, `Option<WwiseAudioStore>`, and a per-source
    `BTreeMap<WwiseSourceRef, Arc<PcmClip>>` cache so all decoding and resampling happen once off the audio callback
    thread. `AudioEngine::new_optional` degrades cleanly to a silent/headless mixer whenever no audio output device
    or archive set is available.

### Verification and real BL2 `.wem` decode proof

- **Crate-edge and static rule checks (`python tests/crate_edges_test.py`)**: `21/21 OK` (including negative tests
  for `ww2ogg`, `cpal`, and `lewton`, and N2/N3/N6/N7/R3 checks across the workspace).
- **Synthetic unit tests (`$env:CARGO_PROFILE_DEV_DEBUG=0; cargo test -p ow-assets -p ow-host --locked -j 8`)**:
  all synthetic tests in `ow-assets` (including 4 new `wwise` tests) and `ow-host` (including 5 new `audio` tests)
  passed with 0 failures.
- **Real BL2 install tests (`-- --ignored --nocapture` against the local Borderlands 2 installation)**:
  - `ow-assets::wwise::tests::real_install_indexes_banks_and_resolves_slice_events`: indexed 4 `.pck` archives, 100
    banks, 15,252 streaming sounds, and 8,013 distinct events in **125 ms** (< 250 ms target), matching
    `SLICE_AUDIO_CHAIN.md` counts exactly. Verified `Startup_SFX` (`0xf3949abc`, bank v62) and `Sanctuary_P_SFX`
    (`0x425d3044`, bank v62) and extracted valid `RIFF`/`WAVE` `0xFFFF` `.wem` blobs for all 11 distinct sources
    across `Ak_Play_Wep_Pistol_Maliwan_Shot` (5 in-bank), `Ak_Play_Door_Wood_Open`, `Ak_Play_Door_Wood_Close`,
    `Ak_Play_Obj_Pickup_Equip_Pistol`, `Ak_Play_Wep_Pistol_Maliwan_Clip_Out`, `Ak_Play_Wep_Pistol_Maliwan_Clip_In`,
    and streamed dialog `Ak_Play_VOSQ_RockPaperGeno_01_EchoX_Marcus`.
  - `ow-host::audio::tests::real_install_decodes_bl2_wem_files_and_verifies_codebooks_and_mixer`:
    - **Codebook verification**: `CodebookLibrary::aotuv_codebooks()` decoded **11/11** real BL2 `.wem` files cleanly
      and passed `ww2ogg::validate` **11/11**; `CodebookLibrary::default_codebooks()` succeeded **0/11** (validate
      **0/11**).
    - **Exact frame-count parity**: every decoded clip matched its `.wem` header's `vorbis_samples` count to the
      exact frame (`39,699`, `39,690`, `39,651`, `39,649`, `39,675` frames at 44.1 kHz 2ch for Maliwan pistol shot,
      durations 0.899–0.900 s, peaks 1.0521–1.1150; `32,085` frames at 32 kHz 1ch / 1.003 s / peak 0.6507 for
      `Door_Wood_Open`; `61,300` frames at 44.1 kHz 1ch / 1.390 s / peak 1.0255 for `Door_Wood_Close`; `17,405` frames
      at 44.1 kHz 1ch / 0.395 s / peak 0.6303 for `Pickup_Equip_Pistol`; `8,703` frames / 0.197 s / peak 0.5314 for
      `Clip_Out`; `22,815` frames / 0.517 s / peak 0.5674 for `Clip_In`; `847,962` frames at 48 kHz 1ch / 17.666 s /
      peak 0.8728 for streamed Marcus dialog `01_EchoX_Marcus`).
    - **Cached re-trigger latency**: **12 microseconds** (< 1 ms target); mixed 100 ms stereo output peak `1.0000`.
- **UNVERIFIED / not yet checked in-game**: container variation selection rules (`RanSeqCntr` / `SwitchCntr` /
  `LayerCntr` runtime state/switch routing), HIRC container child extraction heuristic vs full v62 parameter layout,
  and perceptual listening / game mix levels (buses, attenuation, RTPC, ducking). Nothing here was listened to in
  real-game playback.
