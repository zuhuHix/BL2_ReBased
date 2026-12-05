## 2026-12-05: Close and reclassify all 23 map-load NotRead sites (ParityMode::Off)

AI-assisted (Antigravity).

**Merge dependency:** Implements the published specification in PR `#922` (`docs/native-mapload-gaps`, decision `2026-12-05-49`, `docs/verification/NATIVE_MAPLOAD_GAPS.md`).

### Decision

Close and reclassify all 23 runtime `NotRead` sites (30 total mentions -> 0 remaining `NotRead`) across `crates/ow-world/src/world/mapload/{game_info,player,bringup}.rs` and `crates/ow-world/src/world/mapload.rs` in `ParityMode::Off` only (`ParityMode::Reference` unchanged; zero `native_shadows()`).

1. **`UWorld::SetGameInfo` and game INI resolution (`game_info.rs`, 8 sites closed):**
   - Full UE3 `FConfigFile` INI parser supporting continuation lines (`\\`), quoted values (`\\`, `\"`, `\n`, two-hex-digit `\XX` escapes), overlay `Combine` operators (`+`, `-`, `.`, `!`, plain overwrite), `Read` literal keys, last-wins single-value lookup, optional `Class'...'` stripping, and `BaseGame.ini` -> `DefaultGame.ini` -> `WillowGame.ini` layering (`WillowGame.ini` overrides `DefaultGame.ini`).
   - `spawn_game_info` / `spawn_game_info_with`: early no-op on `WorldInfo.Game != None` (`AlreadySet`) and `NetMode == NM_Client` (`ClientSkipped`, `game: None`), allowing standalone, dedicated, and listen servers and post-`bBegunPlay` calls; Step A `GAME=` option with `Engine.GameInfo` CDO `GameInfoClassAliases` lookup and load-failure warning + fallthrough; Step B `WorldInfo.DefaultGameType`; Step C `DefaultServerGame` on servers (`NM_DedicatedServer`/`NM_ListenServer`/`?Listen`/`Engine.Client == None`) vs `DefaultGame`, falling back to `Engine.GameInfo` (skipping `SetGameType`) when absent or unloadable; Step D `SetGameType(MapName, Options, Portal)` invoked on the selected `GameClass`'s CDO.
2. **`ULocalPlayer::SpawnPlayActor` and `UWorld::SpawnPlayActor` (`player.rs`, 6 sites closed):**
   - Implemented the `NM_Client` branch: reads `GameEngine.PendingLevelPlayerControllerClassName` (falling back to `Engine.PlayerController`), spawns at zero origin/rotation without calling `Login`/`PostLogin`, assigns `LocalPlayer.Actor`, sets `NetPlayerIndex` from `GamePlayers` position (or `255`), and clears `LocalPlayer.bSentSplitJoin`.
   - `NetIdAnswer::Empty` is the exact offline script answer; `NetIdAnswer::Unknown` reclassifies to `NotYet::layer_absent(..., "online subsystem", GAPS_RECORD)`; missing `WorldInfo.Game` on the server branch returns `LayerAbsent`.
   - Server branch unconditionally passes `RemoteRole = ROLE_SimulatedProxy` (`1`), unconditionally overwrites any existing `LocalPlayer.Actor`, and treats `Login` returning `None` with an empty `ErrorMessage` identically to non-empty errors (clearing `LocalPlayer.Actor = None` and returning `PlayActorOutcome::LoginFailed`).
3. **`UWorld::BeginPlay`, `InitializeActorsForPlay`, and `RouteActorInitialization` (`bringup.rs` & `mapload.rs`, 9 sites closed/reclassified):**
   - `bringup::game_info` and `bring_up_for_play` allow `WorldInfo.Game == None` (skipping `InitGame`, `BringUp.game: Option<ObjRef>`, with a 1-line compatibility update in `crates/ow-cli/src/cmd/combat/map_route.rs`).
   - Implemented the `NM_Client` actor-init pass (destroy `!bStatic && !bNoDelete`; otherwise swap `Role`/`RemoteRole` and set `bExchangedRoles = true` when `!bExchangedRoles`).
   - Implemented the `Engine.PhysXLevel` filter against `bLoadIfPhysXLevel{0,1,2}` (destroy failing non-static actors; set `bHidden = true` and `CollisionType = COLLIDE_NoCollision` (`1`) on failing static actors).
   - Implemented `RouteMode::SkipStatic` (skip `bStatic` actors in both `init_actor` and `route`, and skip nav-list join in `bring_up_map_for_play`).
   - Removed closed items (`Hardcore`, pre-bringup flag, `SpawnPlayActor` call-site) from `bringup::pending()` and reclassified the 5 remaining engine-subsystem items, `map_route_pending()` (`ULevel` binary tail / nav-list loader), and the 3 caller-delegated stages in `mapload::pending()` from `NotRead` to `LayerAbsent`.

### Verification

- **Cooked UPK cross-check:** Verified all referenced classes, properties, structs, and functions (`Engine`, `GameEngine`, `GameInfo`, `GameInfo.GameClassShortName`, `WorldInfo`, `Player`, `LocalPlayer`, `PlayerController`, `Actor`, `Actor.ECollisionType`) against installed `Engine.upk` via `ow-package --exports`.
- **Automated tests:** Synthetic unit tests covering all §5 vectors (`ow-world` suite, full workspace build and tests, `tests/crate_edges_test.py`).
- **Real-game parity:** Not run; every rule remains **UNVERIFIED** in the running game.
