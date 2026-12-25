# Dependency provenance

## LZO decoder: lzokay (vendored)

- Author: Jack Andersen, copyright 2018.
- Source: https://github.com/jackoalan/lzokay
- Vendored files: `third_party/lzokay/lzokay.cpp`, `lzokay.hpp`, `LICENSE`.
  Compared byte-for-byte against upstream `master` at commit
  `db2df1fcbebc2ed06c10f727f72567d40f06a2be` on 2026-09-10; no local edits.
  SHA-256 of the vendored copies:
  `lzokay.cpp` `2f4ab24a24a65766f05e2aa60361c624d1a1b80e73164d2248300e0701d91e91`,
  `lzokay.hpp` `0a6165e6726f27c1abfc1b1bb0613b1a839f4285d5cd6108d62d63cc713645c7`.
- License: MIT, per the vendored `LICENSE` file.
- API used: `lzokay::decompress` with an explicit output capacity. The decoder
  reports input/output overruns as error results; the container reader treats
  any non-success result or short output as a malformed block.

Controlled by `OPENWILLOW_LZO` (default ON). `-DOPENWILLOW_LZO=OFF` builds a
decoder-free reader that accepts only decompressed packages and rejects
compressed inputs with an actionable message; the container, assets and
compressed-package tests are then skipped. lzokay is a clean-room LZO1X
implementation and is not a derivative of the GPL LZO library.

## Superseded: miniLZO 2.10 (removed)

The reader previously fetched Oberhumer's miniLZO 2.10 (GPL-2.0-or-later,
archive SHA-256 `eb4ce543aad19533c83550746e0e9d7bcf716b35a42429e3ba17d60fa0f3e47a`)
behind `OPENWILLOW_RESEARCH_LZO`. That option, the FetchContent download and
the GPL dependency are gone. The switch was made because lzokay decodes all
installed code packages byte-for-byte identically and removes the GPL
question from every enabled build. No miniLZO code was translated into
this repository.

## Format references (read, not copied)

Static mesh, `Texture2D` and bulk-data layouts in `src/assets.hpp` were
worked out against UE Viewer (umodel) sources by Konstantin Nosov,
https://github.com/gildor2/UEViewer (MIT), read locally as a format
reference (`UnMesh3.cpp`, `UnTexture3.cpp`, `UnPackage3.cpp`). No functions
were copied or translated; the C++ here is an independent implementation of
the serialization order those files document. If UE Viewer code is ever
copied in, its MIT notice must be added alongside lzokay's.

Audiokinetic's public Wwise SDK documentation (Audiokinetic Inc., the Wwise
documentation library reached from https://www.audiokinetic.com/) is a format
reference for the audio work, approved by the maintainer on 2026-11-12. It is
read to learn the sound-bank structure fields for the bank version the game
uses (version 62, `docs/verification/SLICE_AUDIO_CHAIN.md`). Seen on
2026-11-12: the library opened without an account, its version list showed no
version before Wwise 2021.1.14, and the addresses tried for two older versions
(2019.2.15, 2016.2.6) led to the current documentation. So it is assumed, not
checked, that the public library does not cover bank version 62; the approval
covers the public documentation only. Which Wwise release wrote bank version
62, and whether the public pages describe the bank's fields at all: not
checked. Terms: as read once on 2026-11-12, Audiokinetic's site Terms of Use
(last updated 2026-07-15) say the site's material belongs to Audiokinetic or
its licensors, allow copying or printing a document only for internal
reference or personal use, forbid distributing what is copied, and forbid
robots or other automatic copying of pages. They allow links to the home page
and forbid deep links that would suggest endorsement by Audiokinetic, so only
the home page is linked here. This summary comes from that one reading, was
not re-checked, and may be incomplete. The version check was made on
2026-11-12 by fetching six documentation and terms pages with a script, before
the terms had been read; the copies sat in a scratch folder outside the
repository and were deleted the same day. After that, during review, a tool
tried once more to fetch the terms page; the site refused it, so nothing was
received. From this decision on, pages of that site are read by a person in a
browser only: no agent or tool fetches them, and nothing is saved. So this
reference is for the maintainer's own reading, and notes from it reach the
project in the maintainer's own words. Nothing is copied: no SDK download, no
SDK headers or code, no text copied, and no account was created.

## Oracles (run, not copied)

UE Viewer (umodel) is additionally *run* as a comparison oracle against the
user's installed game: `-list` for export tables and `-export -gltf -png` for
meshes and textures. Its output tree is read and compared with ours by
`tools/crosscheck_umodel.py` and `tools/crosscheck_umodel_assets.py`. No code
is copied or translated, the reader does not link or depend on it, and it is a
developer tool rather than a build or runtime dependency. This is a different
relationship from the format reference above and is recorded separately so the
distinction stays explicit.

OpenBLCMM (https://github.com/BLCM/OpenBLCMM, GPL-3.0) ships the output of the
game's own `obj dump` console command: an SQLite index into per-class dump
files packed in a data jar. `tools/blcmm_dumps.py` reads that data from the
user's installed copy as an observed-game-behaviour reference, and
`tools/crosscheck_blcmm_dumps.py` compares it with our decode. No OpenBLCMM
code was read, copied or translated, and no dump text is redistributed: it is
game-derived data and stays under ignored `local/`, like every other extract.

## Python research decoder (resolved 2026-09-13)

`research/native_count.py` originally carried an LZO1X decompressor that
described itself as a faithful port of miniLZO (GPL-2.0-or-later) with no
recorded upstream version. That function was removed on 2026-09-13 and
replaced by an independent implementation written from the public LZO1X
instruction-format description, with lzokay (MIT) consulted for instruction
semantics only; no code from miniLZO, LZO, or lzokay was copied or translated
into it. The replacement was verified byte-for-byte against the C++ lzokay
path on all nine installed code packages and reproduces the recorded function
census exactly (20,119 functions; 7,141 native; 12,978 script; 2,453 events).
It remains a local comparison oracle and is never linked into the C++ reader.
The earlier function survives only in git history, which is noted here so the
provenance record is complete.

The container/table layouts are recorded in the existing workspace research.
No game binaries, leaked source, or third-party UE3 source were used.

## External community tools used locally

These tools are not dependencies of the project and are kept outside the
repository. They are used against the maintainer's own game installation; no
game-derived output is tracked.

### UModel / UE Viewer

- Source: https://github.com/gildor2/UEViewer
- Official project/download information: https://www.gildor.org/en/projects/umodel
- Local source commit: `a0bfb468d42be831b126632fd8a0ae6b3614f981`
- Local binary: UModel build 1590, SHA-256
  `13502E5A4D8F6B5F32252AFEBD6360F7302CCFACCF6B8DDA65BEFF0BE2D364A0`
- License: MIT, as supplied by the upstream `LICENSE.txt`.
- Use: external package listing, visual inspection and export benchmark.
- No source was copied or translated into this repository. If that changes,
  update this file and preserve the upstream notice before making the change.

### Gildor BuildTools

- Source: https://github.com/gildor2/BuildTools
- Use: external build helper for the UModel source tree.
- The repository contains public-domain helper scripts and GPL-covered MSys2
  binary components. It remains outside this repository and is not linked or
  vendored here.

### UPK Explorer

- Project/download page: https://www.nexusmods.com/site/mods/587
- Use: optional secondary UE2/UE3 inspection and conversion tool under
  consideration; it is not required for the first UModel path.
- The current distribution is authenticated on Nexus Mods and its standalone
  redistribution terms have not been established here. It is not vendored or
  silently redistributed by this project.

### GPL research references

UE Explorer (GPL-3.0) and UPKUtils (GPL-2.0) may be consulted as external
research references only. No code from either project is copied into this MIT
repository. Any future code reuse requires a separate maintainer license
decision before implementation.

### OpenBLCMM and its BL2 datapack

- Source: https://github.com/BLCM/OpenBLCMM (GPL-3.0), release v1.4.1,
  `OpenBLCMM-1.4.1-Windows.zip` SHA-256
  `bbe9d09a3373de7f20b2f138b865baed762f2a8e6ef9b50738966f4095bc4000`.
- Datapack: https://github.com/BLCM/OpenBLCMM-Data release 2023-04-21-01,
  `blcmm_data_BL2-2023-04-20-01.jar` SHA-256
  `8bf07971904ed9d511586e11adcc4e676fbeda546994b439456860fcce2457bc`.
- Local: `%USERPROFILE%/Tools/OpenBLCMM/`; `data.db` extracted to
  `%LOCALAPPDATA%/OpenBLCMM/extracted-data/BL2/`.
- Use: observed-game oracle read by `tools/blcmm_dumps.py` (see "Oracles").
  No code copied; no dump text tracked.

### Ruffle (Flash player) - benchmark candidate for BL2's UI movies

- Source: https://github.com/ruffle-rs/ruffle, license MIT OR Apache-2.0
  (upstream `LICENSE.md`).
- Local binary: `nightly-2026-09-26`, `ruffle-nightly-2026_09_26-windows-x86_64.zip`
  SHA-256 `a3f2a75b63a84f7a5600733f9c39ea9d6b9a4d6e703b26c5d92ead470184aa5b`,
  unpacked to `%USERPROFILE%/Tools/Ruffle/nightly-2026-09-26/`.
- On first run the desktop build downloaded Cisco's OpenH264 2.4.1 (its own
  BSD-2-Clause license and Cisco's binary terms) to
  `%LOCALAPPDATA%/ruffle/video/`; it is Ruffle's, unused by this project.
- Use: local execution only, as a timeboxed benchmark of running the game's
  converted HUD movie (maintainer approval 2026-09-26). Not a dependency, not
  linked, not vendored. Since maintainer approval on 2026-12-07, `ow-host`
  embeds Ruffle's crates natively (see "UI movie player crates: Ruffle" below);
  the standalone desktop binary and web build here remain external tools only.
- Web build `@ruffle-rs/ruffle` `0.7.0-nightly.2026.9.26` (MIT OR Apache-2.0,
  its `package.json`), unpacked under ignored `local/ui/run/ruffle/`. It is
  served locally to a browser by `tools/hud_overlay/serve.py` (maintainer
  approval 2026-09-26). Until 2026-11-14 the retired UE5 host showed those pages
  through UE's own `WebBrowser` module (CEF, shipped with that engine); no
  Ruffle code is in the repository.

### unrealsdk, pyunrealsdk and the willow2 mod manager (installed by the player)

- Sources: https://github.com/bl-sdk/unrealsdk and
  https://github.com/bl-sdk/pyunrealsdk (LGPL-3.0, per the `LICENSE` files
  installed with the SDK's `.stubs` and `mods_base`), mod manager
  https://github.com/bl-sdk/willow2-mod-manager.
- Local install, in the player's game folder (not ours):
  `Binaries/Win32/Plugins/unrealsdk.dll` v3.2.0 (b1852aa4) SHA-256
  `7921eca8e44d30db08d9741b70cfe8a19904cd52049f4a5ff98b0b0a88e2c05c`,
  `pyunrealsdk.dll` v1.10.0 (c72c5558) SHA-256
  `a1c4647367dd4828d6e3b87e9c8fad131d8c1fd6179512105c9631033aad652a`,
  mod manager 3.8 (9097107f), per `unrealsdk.log` and `unrealsdk.toml`.
- Use: external execution only, to observe the running game (docs/LEGAL.md,
  rule 3). `tools/sdk_trace/openwillow_uitrace` is our own mod
  (MIT); it imports the SDK's Python API at runtime inside the game and copies
  none of its code. Traces it writes are game data and stay under `local/`.

### Ghidra and Temurin JDK 21 (executable analysis; maintainer approval 2026-10-01)

- **Ghidra** 12.1.4 (build 2026-09-21), https://github.com/NationalSecurityAgency/ghidra, Apache License 2.0. Release
  asset `ghidra_12.1.4_PUBLIC_20260921.zip`, SHA-256
  `ddac49f903da9d5bac833e5cc79395098b9c33cfd3279be5f31bd00387d2d4db` (matches the checksum published in the release
  notes). Unpacked outside the repository at `%USERPROFILE%\Tools\ghidra_12.1.4_PUBLIC`. Its bundled native
  `decompile.exe` launches on the development machine (Smart App Control on).
- **Eclipse Temurin JDK** 21.0.12.1+1 (portable zip, `OpenJDK21U-jdk_x64_windows_hotspot_21.0.12.1_1.zip`), from
  https://github.com/adoptium/temurin21-binaries, GPL-2.0 with the Classpath Exception. SHA-256
  `f9d6e191ab098c0d416e7d588a24420a8621cd2f4720dab2459b8b7b2d2d8b4e` (matches the Adoptium API's checksum). Unpacked
  next to Ghidra and used through `JAVA_HOME` in the shell that runs Ghidra; not installed system-wide.
- **Use:** local analysis of the player's own `Borderlands2.exe` (docs/LEGAL.md, "Analysing the executable";
  docs/NATIVE_ANALYSIS.md). Local execution only: no Ghidra or JDK code or file is in the repository, and the
  repository contains no Ghidra output. Projects and exports live under ignored `local/analysis/` or the private store.
  Scripts in `tools/` that drive Ghidra headlessly contain no game data.
- **Linux desktop: Ghidra 12.2** (maintainer decision 2026-11-25). On the desktop (CachyOS Linux since 2026-11-22) the
  maintainer uses Ghidra **12.2** instead of 12.1.4: the distribution package `ghidra 12.2-1.1` from the CachyOS
  repository `cachyos-extra-v3` (upstream https://ghidra-sre.org/, Apache License 2.0; package built 2026-11-11,
  installed 2026-11-22 under `/opt/ghidra`). Package file `ghidra-12.2-1.1-x86_64_v3.pkg.tar.zst`, SHA-256
  `8443169850b02ec484f671ffec51a09b46333d8d37f1ace33a1669af07d9db1f` (matches the repository database's entry;
  pacman also checked the package signature). Like upstream, it ships a `GPL/` directory (`/opt/ghidra/GPL`, the GNU
  demangler and others); nothing from it is copied (rule 3). It requires Java 25 or newer and runs on **OpenJDK 27**
  (`jdk-openjdk 27.0.1.1.u4-1`, CachyOS repository `cachyos-v3`, a rebuild of the Arch Linux `extra` package;
  package file `jdk-openjdk-27.0.1.1.u4-1-x86_64_v3.pkg.tar.zst`, SHA-256
  `7731ae90e38e8aeb9f55ff68d1faa8ca093c0b9bd48350707f189a07cc1411f3`, matching the repository database), GPL-2.0
  with the Classpath Exception (package licence field `LicenseRef-Java`; licence text in
  `/usr/share/licenses/jdk-openjdk/java.base/`), installed system-wide by the package manager as the default Java.
  The Windows machines keep 12.1.4 and Temurin 21 as above. Same use and the same
  rules: local analysis only, nothing of Ghidra, the JDK or their output in the repository. `tools/ghidra_import.ps1`
  is PowerShell and does not run on the Linux desktop. Whether a project saved by 12.2 opens in 12.1.4 was not
  tested, so analysis databases are not moved from the desktop to the Windows machines.

### REA (Reverse Engineer Anything) MCP server (analysis front end; maintainer request 2026-10-07)

- **rea-agents** 4.1.0 (npm, published 2026-10-06), https://github.com/morluto/rea, MIT License. npm tarball
  `rea-agents-4.1.0.tgz`, integrity `sha512-BOig7QyPtOJLZtCa7MIVyecGdsI5C8kX0HHjp9Fo5LkotSqD3cRV91KCp0pakLqLuyF1BFl4RSyV/9F/Wk6OBQ==`
  (shasum `1ddadb4f7c6cc75b06bbe3411e4084b843255293`). Installed globally with npm (Node.js 26) outside the repository;
  `rea setup --client claude_code` registered its MCP server in the user's Claude Code configuration (backup kept by
  REA) with `GHIDRA_INSTALL_DIR` and `JAVA_HOME` pointing at the Ghidra and JDK above. Hopper and IDA providers are not
  installed or configured.
- **Update to 6.0.0** (maintainer request 2026-10-08): **rea-agents** 6.0.0 (npm, published 2026-10-08), same repository,
  MIT License. npm tarball `rea-agents-6.0.0.tgz`, integrity
  `sha512-C0zhw0DTi90xRirzyDMfBhT9sCIg8Earo3vc69afI/Ba14TzA8Pkv9r9tbH1p5ZXRMcxOvYujgJLRYg4wFzY8Q==` (shasum
  `730cb63f35ab3df9d7444a9f9ae302edbbabf0a4`). Installed with `npm install -g rea-agents@6.0.0` on the second machine,
  which still had 4.1.0. `rea setup --client claude_code --yes` was run with `GHIDRA_INSTALL_DIR` and `JAVA_HOME` set in
  the shell, so the existing MCP registration keeps them (a dry run without them would have registered no environment);
  it updated REA's bundled skill. `rea doctor --client claude_code` reports healthy with the Ghidra provider. Hopper and
  IDA are still not installed or configured.
- **Use:** an agent-facing front end over the same local Ghidra installation for analysing the player's own
  `Borderlands2.exe`. The same rules as Ghidra apply: no REA output, evidence bundle or analysis database enters the
  repository; raw results stay under ignored `local/` or REA's own store outside the repository; notes are written in
  our own words. No REA code is copied into the repository.

### vgmstream (decoder for the game's Wwise audio; maintainer decision 2026-11-07)

- **vgmstream** r2168 (published 2026-10-25, tag commit `d9875b1fff307e4759dfb85e49e3d5e6fb196f7c`), https://github.com/vgmstream/vgmstream. Release asset
  `vgmstream-win64.zip`, 4,574,355 bytes, SHA-256 `692d45070852a35c1fa42726aa3c9de528e44eec925d37d99b1074256b99a229`, matching the digest GitHub publishes for
  that asset. `vgmstream-cli.exe` SHA-256 `10fb0691538d3133f0115a071f89775fc99f32210b7e5991cfc3c2869247e4b2` (not digitally signed; Smart App Control did not block it on the
  development machine). Unpacked outside the repository at `%USERPROFILE%\Tools\vgmstream\r2168\bin`.
- **Licence:** vgmstream itself: ISC-style permission notice, with the portions named in the bundled `COPYING`. The CLI needs the DLLs bundled with it (it does not start with only `libvorbis.dll`), and they keep
  their own licences. Compared on 2026-11-07: all nine files in `ext_libs/licenses` at that tag, the "External libraries" section of `doc/BUILD.md` at that tag, and the import tables and version strings of the nine bundled DLLs and of the CLI:
  - `libvorbis.dll`: libvorbis 1.3.7 with libogg 1.3.5 inside it, BSD-style (`libvorbis-1.3.7.COPYING`, `libogg-1.3.5.COPYING`).
  - `avcodec-`, `avformat-`, `avutil-` and `swresample-vgmstream-*.dll`: FFmpeg, LGPL (`ffmpeg-9.0.2.COPYING.LGPLv2.1`, `.LGPLv3`). The DLL's own licence string reads "LGPL version 2.1 or later"; `doc/BUILD.md` says "primarily" LGPL "with portions licensed under the GPL v2", and I found no GPL configure flag or licence string in the binary.
    `doc/BUILD.md` also still names FFmpeg n5.1.2 while the licence files name 9.0.2: unresolved upstream, recorded as found.
  - libopus 1.6.1 is statically inside `avcodec-vgmstream-63.dll` (its version string is there; `doc/BUILD.md`, "part of FFmpeg"), BSD-style (`opus-1.6.1-COPYING`). It has no DLL of its own.
  - `libmpg123-0.dll`: mpg123 1.33.7, LGPL-2.1 (`mpg123-1.33.7-COPYING`).
  - `libcelt-0061.dll` and `libcelt-0110.dll`: CELT 0.6.1 and 0.11.0. BSD-style per their licence files (`celt-0.6.1.COPYING`, `celt-0.11.0.COPYING`), though `doc/BUILD.md` says MIT; the files are taken as the record.
  - `libspeex-1.dll`: Speex 1.2.1, BSD-style (`speex-1.2.1.COPYING`).

  Every licence file is matched to a binary and every binary to a licence file. The zip itself ships only `COPYING`, not those files. None of these is redistributed by this project.
- **Use:** external execution only. `tools/decode_slice_audio.py` runs it on the player's own game files, with an explicit path or `OPENWILLOW_VGMSTREAM`, to write PCM WAV under ignored
  `local/` for the host (the retired UE5 host read it until 2026-11-14; the Rust host will define its own reading). Not a dependency of the build: nothing links it, no binary or code from it is in the repository, the script never downloads it, and no decoded output is tracked.
  Each player obtains it themselves. Benchmark: `docs/verification/SLICE_AUDIO_CHAIN.md` section 3.

### gameswf - benchmark candidate (pending)

- tu-testbed gameswf by Thatcher Ulrich and contributors, public domain.
  Approved for the same benchmark; not yet downloaded or built.

### FFmpeg (external CLI subprocess for Bink 1 `.bik` playback; maintainer approval 2026-12-20)

- **Source:** https://ffmpeg.org/ (upstream repository https://git.ffmpeg.org/ffmpeg.git).
- **Licence:** LGPL-2.1-or-later or GPL-2.0-or-later / GPL-3.0-or-later depending on the user's local build
  configuration (`Gyan.FFmpeg` Windows `full_build` observed locally is built with `--enable-gpl --enable-version3`).
- **Local install (user-managed, outside repository):** WinGet `Gyan.FFmpeg` `9.1-full_build`
  (`ffmpeg.exe` SHA-256 `3AB4A9C404504EBFF6662D6A48661DB952F88EE7FB7D5949A711CAD7A763B2CF`), discovered via
  `OPENWILLOW_FFMPEG` or `PATH`.
- **Use:** Option B (external subprocess only, approved by the maintainer on 2026-12-20). `crates/ow-host/src/bink_video.rs`
  spawns the user's installed `ffmpeg` executable as an external child process to stream raw RGBA8 frames (and optional
  48 kHz stereo `f32le` PCM audio) from the player's own installed Borderlands 2 Bink 1 (`BIK*`) `.bik` movies
  (`2K_logo.bik`, `Gearbox_logo.bik`, `NVidia.bik`, `Loading.bik`, `Attract.bik`, `MegaIntro.bik`, `TC_*.bik`, and any
  Bink 1 `VO_*` / `Ep10_AngelEvent.bik` movies). Not linked, not vendored, zero Cargo dependencies added, never
  downloaded by the project, and no decoded video frames or game media enter the repository. When `ffmpeg` is absent
  or encounters an unsupported Bink 2 (`KB2*`) stream, `ow-host` degrades cleanly without crashing.

### Bink 2 runtime bridge via player's installed `bink2w32.dll` (maintainer approval 2026-12-21)

- **Library:** RAD Game Tools Bink 2 32-bit Windows runtime DLL (`Binaries/Win32/bink2w32.dll`), proprietary,
  redistributed only by Gearbox Software / 2K as part of the player's own legitimately installed copy of Borderlands 2.
- **Provenance & clean-room boundary:** Zero RAD Game Tools or Gearbox binaries, import libraries, SDK headers, source
  code, or decoded media are committed, vendored, linked, or distributed by this project. On 2026-12-21 the maintainer
  approved adding a standalone, zero-dependency 32-bit helper crate (`tools/bink2_bridge`, intentionally excluded from
  the workspace `Cargo.toml` so 64-bit CI needs no `i686` target) that dynamically loads the player's own installed
  `<BL2>/Binaries/Win32/bink2w32.dll` at runtime via `kernel32.dll` (`LoadLibraryW` / `GetProcAddress` / `FreeLibrary`)
  to decode Bink 2 (`KB2*`) `.bik` movies (such as live-action `VO_*_echo_Angel.bik` VoG holograms and 4K `*_4K.bik`
  movies) and stream raw RGBA8 frames over a bounded binary stdout pipe (`OWB2` v1 header + raw frames) to `ow-host`.
- **Use & fallback:** `crates/ow-host/src/bink_video.rs` invokes the locally built `ow-bink2-bridge.exe` as an
  external subprocess (directly on Windows, or through the user's installed `wine` on non-Windows hosts; disabled via
  `OPENWILLOW_BINK2_BRIDGE=none`), tracking and reaping only the exact `Child` PID it spawns (`AGENTS.md` rule 10).
  Zero Cargo dependencies are added to `Cargo.toml` / `Cargo.lock`. When either `ow-bink2-bridge.exe`, the player's
  installed `bink2w32.dll`, or `wine` (on non-Windows) is absent or disabled, `BinkVideoPlayer::open` returns
  `BinkOpenError::UnsupportedBink2` cleanly so callers (including `AngelVogState`) degrade gracefully to the cooked
  fallback without crashing.

### RenderDoc (external local graphics frame analysis tool; maintainer approval 2026-12-20)

- **Source:** https://renderdoc.org/ (upstream repository https://github.com/baldurk/renderdoc).
- **Licence:** MIT License (upstream `LICENSE.md`).
- **Local install (user-managed, outside repository):** RenderDoc `1.47` (64-bit) unpacked under
  `%USERPROFILE%\Tools\RenderDoc\RenderDoc_1.47_64\` (`qrenderdoc.exe` SHA-256
  `787E3C60C4777AE46CD6C9847BE49599BA5C083C554D102502B080C03D5C2F14`, `renderdoccmd.exe` SHA-256
  `25EA19261594486FC5ECE4322B4E923DF36842F059854A4279A01DB2BC1734AD`).
- **Use:** external local graphics debugger and frame-capture analysis tool (approved by the maintainer on 2026-12-20)
  for inspecting real Borderlands 2 and `ow-host` GPU render passes locally. Kept strictly outside the repository, not
  linked or vendored, and all `.rdc` capture files and extracted GPU inspection data stay under ignored
  `local/analysis/` (never committed or redistributed).

### DXVK (external D3D9-to-Vulkan translation layer for local RenderDoc captures; maintainer approval 2026-12-25)

- **Source:** https://github.com/doitsujin/dxvk, release `v3.2.1` (published 2026-12-08,
  https://github.com/doitsujin/dxvk/releases/tag/v3.2.1).
- **Licence:** zlib/libpng license (upstream `LICENSE` at tag `v3.2.1`, SHA-256
  `A5CB1A6DED7D2D7E92D550BA28EDD21BE2D1D4044662B399887351023E30CE64`).
- **Release archive & binary checksums:**
  - `dxvk-3.2.1.tar.gz` (18,671,440 bytes): SHA-256
    `18798917339C189A6B310F7F72A52FB85BBFFC3B2C947B7934B5D271E522405C`.
  - `x32\d3d9.dll`: SHA-256 `A55B3977BE2D0772ACDECAB9C8DD77737CA796482CC9153EBD98E4A915BCFA99`.
- **Local install (outside repository):** unpacked under `%USERPROFILE%\Tools\dxvk\dxvk-3.2.1\`
  (`%USERPROFILE%\Tools\dxvk\dxvk-3.2.1\x32\d3d9.dll` and `%USERPROFILE%\Tools\dxvk\dxvk-3.2.1\LICENSE`).
- **Use:** external local graphics-capture helper (approved by the maintainer on 2026-12-25) so RenderDoc `1.47`
  (`x86\renderdoccmd.exe`, which captures Vulkan but not native D3D9) can capture frames from the player's installed
  32-bit `Borderlands2.exe`. `tools/renderdoc_capture_dxvk.ps1` temporarily places `x32\d3d9.dll` beside
  `Borderlands2.exe` inside a `try/finally` block under `tools/ue_lock.ps1` with full save/config backup and removes
  it unconditionally on exit, proving byte-identical restoration of `Binaries\Win32\` and all four save/config roots by
  SHA-256. Strictly outside the repository: not linked, not vendored, zero Cargo dependencies added, and all `.rdc`
  captures and DXVK logs/caches stay under ignored `local/analysis/renderdoc/`.

## Rust toolchain (maintainer decision 2026-11-14)

- **Rust** 1.96.0 (`rustc` and `cargo` 1.96.0, released 2026-05-25), https://github.com/rust-lang/rust, licence MIT OR
  Apache-2.0 (upstream `COPYRIGHT`, `LICENSE-MIT`, `LICENSE-APACHE`). Pinned by `rust-toolchain.toml`. On the zuhu
  desktop `cargo 1.96.0 (30a34c682 2026-05-25)` is on the path without `rustup`; how it was installed there: not
  checked. CI relies on the `rustup` that GitHub's Windows runner image ships, which reads `rust-toolchain.toml`.
- **Use:** builds the Cargo workspace (`Cargo.toml`, `crates/`) that replaces the UE5 host and ports the C++ core
  (decision `docs/decisions/2026-11/2026-11-14-01-rust-replaces-the-ue5-host-engine-route-by-benchmark.md`). The
  toolchain is a build tool: nothing from it is vendored, and the workspace's binaries link only Rust's standard
  library.
- **Crates:** the engine, UI and audio runtime crates in the next three sections ("Engine crates: wgpu and winit", "UI
  movie player crates: Ruffle", and "Audio playback and Wwise Vorbis decoding crates: cpal, lewton, ww2ogg") and their
  transitive closure, all in `ow-host` only. No other crate of the workspace has a third-party dependency. Each crate
  added later needs an entry here before it lands (AGENTS.md rule 6).
- **Engine candidates for the Phase 0R benchmark:** Bevy, wgpu with winit, and optionally Fyrox. Their prototypes
  live under ignored `local/bench/`, outside the tree. The maintainer picked wgpu with winit on 2026-11-15; Bevy and
  Fyrox are not dependencies. Record: `docs/verification/ENGINE_BENCHMARK.md`.

## Engine crates: wgpu and winit (maintainer approval 2026-11-16)

The engine route is our own engine on wgpu + winit (decision
`docs/decisions/2026-11/2026-11-15-01-engine-route-own-engine-on-wgpu-and-winit.md`). The maintainer approved this
entry in chat on 2026-11-16 for exactly these two direct dependencies, at the versions the Phase 0R benchmark built on
Rust 1.96.0, and their transitive crates. The approval does not cover any other crate the benchmark prototype used
(glam, bytemuck, pollster, serde, image, gltf, rapier3d, Ruffle): `ow-host` does without them (a std-only executor
for wgpu's async calls, buffer bytes packed by hand, its own small matrix code), and each needs its own entry first
(Ruffle was approved separately on 2026-12-07; see the next section).

- **wgpu** 30.0.1, from crates.io (https://crates.io/crates/wgpu), upstream https://github.com/gfx-rs/wgpu. Licence
  MIT OR Apache-2.0: the published crate at 30.0.1 ships `LICENSE.MIT` ("Copyright (c) 2025 The gfx-rs developers")
  and `LICENSE.APACHE` (Apache License 2.0), and its Cargo `license` field says the same. It needs Rust 1.87.0 or
  newer (`rust-version`), so the 1.96.0 pin holds.
- **winit** 0.30.13, from crates.io (https://crates.io/crates/winit), upstream
  https://github.com/rust-windowing/winit. Licence Apache-2.0: the published crate at 0.30.13 ships one `LICENSE`,
  the Apache License 2.0 text, and its Cargo `license` field is `Apache-2.0`. It needs Rust 1.70.0 or newer.
- **Use:** `crates/ow-host` only, the engine route: the window and event loop (winit) and the GPU instance, device,
  surface and frame loop (wgpu). Both are pinned exactly (`=30.0.1`, `=0.30.13`) with their default features.
  `tests/crate_edges_test.py` allows these two only in `ow-host`'s `[dependencies]`, only at those versions, and
  refuses any other third-party crate in any crate and any `Cargo.lock` package that they do not pull in.
- **Transitive closure** (`Cargo.lock` after the change, read with `cargo metadata --format-version 1 --locked` on
  2026-11-16): 254 third-party packages, all from the crates.io registry (none from git or a path), at the same
  versions as the benchmark's lock. The count covers every target platform; on the Windows desktop, 87 of them are
  compiled. It also counts 17 packages that cargo locks but does not build with the default features, on any target
  (`cargo tree --target all -e normal,build` reaches 237): serde, serde_core and serde_derive (optional
  dependencies of codespan-reporting and smol_str), 12 optional `objc2-*` crates, dispatch2 and termcolor. None of
  them is a direct dependency, and serde is not part of the approval. Licence expressions as each crate's Cargo `license` field gives them (only wgpu's and winit's licence
  files were read): `MIT OR Apache-2.0` 124, `MIT` 59, `Apache-2.0 OR MIT` 14, `Apache-2.0` 10, `MIT/Apache-2.0` 9,
  `Zlib OR Apache-2.0 OR MIT` 8, `Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT` 6, `MIT OR Apache-2.0 OR Zlib`
  4, `Unlicense OR MIT` 3, `BSD-2-Clause OR Apache-2.0 OR MIT` 2, `BSD-3-Clause` 2, `BSD-3-Clause OR MIT OR
  Apache-2.0` 2, `MIT OR Apache-2.0 OR LGPL-2.1-or-later` 2, `Unlicense/MIT` 2, `Zlib` 2, `(MIT OR Apache-2.0) AND
  Unicode-3.0` 1, `Apache-2.0 AND MIT` 1, `Apache-2.0/MIT` 1, `BSD-2-Clause` 1, `ISC` 1. No crate is under a
  copyleft licence only.
- **Dual-licensed crates with a copyleft option:** `r-efi` 5.3.0 and 6.0.0 (`MIT OR Apache-2.0 OR
  LGPL-2.1-or-later`, a UEFI binding pulled in for the UEFI target only). The permissive side, MIT OR Apache-2.0, is
  taken. No other crate in the closure names GPL, LGPL, AGPL, MPL or another copyleft licence.
- **How it is obtained:** cargo downloads the crates from crates.io at build time, checked against the checksums in
  `Cargo.lock`. Nothing is vendored: no crate source is in the repository, and no code from them is copied into it.
  The built `ow-host` links them statically; nothing is distributed by the project.

## UI movie player crates: Ruffle (maintainer approval 2026-12-07)

The maintainer approved embedding Ruffle natively on 2026-12-07 (Option B, lane `H5-RUFFLE-DEPS`) for exactly these
three direct dependencies in `ow-host`, at the exact git commit the Phase 0R benchmark built on Rust 1.96.0
(`docs/verification/ENGINE_BENCHMARK.md`), and their transitive closure. The approval does not cover any other direct
third-party crate (`glam`, `bytemuck`, `pollster`, `serde`, `image`, `gltf`, `rapier3d`); although several of those
appear inside Ruffle's transitive graph, none is a direct dependency of any workspace crate, and each still requires
its own entry and approval before direct use.

- **ruffle_core** 0.7.1, **ruffle_render** 0.7.1, **ruffle_render_wgpu** 0.7.1, from
  https://github.com/ruffle-rs/ruffle at exact git rev `aa1deca6522ed748f22bfe1e5385ea33e133ecf1` (not published on
  crates.io). Licence `MIT OR Apache-2.0`: upstream `LICENSE.md` at that commit ships the MIT License ("Copyright (c)
  2018-2022 Ruffle LLC and Ruffle contributors") and Apache License 2.0, and each crate's Cargo
  `license` field is `MIT OR Apache-2.0`. Upstream workspace edition is 2024; builds on the repository's pinned Rust
  1.96.0 and shares `wgpu` 30.0.1 with `ow-host` without pulling a second copy of `wgpu`.
- **Use:** `crates/ow-host` only, with default features (no optional features enabled): embedding Ruffle on `ow-host`'s
  own `wgpu` device to implement `ow-ui`'s `MoviePlayer` trait for BL2's Scaleform UI movies.
  `tests/crate_edges_test.py` allows these three crates only in `ow-host`'s `[dependencies]`, pinned to exact version
  `=0.7.1` and exact git source `https://github.com/ruffle-rs/ruffle` at rev
  `aa1deca6522ed748f22bfe1e5385ea33e133ecf1`, and refuses any other third-party crate in any crate and any `Cargo.lock`
  package outside the approved engine and Ruffle closures.
- **Build-time Java JDK requirement:** `ruffle_core`'s `build.rs` calls `build_playerglobal` -> `asc::run_asc`, which
  spawns `java` from `PATH` (it does not read `JAVA_HOME` directly) with Ruffle's `tools/asc/asc.jar` to compile
  Ruffle's built-in ActionScript 3 playerglobal definitions into Cargo's `OUT_DIR`. No JDK or JVM bytecode is linked
  into or distributed with `ow-host`. Locally on Windows, the portable Temurin JDK 21 documented under "Ghidra and
  Temurin JDK 21" above satisfies this when `%JAVA_HOME%\bin` is added to `PATH`. On GitHub Actions `windows-latest`,
  the runner image ships pre-installed Temurin JDKs with a default `java` on `PATH` (matching Ruffle's own
  `windows-2025` CI workflow, which runs without a `setup-java` step), so `.github/workflows/ci.yml` needed no change.
- **Transitive closure** (`Cargo.lock` after the change, read with `cargo metadata --format-version 1 --locked` on
  2026-12-07): 440 third-party packages total across the workspace (254 previously from `wgpu` + `winit`, plus 186
  added by Ruffle; 0 existing locked packages changed or removed):
  - 423 packages from the crates.io registry (`registry+https://github.com/rust-lang/crates.io-index`);
  - 17 packages from git across four commit-pinned `github.com/ruffle-rs` repositories: 14 workspace crates from
    `https://github.com/ruffle-rs/ruffle` rev `aa1deca6522ed748f22bfe1e5385ea33e133ecf1` (`asc`, `build_playerglobal`,
    `flv-rs`, `naga-agal`, `naga-pixelbender`, `pixel_bender`, `ruffle_common`, `ruffle_core`, `ruffle_macros`,
    `ruffle_render`, `ruffle_render_wgpu`, `ruffle_video`, `ruffle_wstr` 0.7.1 and `swf` 0.4.0, all `MIT OR
    Apache-2.0`), plus 3 transitive git crates referenced by Ruffle's own manifests: `flash-lso` 0.7.0
    (`https://github.com/ruffle-rs/rust-flash-lso` rev `11a0836a52c4aacbca96d8299bffd12f9715eec2`, `MIT`, pulled by
    `ruffle_core`), `regress` 0.10.3 (`https://github.com/ruffle-rs/regras3` rev
    `6d48179d6bd448f2cc66b76352c9f048dde968d1`, `MIT OR Apache-2.0`, pulled by `ruffle_core` and `ruffle_common`), and
    `h263-rs-yuv` 0.1.0 (`https://github.com/ruffle-rs/h263-rs` rev `8215bc7a716f0aa7e0a9bbe97af76c97ac0bfb82`, `MIT OR
    Apache-2.0`, pulled by `ruffle_render`).
  - Of the 440 total third-party packages across all targets, 295 are compiled on Windows
    (`cargo tree -p ow-host -e normal,build --locked`), 426 are reached across all targets
    (`cargo tree -p ow-host --target all -e normal,build --locked`), and 14 are locked-only (not built with default
    features on any target: `dispatch2`, 12 optional `objc2-*` crates, and `zlib-rs`).
  - Licence expressions across all 440 third-party packages as each crate's Cargo `license` field states them (only
    Ruffle's `LICENSE.md`, plus wgpu's and winit's licence files earlier, were read): `MIT OR Apache-2.0` 221, `MIT`
    83, `Apache-2.0 OR MIT` 30, `MIT/Apache-2.0` 19, `Unicode-3.0` 18, `Apache-2.0` 10, `Zlib OR Apache-2.0 OR MIT` 10,
    `Unlicense OR MIT` 8, `Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT` 6, `MIT OR Apache-2.0 OR Zlib` 6,
    `Apache-2.0/MIT` 3, `Zlib` 3, `BSD-2-Clause OR Apache-2.0 OR MIT` 2, `BSD-3-Clause` 2, `BSD-3-Clause OR Apache-2.0`
    2, `BSD-3-Clause OR MIT OR Apache-2.0` 2, `ISC` 2, `MIT OR Apache-2.0 OR LGPL-2.1-or-later` 2, `MIT OR Zlib OR
    Apache-2.0` 2, `Unlicense/MIT` 2, `(Apache-2.0 OR MIT) AND BSD-3-Clause` 1, `(MIT OR Apache-2.0) AND Unicode-3.0`
    1, `0BSD OR MIT OR Apache-2.0` 1, `Apache-2.0 / MIT` 1, `Apache-2.0 AND MIT` 1, `Apache-2.0 OR GPL-2.0-only` 1,
    `BSD-2-Clause` 1. No crate is under a copyleft-only licence.
- **Dual-licensed crates with a copyleft option:**
  - `self_cell` 1.3.0 (`Apache-2.0 OR GPL-2.0-only`, pulled in by `fluent-bundle` -> `fluent-templates` ->
    `ruffle_core`): the permissive `Apache-2.0` side is explicitly chosen.
  - `r-efi` 5.3.0 and 6.0.0 (`MIT OR Apache-2.0 OR LGPL-2.1-or-later`, UEFI target only, already present from
    `wgpu`/`winit`): the permissive `MIT OR Apache-2.0` side is explicitly chosen.
  - No other crate in the 440-package closure names GPL, LGPL, AGPL, MPL, or another copyleft licence.
- **How it is obtained:** cargo fetches the pinned git repositories from GitHub and the registry crates from crates.io
  at build time, checked against `Cargo.lock`. Nothing is vendored: no Ruffle source is in the repository, and no code
  from it is copied into it. The built `ow-host` links them statically; nothing is distributed by the project.

## Audio playback and Wwise Vorbis decoding crates: cpal, lewton, ww2ogg (maintainer approval 2026-12-08)

The maintainer (`zuhuHix`) approved adding these three permissive audio crates on 2026-12-08 (lane
`lane/a1-wwise-audio-crates`) ONLY to `crates/ow-host/Cargo.toml` (`[dependencies]`), matching the precedent of `wgpu`,
`winit`, and Ruffle. No other crate in the workspace (including `ow-assets`, which implements the clean-room Wwise
`.pck`/`.bnk` container reader with stdlib + `ow-core` only) may depend on them, and no other direct third-party crate
is covered by this approval.

- **cpal** 0.18.2, from crates.io (https://crates.io/crates/cpal/0.18.2), upstream https://github.com/RustAudio/cpal.
  Licence `Apache-2.0`: the published crate at 0.18.2 ships `LICENSE` (Apache License 2.0), and its Cargo `license`
  field is `Apache-2.0`. Requires Rust 1.85 or newer (`rust-version`), so the 1.96.0 pin holds.
- **lewton** 0.10.2, from crates.io (https://crates.io/crates/lewton/0.10.2), upstream
  https://github.com/RustAudio/lewton. Licence `MIT OR Apache-2.0`: the published crate at 0.10.2 ships `LICENSE`
  ("Copyright (c) 2016 est31 and contributors", MIT License and Apache License 2.0), and its Cargo `license` field is
  `MIT OR Apache-2.0`. Pure-Rust Ogg Vorbis PCM decoder.
- **ww2ogg** 0.1.0, from crates.io (https://crates.io/crates/ww2ogg/0.1.0), upstream
  https://github.com/coconutbird/ww2ogg-rs. Licence `BSD-3-Clause` per its Cargo `license` field (the published crate
  tarball omits a standalone license file; upstream repository carries BSD-3-Clause matching the original C++ `ww2ogg`).
  Pure-Rust Wwise RIFF/RIFX Vorbis (`.wem`) to standard Ogg Vorbis converter with built-in standard and aoTuV 6.03
  codebook libraries.
- **Use:** `crates/ow-host` only, pinned exactly (`=0.18.2`, `=0.10.2`, `=0.1.0`) with default features: converting
  player-installed BL2 Wwise `.wem` blobs to Ogg Vorbis (`ww2ogg`), decoding Vorbis streams to `f32` PCM (`lewton`),
  and playing mixed stereo audio through the host OS backend (`cpal`, WASAPI on Windows), degrading gracefully when no
  audio output device is present. `tests/crate_edges_test.py` allows these three crates only in `ow-host`'s
  `[dependencies]`, only at those exact versions from crates.io, and refuses them in any other crate or table.
- **Transitive closure** (`Cargo.lock` after the change, read with `cargo metadata --format-version 1 --locked` on
  2026-12-08): 454 third-party packages total across the workspace (440 previously from `wgpu` + `winit` + Ruffle, plus
  14 added by `cpal` + `lewton` + `ww2ogg`; 0 existing locked packages changed or removed):
  - All 14 newly added packages come from the crates.io registry (`registry+https://github.com/rust-lang/crates.io-index`,
    bringing crates.io packages from 423 to 437; the 17 pinned `ruffle-rs` git packages are unchanged):
    `cpal` 0.18.2 (`Apache-2.0`), `lewton` 0.10.2 (`MIT OR Apache-2.0`), `ww2ogg` 0.1.0 (`BSD-3-Clause`),
    `dasp_sample` 0.11.0 (`MIT OR Apache-2.0`), `ogg` 0.8.0 (`BSD-3-Clause`), `tinyvec` 1.13.3
    (`Zlib OR Apache-2.0 OR MIT`), `alsa` 0.11.0 (`Apache-2.0/MIT`), `alsa-sys` 0.4.0 (`MIT`), `coreaudio-rs` 0.14.2
    (`MIT/Apache-2.0`), `mach2` 0.6.0 (`BSD-2-Clause OR MIT OR Apache-2.0`), and four Apple bindings
    `objc2-audio-toolbox` / `objc2-avf-audio` / `objc2-core-audio` / `objc2-core-audio-types` 0.3.2
    (`Zlib OR Apache-2.0 OR MIT`).
  - Of the 454 total third-party packages across all targets, 300 are compiled on Windows
    (`cargo tree -p ow-host -e normal,build --locked`), 441 are reached across all targets
    (`cargo tree -p ow-host --target all -e normal,build --locked`), and 13 are locked-only (not built with default
    features on any target: 12 optional `objc2-*` crates and `zlib-rs`; `dispatch2` is now reached on Apple targets by
    the new `objc2-*` audio bindings).
  - Licence expressions across all 454 third-party packages as each crate's Cargo `license` field states them:
    `MIT OR Apache-2.0` 223, `MIT` 84, `Apache-2.0 OR MIT` 30, `MIT/Apache-2.0` 20, `Unicode-3.0` 18,
    `Zlib OR Apache-2.0 OR MIT` 15, `Apache-2.0` 11, `Unlicense OR MIT` 8,
    `Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT` 6, `MIT OR Apache-2.0 OR Zlib` 6, `Apache-2.0/MIT` 4,
    `BSD-3-Clause` 4, `Zlib` 3, `BSD-2-Clause OR Apache-2.0 OR MIT` 2, `BSD-3-Clause OR Apache-2.0` 2,
    `BSD-3-Clause OR MIT OR Apache-2.0` 2, `ISC` 2, `MIT OR Apache-2.0 OR LGPL-2.1-or-later` 2,
    `MIT OR Zlib OR Apache-2.0` 2, `Unlicense/MIT` 2, `(Apache-2.0 OR MIT) AND BSD-3-Clause` 1,
    `(MIT OR Apache-2.0) AND Unicode-3.0` 1, `0BSD OR MIT OR Apache-2.0` 1, `Apache-2.0 / MIT` 1,
    `Apache-2.0 AND MIT` 1, `Apache-2.0 OR GPL-2.0-only` 1, `BSD-2-Clause` 1, `BSD-2-Clause OR MIT OR Apache-2.0` 1.
    No newly added crate carries any copyleft licence or copyleft option, and no crate in the 454-package closure is
    under a copyleft-only licence.
- **Dual-licensed crates with a copyleft option:** unchanged from the Ruffle entry above (`self_cell` 1.3.0 taking
  `Apache-2.0`, and `r-efi` 5.3.0 / 6.0.0 taking `MIT OR Apache-2.0`). None of the 14 newly added audio crates mentions
  GPL, LGPL, AGPL, MPL, or any other copyleft licence.
- **How it is obtained:** cargo downloads the crates from crates.io at build time, checked against the checksums in
  `Cargo.lock`. Nothing is vendored: no crate source is in the repository, and no code from them is copied into it.
  The built `ow-host` links them statically; nothing is distributed by the project.

## Tools CI installs for the tests (Node.js, numpy, Pillow)

Since PR #222 (lane ci-test-deps, 2026-11-11) CI installs these three tools only to run tests, and ctest registers the
tests that need them only where configure finds them (`tests/CMakeLists.txt`; `docs/verification/GATES.md`, "Tests
outside ctest"). They are not test-only on a developer's machine: by `git grep` on 2026-11-12, 10 tracked scripts
under `tools/` import numpy and 8 import Pillow, all local helpers (data preparation, a cross-check against UModel
output, visual comparisons and contact sheets, the listening report, a real-game frame helper); 5 scripts import both.
Other scripts need them through one of these (`tools/lootables_editor.py`, removed with the UE5 host on 2026-11-14,
was one: it imported `slice_npc_assets` in its `tracks` mode); a full count of such indirect uses was not made. No
tracked script outside `tests/` runs Node.js; outside the tests, the overlay scripts in `tools/hud_overlay/` run in a
browser, not in Node.js. Node.js is also what runs REA locally (see "REA (Reverse Engineer Anything) MCP server"
above). The build, the reader and the Rust workspace do not use any of the three, nothing is shipped with them, none is vendored, and no code
or file from them is copied into the repository. No `package.json` or requirements file pins them; the pins are the CI
steps below. Licences were read from each project's upstream licence file at that version on 2026-11-12. What a
downloaded binary or wheel bundles beyond that file was not checked.

### Node.js 26.4.0

- Source: https://github.com/nodejs/node, tag `v26.4.0`; builds from https://nodejs.org.
- Licence: Node.js itself is under an MIT-style permission notice (upstream `LICENSE`, which does not name it). The
  same file lists the externally maintained libraries Node.js includes, under their own licences: mostly MIT,
  BSD-style, Apache-2.0 and ISC, plus the Unicode and ICU licences (ICU), the zlib licence, the Artistic License 2.0
  (npm), the Blue Oak Model License 1.0.0 (minimatch), and public-domain or CC0 dedications. Inside ICU's notices
  the file names exactly two GPL files, both marked "only for ICU4C": `aclocal.m4` under GPL v2 or later and
  `config.guess` under GPL v3 or later, each with its own autoconf exception. No component of Node.js is copied or
  redistributed here.
- How it is obtained: CI uses `actions/setup-node@v6` with `node-version: "26.4.0"` and no package-manager cache
  (`.github/workflows/ci.yml`). Locally, whatever `node` configure finds; the zuhu desktop runs 26.4.0. How it was
  installed there: not checked.
- Used by: in CI and in local ctest, the 18 `tests/*_test.js` in `OW_NODE_TESTS`, registered as `js-<name>` (label
  `needs-node`). Outside the tests, no tracked script runs it; locally it also runs REA (entry above).

### numpy 2.5.4

- Source: https://github.com/numpy/numpy, tag `v2.5.4`; wheels from https://pypi.org/project/numpy/.
- Licence: the BSD 3-clause text, "NumPy Developers" (upstream `LICENSE.txt`, which does not name it). Which
  libraries the Windows wheel bundles, and under which licences: not checked.
- How it is obtained: CI runs `python -m pip install numpy==2.5.4` (exact version, no hash pin). Locally, whatever
  the configuring Python imports; the zuhu desktop has 2.5.4 under Python 3.14.6.
- Used by: in CI and in local ctest, the 9 tests in `OW_NUMPY_PY_TESTS`, registered as `py-<name>` (label
  `needs-numpy`), and the whole Pillow group (below). Outside the tests, 10 local scripts under `tools/` import it.

### Pillow 12.2.0

- Source: https://github.com/python-pillow/Pillow, tag `12.2.0`; wheels from https://pypi.org/project/pillow/.
- Licence: MIT-CMU (upstream `LICENSE`). Which image libraries the Windows wheel bundles, and under which licences:
  not checked.
- How it is obtained: CI runs `python -m pip install pillow==12.2.0` (exact version, no hash pin). Locally, as for
  numpy; the zuhu desktop has 12.2.0.
- Used by: in CI and in local ctest, the 8 tests in `OW_PILLOW_PY_TESTS`, registered as `py-<name>` (label
  `needs-pillow`).
  Configure registers the group only where Pillow and numpy both import, so all 8 need numpy too. Outside the tests,
  8 local scripts under `tools/` import it.
