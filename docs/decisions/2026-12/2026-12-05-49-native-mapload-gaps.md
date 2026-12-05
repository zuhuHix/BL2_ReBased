## 2026-12-05: Native analysis of map-load `NotRead` gaps (`game_info`, `player`, `bringup`, `mapload`)

AI-assisted (Antigravity).

### Context

`crates/ow-world/src/world/mapload/` (`game_info.rs`, `player.rs`, `bringup.rs`) and `crates/ow-world/src/world/mapload.rs` retained 30 `NotRead` / `not_read` mentions (23 runtime sites and pending entries) left open by the initial map-load pass in [NATIVE_MAP_LOAD.md](../../verification/NATIVE_MAP_LOAD.md). A follow-up clean-room analysis lane (`ANALYST-MAPLOAD-GAPS`) audited every site against `Borderlands2.exe` (Ghidra 12.1.4 headless; raw output kept under ignored `local/analysis/mapload_gaps/`), UnrealScript disassembly (`research/script_disasm.py`), and cooked-UPK class censuses across all 9 core packages. No production code was edited.

### Decision

Adopt the own-words behavioral specification in [NATIVE_MAPLOAD_GAPS.md](../../verification/NATIVE_MAPLOAD_GAPS.md) (all rules **UNVERIFIED** in the running game until confirmed via `bl-sdk`) as the clean-room basis for the follow-up implementation lane:

1. **`UWorld::SetGameInfo` and game INI resolution (`game_info.rs`):**
   - `SetGameInfo` is a no-op only on client/demo-client connections (`NM_Client`) or when `WorldInfo.Game` is already set; standalone, dedicated server, and listen server all run it, and `bBegunPlay` is not checked.
   - Precedence is `GAME=` URL option (resolving short names via `Engine.GameInfo` CDO `GameInfoClassAliases`, falling through on load failure) -> `WorldInfo.DefaultGameType` -> game INI (`DefaultServerGame` on dedicated/listen servers, `DefaultGame` otherwise), with `WillowGame.ini` overriding `DefaultGame.ini` (`BaseGame.ini` -> `DefaultGame.ini` -> `WillowGame.ini`). Missing/unloadable INI class falls back to `Engine.GameInfo` and skips `SetGameType`.
   - Whenever `SetGameType(MapName, Options, Portal)` runs, its receiver is always the candidate `GameClass`'s class default object (`GetDefaultObject()`). Zero subclasses override `Engine.GameInfo.SetGameType` in the cooked packages.
   - `FConfigFile` decodes quoted values (`\\`, `\"`, `\n`, `\XX`), applies `+`/`-`/`.`/`!` prefix operators in overlay (`Combine`) files (literal keys in `Read` files), and resolves duplicate single-value lookups (`GetString`) as last-assignment-wins.
2. **`ULocalPlayer::SpawnPlayActor` and `UWorld::SpawnPlayActor` (`player.rs`):**
   - `ULocalPlayer::SpawnPlayActor` unconditionally passes `ROLE_SimulatedProxy` (`1`) as `RemoteRole` (setting `Role = ROLE_Authority`, `RemoteRole = ROLE_SimulatedProxy`), overwrites any existing `LocalPlayer.Actor`, and handles `Login == None` with an empty error string cleanly (`LocalPlayer.Actor = None`, returns `false`, `LoadMap` skips error localization).
   - On `NM_Client`, spawns `GameEngine.PendingLevelPlayerControllerClassName` (falling back to `Engine.PlayerController`) directly without calling `Login`, assigns `NetPlayerIndex` from `Engine.GamePlayers` (or `255`), and clears `bSentSplitJoin`.
   - `Engine.LocalPlayer.GetUniqueNetId` is pure UnrealScript returning zeroed `UniqueNetId` (`Empty`) whenever `GameEngine.OnlineSubsystem.PlayerInterface` is absent.
3. **`UWorld::BeginPlay`, `InitializeActorsForPlay`, `RouteActorInitialization`, and pending lists (`bringup.rs`, `mapload.rs`):**
   - `UEngine::LoadMap` invokes `UWorld::BeginPlay(URL, bResetTime = true)`, which calls both `InitializeActorsForPlay` and `RouteActorInitialization` with `bSkipStatic = false` (`RouteMode::EveryActor`). Passing `bSkipStatic = true` (`RouteMode::SkipStatic`) skips `bStatic` actors in both passes and skips `AddLevelNavList` / world nav setup.
   - `InitializeActorsForPlay` handles the `NM_Client` pass (destroy actors that are neither `bStatic` nor `bNoDelete`; otherwise swap `Role` and `RemoteRole` and set `bExchangedRoles`), the `Engine.PhysXLevel` (`0`/`1`/`2`) filter via `bLoadIfPhysXLevel0`/`1`/`2` (destroy non-static; `SetHidden(true)` and `SetCollisionType(COLLIDE_NoCollision)` on static), and actor initialization when both `bDeleteMe` and `RF_PendingKill` are clear (`LastRenderTime = -f32::MAX`, `PhysicsVolume = GetDefaultPhysicsVolume()`, empty `Touching`, `InitExecution`).
   - `WillowGameInfo::PreBeginPlay`'s `Hardcore` command-line check discards its return value (exact no-op), and no flag is written to `GameInfo` between `SetGameInfo` and `BeginPlay`. All remaining engine-subsystem / loader items in `bringup::pending()`, `map_route_pending()` (with `ULevel::Serialize` tail order documented through `NavListStart..PylonListEnd`), and `mapload::pending()` reclassify from `NotRead` to `LayerAbsent`.

### Verification

- Docs-only lane; no production Rust or C++ code changed, so no build or runtime numbers moved.
- Verified with `python -I -S tools/leak_gate.py --range origin/main..HEAD` and `git diff --check origin/main..HEAD`.
- All behavioral rules remain **UNVERIFIED** in the running game until checked with `bl-sdk` per section 6 of [NATIVE_MAPLOAD_GAPS.md](../../verification/NATIVE_MAPLOAD_GAPS.md).
