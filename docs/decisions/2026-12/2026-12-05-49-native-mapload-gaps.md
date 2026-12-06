## 2026-12-05: Native analysis of map-load `NotRead` gaps (`game_info`, `player`, `bringup`, `mapload`)

AI-assisted (Antigravity).

### Context

`crates/ow-world/src/world/mapload/` (`game_info.rs`, `player.rs`, `bringup.rs`) and `crates/ow-world/src/world/mapload.rs` retained 30 listed `NotRead` / `not_read` mentions (23 runtime sites and pending entries) left open by the initial map-load pass in [NATIVE_MAP_LOAD.md](../../verification/NATIVE_MAP_LOAD.md). A follow-up clean-room analysis lane (`ANALYST-MAPLOAD-GAPS`) audited each listed site against `Borderlands2.exe` (Ghidra 12.1.4 headless; raw output kept under ignored `local/analysis/mapload_gaps/`), UnrealScript disassembly (`research/script_disasm.py`), and cooked-UPK class censuses across all 9 core packages. No production code was edited.

### Decision

Adopt the own-words behavioral specification in [NATIVE_MAPLOAD_GAPS.md](../../verification/NATIVE_MAPLOAD_GAPS.md) (all rules **UNVERIFIED** in the running game until confirmed via `bl-sdk`) as the clean-room basis for the follow-up implementation lane:

1. **World game-info setup and game INI resolution (`game_info.rs`):**
   - Game-info setup is a no-op only on client or demo-client connections (`NM_Client`) or when `WorldInfo.Game` is already set; standalone, dedicated server, and listen server all run it, and `bBegunPlay` is not checked.
   - Precedence is `GAME=` URL option (resolving short names via `Engine.GameInfo` CDO `GameInfoClassAliases`, falling through on load failure), then `WorldInfo.DefaultGameType`, then game INI (`DefaultServerGame` on dedicated/listen servers, `DefaultGame` otherwise), with `WillowGame.ini` overriding `DefaultGame.ini` (`BaseGame.ini`, then `DefaultGame.ini`, then `WillowGame.ini`). Missing or unloadable INI class falls back to `Engine.GameInfo` and skips `SetGameType`.
   - Whenever `SetGameType(MapName, Options, Portal)` runs, its receiver is always the candidate game class's class default object (CDO). Zero subclasses override `Engine.GameInfo.SetGameType` in the cooked packages.
   - The config-file loader decodes quoted values (`\\`, `\"`, `\n`, `\XX`), applies `+`/`-`/`.`/`!` prefix operators in overlay files (literal keys in base files), and resolves duplicate single-value lookups as last-assignment-wins.
2. **Local-player and world play-actor spawn (`player.rs`):**
   - Local-player spawn unconditionally passes `ROLE_SimulatedProxy` (`1`) as `RemoteRole` (setting `Role = ROLE_Authority`, `RemoteRole = ROLE_SimulatedProxy`), overwrites any existing `LocalPlayer.Actor`, and handles `Login` returning `None` with an empty error string cleanly (`LocalPlayer.Actor = None`, returns `false`, map load skips error localization).
   - On `NM_Client`, spawns `Engine.GameEngine.PendingLevelPlayerControllerClassName` (falling back to `Engine.PlayerController`) directly without calling `Login`, assigns `NetPlayerIndex` from `Engine.GamePlayers` (or `255`), and clears `bSentSplitJoin`.
   - `Engine.LocalPlayer.GetUniqueNetId` is pure UnrealScript returning a zeroed `UniqueNetId` (`Empty`) whenever `GameEngine.OnlineSubsystem.PlayerInterface` is absent.
3. **World begin-play, actor play-initialization, actor routing, and pending lists (`bringup.rs`, `mapload.rs`):**
   - Map load invokes world begin-play with `bResetTime = true`, which calls both actor play-initialization and actor initialization routing with `bSkipStatic = false` (`RouteMode::EveryActor`). Passing `bSkipStatic = true` (`RouteMode::SkipStatic`) skips `bStatic` actors in both passes and skips the level navigation-list join and world nav setup.
   - Actor play-initialization handles the `NM_Client` pass (destroy actors that are neither `bStatic` nor `bNoDelete`; otherwise swap `Role` and `RemoteRole` and set `bExchangedRoles`), the `Engine.PhysXLevel` (`0`/`1`/`2`) filter via `bLoadIfPhysXLevel0`/`1`/`2` (destroy non-static; `SetHidden(true)` and `SetCollisionType(COLLIDE_NoCollision)` on static), and actor initialization when both `bDeleteMe` and the pending-kill object flag are clear (`LastRenderTime = -f32::MAX`, `PhysicsVolume` set to the world's default physics volume, empty `Touching`, script execution-frame setup).
   - `WillowGame.WillowGameInfo.PreBeginPlay`'s `Hardcore` command-line check discards its return value (exact no-op), and no flag is written to `GameInfo` between game-info setup and world begin-play. Remaining engine-subsystem / loader items in `bringup::pending()`, `map_route_pending()` (with cooked `Engine.Level` tail order documented through `NavListStart..PylonListEnd`), and `mapload::pending()` reclassify from `NotRead` to `LayerAbsent`.

### Verification

- Docs-only lane; no production Rust or C++ code changed, so no build or runtime numbers moved.
- Verified with `python -I -S tools/leak_gate.py --range origin/main..HEAD` and `git diff --check origin/main..HEAD`.
- All behavioral rules remain **UNVERIFIED** in the running game until checked with `bl-sdk` per section 6 of [NATIVE_MAPLOAD_GAPS.md](../../verification/NATIVE_MAPLOAD_GAPS.md).
