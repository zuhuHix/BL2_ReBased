# Native analysis: map-load `NotRead` gaps (`game_info`, `player`, `bringup`, `mapload`)

AI-assisted (Antigravity).

**Status: UNVERIFIED in the running game.** Every behavioral rule below comes from clean-room native binary analysis of `Borderlands2.exe` (Ghidra 12.1.4 headless, raw artifacts kept under ignored `local/analysis/mapload_gaps/`), UnrealScript bytecode inspection (`research/script_disasm.py`), and cooked-UPK class censuses across the installed packages (`Engine.upk`, `WillowGame.upk`, and the seven other core packages). No live `bl-sdk` session was run in this lane.

This note is the follow-up gap closure for [NATIVE_MAP_LOAD.md](NATIVE_MAP_LOAD.md). It audits every remaining `NotRead` / `not_read` mention across:

1. `crates/ow-world/src/world/mapload/game_info.rs` (11 mentions; 8 runtime sites)
2. `crates/ow-world/src/world/mapload/player.rs` (9 mentions; 6 runtime sites)
3. `crates/ow-world/src/world/mapload/bringup.rs` (7 mentions; 6 runtime sites)
4. `crates/ow-world/src/world/mapload.rs` (3 mentions; 3 runtime sites)

No production code is edited in this lane.

---

## 0. Complete `NotRead` disposition map (30 mentions, 23 runtime sites)

Doc-comment mentions (`game_info.rs` lines 9, 39, 102; `player.rs` line 29; `bringup.rs` line 77) and helper definitions (`game_info.rs` lines 104, 207–208; `player.rs` lines 118–119) update alongside the runtime sites below.

| # | File & line | Guard / pending item | Disposition | Summary of native rule (`UNVERIFIED`) |
|---|---|---|---|---|
| 1 | `game_info.rs:129` | Prefixed `DefaultGame` key (`+`, `-`, `.`, `!`) in game INI | **Closed** (§1.4) | Overlay (`Combine`) files execute `+` add-unique, `-` remove-single, `.` add-duplicate, `!` remove-all; base (`Read`) files treat prefix characters as literal key characters. |
| 2 | `game_info.rs:132` | Second `DefaultGame` in `[Engine.GameInfo]` | **Closed** (§1.4) | Last assignment wins in single-value lookup (`GetString`): overlay plain lines overwrite in place, and base/duplicate inserts prepend to the hash bucket chain so lookup sees the newest entry first. |
| 3 | `game_info.rs:136` | Quoted `DefaultGame` value in game INI | **Closed** (§1.4) | When a trimmed value starts with `"`, native unescapes characters up to the closing `"` (or end of line), decoding `\\`, `\"`, `\n`, and two-hex-digit `\XX` escapes. |
| 4 | `game_info.rs:256` | `NetMode != NM_Standalone` in `spawn_game_info` | **Closed** (§1.1) | `UWorld::SetGameInfo` skips ONLY when a network client connection or demo playback client connection is active (`NetMode == NM_Client`), or when `WorldInfo.Game` is already set. Standalone, dedicated server, and listen server all run it. |
| 5 | `game_info.rs:262` | `begun_play()` true in `spawn_game_info` | **Closed** (§1.1) | `UWorld::SetGameInfo` does not check `bBegunPlay`; `UEngine::LoadMap` invokes it before `UWorld::BeginPlay`, and calling it afterwards simply spawns the `GameInfo` actor with standard post-begin-play spawning. |
| 6 | `game_info.rs:267` | `WorldInfo.DefaultGameType` set | **Closed** (§1.1, §1.2) | When `GAME=` does not load a class and `WorldInfo.DefaultGameType` is non-None, `GameClass` takes `DefaultGameType` and `SetGameType` is invoked on `GameClass`'s class default object (CDO). |
| 7 | `game_info.rs:276` | `GAME=` URL option present | **Closed** (§1.1, §1.2) | Parses `GAME=` from the `?`-joined options, resolves short aliases via `Engine.GameInfo` CDO `GameInfoClassAliases`, loads as subclass of `Engine.GameInfo`; on failure logs warning and falls through to `DefaultGameType` / INI; on success invokes `SetGameType` on the loaded class's CDO. |
| 8 | `game_info.rs:282` | Missing `[Engine.GameInfo] DefaultGame` & `WillowGame.ini` override | **Closed** (§1.1, §1.3) | Game INI merges `BaseGame.ini` -> `DefaultGame.ini` (`BasedOn=` chain) with user `WillowGame.ini` overlaid on top (so `WillowGame.ini` overrides `DefaultGame.ini`). Uses `DefaultServerGame` on dedicated/listen servers (`Client == None` or `?Listen`), `DefaultGame` otherwise. If absent or unloadable, falls back to `Engine.GameInfo` and skips `SetGameType`. |
| 9 | `player.rs:140` | Local-player spawn on a network client | **Closed** (§2.1) | On `!IsServer()` (`NM_Client`), loads `GameEngine.PendingLevelPlayerControllerClassName` (falling back to `Engine.PlayerController`), spawns at origin, assigns `LocalPlayer.Actor`, sets `NetPlayerIndex` from `Engine.GamePlayers` index (or `255` if absent), notifies viewport client, clears `bSentSplitJoin`. |
| 10 | `player.rs:143` | `GetUniqueNetId` unknown answer | **Closed** (§2.2) | `Engine.LocalPlayer.GetUniqueNetId` is pure UnrealScript: queries `GameEngine.OnlineSubsystem.PlayerInterface.GetUniquePlayerId(ControllerId, out Result)` when present, otherwise returns zeroed `UniqueNetId`. Without an online subsystem, `Empty` is exact; a present online subsystem is `LayerAbsent("online subsystem")`. |
| 11 | `player.rs:148` | Non-default `remote_role` passed by caller | **Closed** (§2.1) | `ULocalPlayer::SpawnPlayActor` unconditionally passes `ROLE_SimulatedProxy` (`1`) as `RemoteRole` to `UWorld::SpawnPlayActor`. |
| 12 | `player.rs:153` | `remote_role == None` ("which role the engine passes") | **Closed** (§2.1) | `ULocalPlayer::SpawnPlayActor` unconditionally passes `ROLE_SimulatedProxy` (`1`); `UWorld::SpawnPlayActor` sets `Role = ROLE_Authority` (`3`) and `RemoteRole = ROLE_SimulatedProxy` (`1`). |
| 13 | `player.rs:156` | Local player that already has `Actor` set | **Closed** (§2.1) | Neither `ULocalPlayer::SpawnPlayActor` nor `UWorld::SpawnPlayActor` refuses an already-set `LocalPlayer.Actor`; `LocalPlayer.Actor` is unconditionally overwritten with the new controller (or `None` on failure). |
| 14 | `player.rs:198` | `Login` returned `None` with empty `ErrorMessage` | **Closed** (§2.3) | `UWorld::SpawnPlayActor` returns `None`, `ULocalPlayer::SpawnPlayActor` sets `LocalPlayer.Actor = None` and returns `false`, and `UEngine::LoadMap` skips error localization when the error string is empty and continues cleanly. |
| 15 | `bringup.rs:158` | `game_info()` outside map route when `WorldInfo.Game == None` | **Closed** (§1.1) | Same full `UWorld::SetGameInfo` rule as items 4–8 (or, inside `UWorld::BeginPlay` itself, `WorldInfo.Game == None` simply skips `InitGame` and post-bringup `GameInfo` hooks without spawning a `GameInfo`). |
| 16 | `bringup.rs:271` | `bringup::pending()` list of 9 `NotYet::not_read` items | **Closed / Reclassified** (§3.4) | All 9 items are now identified: `WillowGameInfo.PreBeginPlay`'s `Hardcore` command-line check discards its result (no-op); the pre-bringup flag is an engine global, not a `GameInfo` field; `PhysicsVolume`, `RF_PendingKill`, `InitExecution`, `DefaultPhysicsVolume`, and `SpawnPlayActor` call-site are closed; remaining engine-subsystem items (time-reset helper, Kismet `GameSequences`, `ULevel::SortActorList`, component/volume/registration layers) reclassify from `NotRead` to `LayerAbsent`. |
| 17 | `bringup.rs:279` | `bLoadIfPhysXLevel0/1/2` filter in `init_actor` | **Closed** (§3.2) | Reads `Engine.PhysXLevel` (`0`, `1`, `2`). Keeps actor iff the matching `bLoadIfPhysXLevel{0,1,2}` flag is set. If clear: non-static actors are destroyed (`DestroyActor`); static actors are hidden (`SetHidden(true)`) and have `SetCollisionType(COLLIDE_NoCollision)`. |
| 18 | `bringup.rs:328` | Network client bring-up pass | **Closed** (§3.2) | In `ULevel::InitializeActorsForPlay`, when `NetMode == NM_Client` and `!actor.bScriptInitialized`: destroys actors with `!bStatic && !bNoDelete`; otherwise if `!bExchangedRoles`, swaps `Role` and `RemoteRole` and sets `bExchangedRoles = true`. |
| 19 | `bringup.rs:387` | `map_route_pending()`: `WorldInfo.NavigationPointList` at load | **Partially Closed / Layer Guard** (§3.5) | `UWorld::AddLevelNavList` prepends each level's `NavListStart..NavListEnd` (plus `CoverList` and `PylonList`) onto `WorldInfo.NavigationPointList` after calling each point's level-added registration virtual; dynamic additions use `ULevel::AddToNavList`. Reading the untagged tail of `ULevel` from cooked packages stays a package-loader gap (`LayerAbsent` / loader follow-up; see §3.5). |
| 20 | `bringup.rs:410` | `skip_static()` (`RouteMode::SkipStatic`) | **Closed** (§3.1, §3.3) | `UEngine::LoadMap` calls `UWorld::BeginPlay(URL, bResetTime = true)`, and `UWorld::BeginPlay` passes `bSkipStatic = false` (`RouteMode::EveryActor`) to both `InitializeActorsForPlay` and `RouteActorInitialization`. When `bSkipStatic = true` is passed (e.g. level streaming), both passes skip `bStatic` actors completely and `RouteActorInitialization` skips `AddLevelNavList` and world-level navigation/path setup. |
| 21 | `mapload.rs:252` | `mapload::pending()`: "the begin-play pass" | **Reclassified** (§3.6) | Placeholder predating `bringup.rs`; behavior is read and implemented in `bringup::bring_up_for_play`. Keep as caller-boundary `LayerAbsent` (not run by `load_map` itself) or remove once wired. |
| 22 | `mapload.rs:256` | `mapload::pending()`: "the game info" | **Reclassified** (§3.6) | Placeholder predating `game_info.rs`; behavior is read and implemented in `game_info::spawn_game_info`. Reclassify from `NotRead` to caller-boundary `LayerAbsent`. |
| 23 | `mapload.rs:260` | `mapload::pending()`: "the local player's play actor" | **Reclassified** (§3.6) | Placeholder predating `player.rs`; behavior is read and implemented in `player::spawn_play_actor`. Reclassify from `NotRead` to caller-boundary `LayerAbsent`. |

---

## 1. `UWorld::SetGameInfo` and game INI resolution (`game_info.rs`)

### 1.1 Exact `UWorld::SetGameInfo` control flow

**Class census (cooked packages, all 9 core UPKs):**
- `Engine.WorldInfo`: 1 class (no subclasses).
- `Engine.GameInfo`: 5 classes total across all cooked packages: `Engine.GameInfo`, `GameFramework.PlayerCollectorGame`, `GearboxFramework.GearboxGameInfo`, `WillowGame.WillowCoopGameInfo`, and `WillowGame.WillowGameInfo`.
- `SetGameType(string MapName, string Options, string Portal)`: defined **only** on `Engine.GameInfo`. Zero subclass overrides exist in the cooked packages. Its UnrealScript body simply returns `default.Class`.

**Native behavior (`UWorld::SetGameInfo`, `UNVERIFIED` in game):**

1. **Early no-op gate.** The routine immediately returns without modifying the world if ANY of the following holds:
   - The world has a `NetDriver` whose `ServerConnection` is non-null (network client, `NM_Client`).
   - The world has a `DemoRecDriver` whose `ServerConnection` is non-null (demo playback client).
   - `WorldInfo.Game` is already non-None.
   - Note: `NM_Standalone` (`0`), `NM_DedicatedServer` (`1`), and `NM_ListenServer` (`2`) all proceed past this gate. `WorldInfo.bBegunPlay` is **not** checked here; `UEngine::LoadMap` always calls `SetGameInfo` before `UWorld::BeginPlay`, and if `SetGameInfo` were called after `bBegunPlay` became true, `SpawnActor` would run standard post-begin-play actor spawning.

2. **URL options formatting.** Builds the `?`-prefixed option string from the URL's `Op` array (each option joined with a leading `?`) and extracts the `GAME=` value (case-insensitive key match).

3. **Step A — `GAME=` URL option.** If `GAME=` is non-empty:
   - Resolves short aliases by checking `Engine.GameInfo`'s class default object (`GameInfoClassAliases` array: case-insensitive match on `ShortName` replaces the string with `GameClassName`; if no alias matches, the original string is kept).
   - Calls `StaticLoadClass(Engine.GameInfo, None, GameClassName)`.
   - If loading fails (or the loaded class is not a subclass of `Engine.GameInfo`), logs `"WARNING: GameInfo class '<name>' not found (or could not be loaded)"`, leaves `GameClass = None`, and falls through to Step B.

4. **Step B — `WorldInfo.DefaultGameType`.** If `GameClass` is still `None`:
   - Reads `WorldInfo.DefaultGameType`. If non-None, sets `GameClass = WorldInfo.DefaultGameType`.

5. **Step C — Game INI fallback.** If `GameClass` is still `None` (i.e. `DefaultGameType` was `None` and `GAME=` was absent or failed to load):
   - Chooses the INI config path:
     - When the engine has a `Client` viewport subsystem AND the URL does NOT contain the `Listen` option: `game-ini:Engine.GameInfo.DefaultGame`.
     - Otherwise (dedicated server without a `Client`, or listen server with `?Listen`): `game-ini:Engine.GameInfo.DefaultServerGame`.
   - Calls `StaticLoadClass(Engine.GameInfo, None, <config-path>)`.
   - If that load fails (including when the INI key is missing or empty), sets `GameClass = Engine.GameInfo` directly and **skips Step D (`SetGameType`)**.

6. **Step D — `SetGameType` event.** Whenever `GameClass` is non-None from Steps A, B, or a successful Step C (everything except the Step C failure fallback to `Engine.GameInfo`):
   - Obtains `GameClass`'s class default object (CDO), cast to `Engine.GameInfo`.
   - Invokes the UnrealScript event `SetGameType(MapName, Options, Portal)` on that CDO.
   - Replaces `GameClass` with the returned class. (Because no class in the cooked packages overrides `Engine.GameInfo.SetGameType`, which returns `default.Class`, this returns `GameClass` unchanged for all installed classes; synthetic tests with an overriding `SetGameType` on `GameClass`'s CDO must honor the returned class.)

7. **Step E — Spawn and store.**
   - Spawns an instance of `GameClass` into the persistent level and stores the result in `WorldInfo.Game`.
   - If spawn returns `None`, logs `"GameInfo class '<name>' not found (or could not be loaded)"` and leaves `WorldInfo.Game = None`.
   - Note: `SetGameInfo` does **not** set any extra flag on the spawned `GameInfo`.

### 1.2 Receiver of `SetGameType` (closes `game_info.rs:267` and `:276`)

The receiver of `SetGameType(MapName, Options, Portal)` is **always the class default object (`GetDefaultObject()`) of the `GameClass` selected by Steps A–C** — never `WorldInfo`, never an already-spawned instance, and never fixed to `Engine.GameInfo`'s CDO when a subclass was chosen.

- If `GAME=` loaded `WillowGame.WillowCoopGameInfo`, the receiver is `WillowCoopGameInfo`'s CDO.
- If `GAME=` was absent (or failed to load) and `WorldInfo.DefaultGameType` is `WillowGame.WillowGameInfo`, the receiver is `WillowGameInfo`'s CDO.
- If both were absent and `DefaultGame` loaded `WillowGame.WillowCoopGameInfo`, the receiver is `WillowCoopGameInfo`'s CDO.
- Only when Step C's INI lookup fails and falls back to `Engine.GameInfo` is `SetGameType` skipped entirely.

### 1.3 Game INI hierarchy (`WillowGame.ini` vs `DefaultGame.ini`, closes `game_info.rs:282`)

Native config initialization builds `GGameIni` (`game-ini:`) through a multi-file hierarchy (`UNVERIFIED` in game):

1. Starts from the game's default config file (`DefaultGame.ini`, overridable on the command line via `DEFGAMEINI=`) and recursively follows `[Configuration] BasedOn=` entries (so `BaseGame.ini` is read as the base, then `DefaultGame.ini` is combined on top of it).
2. Merges the user's generated/saved `WillowGame.ini` (overridable via `GAMEINI=`) on top of that hierarchy (or reads `WillowGame.ini` directly when already generated and up to date with the defaults).
3. Therefore, **`WillowGame.ini` overrides `DefaultGame.ini`** whenever present and newer/active.
4. When `[Engine.GameInfo] DefaultGame` (or `DefaultServerGame` on servers) is absent or empty across the merged game INI, native does **not** error — Step C falls back to `Engine.GameInfo` (skipping `SetGameType`).

### 1.4 INI parsing semantics: quotes, prefixes, and duplicates (closes `game_info.rs:129, 132, 136`)

Native `FConfigFile` has two distinct parsing modes (`UNVERIFIED` in game):

- **Common rules (both `Read` and `Combine`):**
  - Splits lines on `\r` and `\n`, joining continuation lines that end with `\\` (replacing the trailing `\\` and line-break whitespace with spaces).
  - Recognizes `[Section]` headers when a line begins with `[` and ends with `]` (matched case-insensitively).
  - Skips lines before any section header, blank lines, lines starting with `;`, and lines without `=`.
  - Splits each entry at the first `=`. Strips leading and trailing spaces (`' '`) and tabs (`'\t'`) from both key and value.
  - **Quoted values:** If the trimmed value begins with `"`, native scans from the character after the opening `"` until the next unescaped `"` or end of line, decoding four escape sequences:
    - `\\` -> `\`
    - `\"` -> `"`
    - `\n` -> newline
    - `\XX` (any other backslash followed by two characters) -> single character whose code point is parsed from the two hex digits (non-hex digits contribute `0`).
    - Anything after the closing `"` on the same line is ignored. A value that does *not* start with `"` (even if it contains or ends with `"`) is taken literally after trimming spaces/tabs.

- **Overlay files (`Combine`, used for `DefaultGame.ini` layered over `BaseGame.ini`):**
  - After trimming leading spaces/tabs from the key (and before trimming trailing spaces/tabs), checks the first character for one of four array/map prefix operators:
    - `+Key=Value`: **add unique** — inserts `(Key, Value)` only if an identical `(Key, Value)` entry does not already exist in the section.
    - `-Key=Value`: **remove single** — removes one matching `(Key, Value)` entry from the section.
    - `.Key=Value`: **add duplicate** — unconditionally inserts another `(Key, Value)` entry, even if the key or pair already exists.
    - `!Key=...`: **remove all** — deletes every entry for `Key` in the section (value is ignored).
    - **Plain `Key=Value` (no prefix):** Looks up `Key` in the section; if an entry already exists, **overwrites its value in place**; otherwise inserts `(Key, Value)`.

- **Base files (`Read`, used for `BaseGame.ini` and user `WillowGame.ini`):**
  - Does **not** strip `+`, `-`, `.`, or `!` from keys; those characters remain part of the key name.
  - Every `Key=Value` line unconditionally inserts `(Key, Value)` into the section's multimap.

- **Duplicate-key resolution for single-value lookup (`GetString`, used for `DefaultGame`):**
  - `StaticLoadClass` / `ResolveName` recognizes five case-insensitive config prefixes (`engine-ini:`, `game-ini:`, `input-ini:`, `editor-ini:`, `ui-ini:`), splits the suffix after `:` at the **last `.`** into `(Section, Key)` (so `game-ini:Engine.GameInfo.DefaultGame` queries section `Engine.GameInfo`, key `DefaultGame`), calls `GetString` on the merged game INI, and if missing returns failure cleanly so `SetGameInfo` falls back to `Engine.GameInfo`. When found, `ResolveName` also strips optional UE3 single-quoted class syntax (`Class'Pkg.Name'` -> `Pkg.Name`) before loading.
  - Each section stores entries in a hash multimap whose `Add` operation **prepends** the new element to the front of its hash bucket chain (and whose post-parse rehash walks elements in ascending insertion order, likewise prepending later entries ahead of earlier ones).
  - Single-value lookup (`Find` / `GetString`) walks the bucket chain from the head and returns the first match.
  - Consequently, **last assignment wins** in all cases:
    - Two plain `DefaultGame=` lines in a `Combine` file (`DefaultGame.ini`): the second overwrites the first in place -> **last wins**.
    - Two `DefaultGame=` lines in a `Read` file (`WillowGame.ini` / `BaseGame.ini`), or `.DefaultGame=` in a `Combine` file: the later entry sits ahead of the earlier one in the bucket chain -> **last wins**.
    - `+DefaultGame=X` when `(DefaultGame, X)` is absent: prepends `X` -> `X` wins; when `(DefaultGame, X)` is already present: no-op.
    - `-DefaultGame=X`: removes one matching `(DefaultGame, X)` pair, exposing any earlier value beneath it.
    - `!DefaultGame=`: clears all entries for `DefaultGame` until a subsequent line defines one.

---

## 2. `ULocalPlayer::SpawnPlayActor` and `UWorld::SpawnPlayActor` (`player.rs`)

### 2.1 Network client branch, `RemoteRole`, and existing `Actor` (closes `player.rs:140, 148, 153, 156`)

**Class census (cooked packages, all 9 core UPKs):**
- `Engine.LocalPlayer`: 1 class (no subclasses).
- `Engine.PlayerController`: subclassed through `WillowGame.WillowPlayerController` (and split-screen/debug subclasses).

**Native behavior (`ULocalPlayer::SpawnPlayActor` and `UWorld::SpawnPlayActor`, `UNVERIFIED` in game):**

1. **No guard against an existing `LocalPlayer.Actor` (closes `player.rs:156`).** Neither `ULocalPlayer::SpawnPlayActor` nor `UWorld::SpawnPlayActor` checks whether `LocalPlayer.Actor` is already non-None. Both branches unconditionally overwrite `LocalPlayer.Actor` with the newly spawned controller (or `None` if server `Login` fails).

2. **Server / standalone branch (`World.IsServer()` — `NM_Standalone`, `NM_DedicatedServer`, `NM_ListenServer`):**
   - Calls `LocalPlayer.GetUniqueNetId()` (see §2.2).
   - Calls `UWorld::SpawnPlayActor(URL, ROLE_SimulatedProxy, Player, UniqueId, OutError, NetPlayerIndex)`.
   - **`RemoteRole` is unconditionally `ROLE_SimulatedProxy` (`1`)** (closes `player.rs:148` and `:153`). Inside `UWorld::SpawnPlayActor`, after `GameInfo.Login` returns a non-None `PlayerController`, the engine assigns `controller.Role = ROLE_Authority` (`3`) and `controller.RemoteRole = RemoteRole` (`ROLE_SimulatedProxy` = `1`), binds `controller.SetPlayer(Player)`, and sets `LocalPlayer.Actor = controller`.
   - Returns `LocalPlayer.Actor != None`.

3. **Network client branch (`!World.IsServer()`, i.e. `NM_Client` — closes `player.rs:140`):**
   - Casts `GEngine` to `Engine.GameEngine` and reads `PendingLevelPlayerControllerClassName` (`StrProperty` on `Engine.GameEngine`).
   - Loads that class via `StaticLoadClass(Engine.PlayerController, None, class_name)`. If the name is empty or fails to load, falls back to `Engine.PlayerController`.
   - Spawns the controller directly via `UWorld::SpawnActor` at zero location and zero rotation (does **not** call `GameInfo.Login`).
   - Casts the spawned actor to `Engine.PlayerController` and stores it in `LocalPlayer.Actor`.
   - Sets `controller.NetPlayerIndex` to the `LocalPlayer`'s index inside `Engine.GamePlayers` (or `255` if not found in `GamePlayers`).
   - Calls `controller.SetPlayer(LocalPlayer)`, notifies the viewport client, clears `LocalPlayer.bSentSplitJoin`, and returns `LocalPlayer.Actor != None`.

### 2.2 `Engine.LocalPlayer.GetUniqueNetId` (closes `player.rs:143`)

Disassembled directly from `Engine.upk` (`research/script_disasm.py`, `UNVERIFIED` in game):

- `Engine.LocalPlayer.GetUniqueNetId()` is pure UnrealScript (not native).
- Casts `Outer` to `Engine.GameEngine`.
- If the cast succeeds and `GameEngine.OnlineSubsystem != None` and `OnlineSubsystem.PlayerInterface != None`, calls `PlayerInterface.GetUniquePlayerId(ControllerId, out Result)` and returns `Result`.
- Otherwise returns a zeroed `UniqueNetId` struct (`Empty`).
- **Disposition:** When no online subsystem is present (all offline/headless runs), `NetIdAnswer::Empty` is the exact game answer — not a `NotRead`. If a caller explicitly models an active `OnlineSubsystem`, that is `LayerAbsent("online subsystem")`, not `NotRead`.

### 2.3 `Login` returning `None` with empty `ErrorMessage` (closes `player.rs:198`)

Traced end-to-end across `UWorld::SpawnPlayActor` -> `ULocalPlayer::SpawnPlayActor` -> `UEngine::LoadMap` (`UNVERIFIED` in game):

1. When `GameInfo.Login(...)` returns `None`, `UWorld::SpawnPlayActor` logs the failure and returns `None` immediately (regardless of whether `Error` is empty or non-empty).
2. `ULocalPlayer::SpawnPlayActor` stores `LocalPlayer.Actor = None` and returns `false`.
3. `UEngine::LoadMap` tests whether `OutError` is non-empty; only when non-empty does it localize/format the failure string. It logs the failure and continues the `GamePlayers` loop cleanly without crashing or raising an error.
4. **Disposition:** `player.rs:198` should return `Ok(PlayActorOutcome::LoginFailed { error: String::new() })` (or equivalent non-`NotRead` outcome), matching the non-empty-error path.

---

## 3. `UWorld::BeginPlay`, `InitializeActorsForPlay`, and `RouteActorInitialization` (`bringup.rs`, `mapload.rs`)

### 3.1 Exact call arguments from `UEngine::LoadMap` and `UWorld::BeginPlay` (closes `bringup.rs:410`)

Verified directly from the x86 call sites in `UEngine::LoadMap` and `UWorld::BeginPlay` (`UNVERIFIED` in game):

- `UEngine::LoadMap` calls `UWorld::BeginPlay(URL, bResetTime = true)`.
- Inside `UWorld::BeginPlay`, when `WorldInfo.bBegunPlay == false`, both `ULevel::InitializeActorsForPlay` and `ULevel::RouteActorInitialization` are called with **`bSkipStatic = false`** (`RouteMode::EveryActor`).
- When a caller (such as level streaming) passes `bSkipStatic = true` (`RouteMode::SkipStatic`):
  - `ULevel::InitializeActorsForPlay` skips every actor with `bStatic == true`.
  - `ULevel::RouteActorInitialization` skips the upfront `AddLevelNavList` + world navigation/cover/pylon setup block AND skips every actor with `bStatic == true` in both Pass 1 and Pass 2 (so static actors do not receive `PreBeginPlay`, `PostBeginPlay`, `SetInitialState`, component begin-play, or `bScriptInitialized = true` during that call).

### 3.2 `ULevel::InitializeActorsForPlay`: network client pass, PhysX filter, and actor init (closes `bringup.rs:279, 328`)

Exact per-actor order in `ULevel::InitializeActorsForPlay(bSkipStatic)` (`UNVERIFIED` in game), iterating `Level.Actors` in index order:

1. **Skip guard:** Skip null slots. If `bSkipStatic` is true and `actor.bStatic` is true, skip the actor entirely.
2. **Network client pass (closes `bringup.rs:328`):** When `!World.IsServer()` (`NetMode == NM_Client`) AND `!actor.bScriptInitialized`:
   - If `!actor.bStatic && !actor.bNoDelete`: destroy the actor (`DestroyActor(actor, bNetForce = false, bShouldModifyLevel = true)`).
   - Else if `!actor.bExchangedRoles`: swap `actor.Role` and `actor.RemoteRole`, and set `actor.bExchangedRoles = true`.
3. **PhysX level filter (closes `bringup.rs:279`):** Reads `level = Engine.GetPhysXLevel()` (backed by `Engine.PhysXLevel`: `0` = low, `1` = medium, `2` = high).
   - An actor passes the filter iff `(level == 0 && actor.bLoadIfPhysXLevel0) || (level == 1 && actor.bLoadIfPhysXLevel1) || (level == 2 && actor.bLoadIfPhysXLevel2)`.
   - If the actor fails the filter:
     - When `!actor.bStatic`: destroy the actor (`DestroyActor(actor, false, true)`).
     - When `actor.bStatic`: call `actor.SetHidden(true)` and `actor.SetCollisionType(COLLIDE_NoCollision)` (value `1`).
4. **Core actor initialization:** When `!actor.bDeleteMe && !actor.IsPendingKill()` (`RF_PendingKill` clear):
   - Set `actor.LastRenderTime = -f32::MAX` (largest-magnitude negative finite IEEE-754 `f32`, equal to Rust `f32::MIN`).
   - Set `actor.PhysicsVolume = WorldInfo.GetDefaultPhysicsVolume()`.
   - Clear `actor.Touching` to an empty array.
   - If `!actor.bScriptInitialized` or the actor has no script `StateFrame`: invoke `InitExecution()` (initializes the actor's script execution state frame).

### 3.3 `ULevel::RouteActorInitialization` details

Confirmed from `ULevel::RouteActorInitialization(bSkipStatic)` (`UNVERIFIED` in game):

- When `!bSkipStatic`: runs `UWorld::AddLevelNavList(Level, true)`, navigation/path setup, and checks the engine game-info/world setup hook before Pass 1.
- **Pass 1:** For every non-null actor (skipping `bStatic` if `bSkipStatic`):
  - If `!bScriptInitialized` and (`!bStatic || bRouteBeginPlayEvenIfStatic`): calls the actor's native `PreBeginPlay` virtual (which fires script `PreBeginPlay`, calls the post-pre setup virtual, and adjusts `TickGroup` for `PHYS_RigidBody` actors).
  - Queries the actor's physics volume and collects non-blocking physics volumes into a temporary list for Pass 2.
- **Pass 2:** For every non-null actor (skipping `bStatic` if `bSkipStatic`):
  - If `!bScriptInitialized`: assigns physics volumes using the collected list.
  - If `!bStatic || bRouteBeginPlayEvenIfStatic`: invokes component `BeginPlay` on each `bAttached` entry in `actor.Components`.
  - If `!bScriptInitialized`:
    - If `!bStatic || bRouteBeginPlayEvenIfStatic`: calls the actor's native `PostBeginPlay` virtual (fires script `PostBeginPlay`, then if `!bDeleteMe` fires `SetInitialState`, then if `Base == None && bCollideWorld && bShouldBaseAtStartup && Physics in {PHYS_None, PHYS_Rotating}` calls `FindBase`), and if the actor is a `Pawn` or `SkeletalMeshActor` (or subclass), registers it with the world's subsystem list.
    - Else (non-routing static actor): sets `actor.bScriptInitialized = true`.

### 3.4 Resolution of all 9 items in `bringup::pending()` (closes `bringup.rs:271`)

| # | Existing `bringup::pending()` text | Native identity (`UNVERIFIED`) | New disposition |
|---|---|---|---|
| 1 | Flag set on the new `GameInfo` before bring-up | `UEngine::LoadMap` sets an engine-global map-load flag right before `UWorld::SetGameInfo`, **not** a property on `WorldInfo.Game`. Nothing mutates `GameInfo` between `SetGameInfo` and `BeginPlay`. | **Closed (no-op on `GameInfo`)** — remove from `pending()`. |
| 2 | Time reset's two engine calls | First call lazy-allocates/zeroes a singleton engine timing/physics helper struct; second resets its state to `0`. Zero UnrealScript property writes. | **Reclassify to `LayerAbsent`** ("engine timing helper"). |
| 3 | Bring-up's URL options and setup calls | Copies URL parts into engine-internal `UWorld.URL` (unless `?load`), clears two world strings and streaming-level bookkeeping fields, initializes rendering/physics/nav subsystems. No UnrealScript events or gameplay fields. | **Reclassify to `LayerAbsent`** ("world subsystem setup"). |
| 4 | Flagged engine object and second engine object of `BeginPlay` | First is `WorldInfo.GetDefaultPhysicsVolume()` (spawns `Engine.DefaultPhysicsVolume`, sets `Priority = -1000000` and `bNoDelete = true`); second is `UWorld::GetGameSequence()` (`PersistentLevel.GameSequences[0]->BeginPlay()`). | **First: Closed** (implement `DefaultPhysicsVolume` creation or `LayerAbsent("physics volume")` if unmodeled); **Second: Reclassify to `LayerAbsent`** ("Kismet sequence"). |
| 5 | `init_actor`: `PhysicsVolume`, unnamed object flag, script-execution virtual | `PhysicsVolume = WorldInfo.GetDefaultPhysicsVolume()`; unnamed object flag is `RF_PendingKill` (`IsPendingKill()`); virtual is `InitExecution()` (initializes script `StateFrame`). | **Closed** — implement `PhysicsVolume` + `RF_PendingKill` check (or mark `DefaultPhysicsVolume` as `LayerAbsent` if not spawned). |
| 6 | Per-level engine call after `BeginPlay` | `ULevel::SortActorList()`: keeps slot 0 (`WorldInfo`) and slot 1 (`DefaultBrush`), partitions remaining non-`bDeleteMe` actors into static non-replicated, static replicated (`iFirstNetRelevantActor`), and dynamic (`iFirstDynamicActor`), and rebuilds the `TickableActors` cache. | **Reclassify to `LayerAbsent`** ("level actor-list sort / tick cache"). |
| 7 | Routing engine calls without script events (physics volumes, component begin play, pre extra virtual, `Pawn`/`SkeletalMeshActor` registration) | Engine subsystem bookkeeping (`SetVolumes`, `UActorComponent::BeginPlay`, `AActor::PreBeginPlay` physics/tick-group hook, world `Pawn`/`SkeletalMeshActor` registration). | **Reclassify to `LayerAbsent`** ("collision/component/registration subsystems"). |
| 8 | `WillowGameInfo`'s `PreBeginPlay` override call with text `Hardcore` | `WillowGameInfo::PreBeginPlay` calls `Super::PreBeginPlay()`, then calls `ParseParam(appCmdLine(), "Hardcore")` and **discards the return value**. Exact no-op. | **Closed (exact no-op)** — remove from `pending()`. |
| 9 | Where map load calls `SpawnPlayActor` and where `GamePlayers` is filled | `UEngine::LoadMap` iterates `Engine.GamePlayers` immediately after `UWorld::BeginPlay` + async-loading flush, invoking `ULocalPlayer::SpawnPlayActor` on each entry; `Engine.GamePlayers` is populated during engine startup (`UGameEngine::Init` -> `ViewportClient.Init`). | **Closed** — remove from `pending()` (handled by `player::spawn_play_actor`). |

### 3.5 `map_route_pending()`: `WorldInfo.NavigationPointList` and `ULevel::Serialize` tail order (item 19, `bringup.rs:387`)

- **Runtime join:** `UWorld::AddLevelNavList(Level, bAutoAdd)` walks `Level.NavListStart` along `nextNavigationPoint`, calling each point's level-added registration virtual, then prepends `NavListStart..NavListEnd` onto `WorldInfo.NavigationPointList` (setting `NavListEnd.nextNavigationPoint = WorldInfo.NavigationPointList` and `WorldInfo.NavigationPointList = NavListStart`). It performs the analogous head-prepend for `CoverListStart..CoverListEnd` and `PylonListStart..PylonListEnd` when present.
- **Dynamic additions:** Dynamically spawned navigation points append to the level's tail via `ULevel::AddToNavList` (and trigger `AddLevelNavList` if the level's nav list was previously empty while running).
- **Cooked `ULevel::Serialize` field order (package version 832 / licensee 46, `UNVERIFIED` in game):** After `ULevelBase::Serialize` (tagged properties, `Actors` array, and `URL`), `ULevel::Serialize` reads in exact sequence:
  1. `Model` (object reference), `ModelComponents` (object-reference array), `GameSequences` (object-reference array).
  2. When loading a cooked archive (not a reference-collector pass): texture-instance maps (`TextureToInstancesMap`, `DynamicTextureInstances`), a length-prefixed legacy block that is skipped on load, cached PhysX BSP / static-mesh / per-triangle / convex-BSP data blocks and their version integers, and `ForceStreamTextures`.
  3. **The six navigation/cover/pylon object references in exact order:** `NavListStart`, `NavListEnd`, `CoverListStart`, `CoverListEnd`, `PylonListStart`, `PylonListEnd`.
  4. Trailing cross-level references (`CrossLevelActors`, cross-level cover GUIDs), precomputed visibility / light-volume / volume-distance-field blocks, and two trailing Gearbox licensee-version object references.
- **Remaining boundary:** Decoding the binary physics/texture-map prefix in step 2 inside `ow-package` / `ow-world` to reach the six object references in step 3 is a package-deserialization follow-up (`LayerAbsent`, not an unread runtime behavior of `AddLevelNavList`). Once the loader exposes `NavListStart..PylonListEnd`, `bringup.rs` can run the exact prepend join above; until then, keep a single `LayerAbsent` ("ULevel binary tail / nav-list loader") entry in `map_route_pending()`.

### 3.6 `mapload.rs` pending list (items 21–23, `mapload.rs:252, 256, 260`)

The three `NotYet::not_read` items in `mapload::pending()` ("the begin-play pass", "the game info", "the local player's play actor") were placeholders written before `bringup.rs`, `game_info.rs`, and `player.rs` existed. All three stages are now fully read and implemented in their dedicated modules. Reclassify those three entries in `mapload::pending()` from `NotRead` to caller-delegated `LayerAbsent` (stating that `load_map` itself loads the package and leaves those stages to `spawn_game_info`, `bring_up_for_play`, and `spawn_play_actor`), or omit them where a higher-level orchestrator runs all four stages together.

---

## 4. Implementer checklists (for the follow-up implementation lane)

### 4.1 `crates/ow-world/src/world/mapload/game_info.rs`
1. **INI parser (`default_game_from_ini` + overlay support):**
   - Support quoted values (`"`...`"` with `\\`, `\"`, `\n`, `\XX` unescaping).
   - Support duplicate `DefaultGame` keys with **last-wins** semantics.
   - Support overlay prefix operators (`+`, `-`, `.`, `!`) for `DefaultGame.ini` (`Combine` mode) while keeping literal keys for `Read` mode (and allow passing merged `BaseGame.ini` -> `DefaultGame.ini` -> `WillowGame.ini` text or layering them in order).
   - Remove the 3 `NotRead` refusals at lines 129, 132, 136.
2. **`choose()` / `spawn_game_info()`:**
   - Line 256: Return early no-op (`AlreadySet` / new `ClientSkipped` branch) on `NM_Client` (`3`); allow `NM_Standalone` (`0`), `NM_DedicatedServer` (`1`), and `NM_ListenServer` (`2`).
   - Line 262: Remove the `begun_play()` `NotRead` refusal.
   - Line 276 (`GAME=`): Implement alias lookup via `Engine.GameInfo` CDO `GameInfoClassAliases`, load class, log & fall through on load failure, invoke `SetGameType` on the loaded class's CDO on success.
   - Line 267 (`WorldInfo.DefaultGameType`): When `GAME=` did not load a class and `DefaultGameType` is set, select `DefaultGameType` and invoke `SetGameType` on its CDO.
   - Line 282 (INI fallback): Use `DefaultServerGame` when dedicated/listen (`?Listen` or no client), `DefaultGame` otherwise; on missing/unloadable key, fall back to `Engine.GameInfo` and skip `SetGameType`.

### 4.2 `crates/ow-world/src/world/mapload/player.rs`
1. Line 140: Implement the `NM_Client` branch (read `GameEngine.PendingLevelPlayerControllerClassName`, fallback `Engine.PlayerController`, spawn at origin, assign `LocalPlayer.Actor`, set `NetPlayerIndex`, clear `bSentSplitJoin`).
2. Line 143: Default offline `GetUniqueNetId` to `NetIdAnswer::Empty` (exact script behavior when `OnlineSubsystem` is absent); use `LayerAbsent("online subsystem")` only if an active online subsystem is modeled.
3. Lines 148 & 153: Remove `NotRead` guards on `remote_role`; default/unconditionally pass `ROLE_SimulatedProxy` (`1`), writing `Role = ROLE_Authority` (`3`) and `RemoteRole = ROLE_SimulatedProxy` (`1`).
4. Line 156: Remove the existing-`LocalPlayer.Actor` `NotRead` guard; overwrite `LocalPlayer.Actor` unconditionally.
5. Line 198: Handle `Login` returning `None` with empty `ErrorMessage` cleanly as `PlayActorOutcome::LoginFailed { error: String::new() }`.

### 4.3 `crates/ow-world/src/world/mapload/bringup.rs` and `mapload.rs`
1. `bringup.rs:158`: Either route through the full `spawn_game_info` or allow `WorldInfo.Game == None` inside `bring_up_for_play` (skipping `InitGame` and post-bringup `GameInfo` hooks, matching native `UWorld::BeginPlay`).
2. `bringup.rs:279`: Read `Engine.PhysXLevel` (defaulting to the configured engine level `0`/`1`/`2`), check `bLoadIfPhysXLevel{0,1,2}`, destroy failing non-static actors, and set `Hidden` + `COLLIDE_NoCollision` on failing static actors.
3. `bringup.rs:328`: Implement the `NM_Client` actor-init pass (destroy `!bStatic && !bNoDelete`; else swap `Role`/`RemoteRole` and set `bExchangedRoles = true` when `!bExchangedRoles`).
4. `bringup.rs:410`: Implement `RouteMode::SkipStatic` (skip `bStatic` actors in both `init_actor` and `route`, and skip nav-list join). Document `RouteMode::EveryActor` + `bResetTime = true` as `UEngine::LoadMap`'s call arguments.
5. `bringup.rs:271`, `bringup.rs:387`, `mapload.rs:252/256/260`: Remove closed items (`Hardcore`, pre-bringup flag, `SpawnPlayActor` call-site) and reclassify remaining engine-subsystem / loader items from `NotRead` to `LayerAbsent`.

---

## 5. Synthetic test vectors

All vectors use invented names and synthetic packages (`AGENTS.md` rule 9).

1. **INI parsing (`game_info.rs`):**
   - Quoted value `"TestPkg.TestGame"` -> `Some("TestPkg.TestGame")`; escaped `"TestPkg.\\\"A\\n\\41"` -> `Some("TestPkg.\"A\nA")`.
   - Duplicate plain `DefaultGame=Pkg.First` then `DefaultGame=Pkg.Second` -> `Some("Pkg.Second")` (last wins).
   - Overlay `!DefaultGame=` after `DefaultGame=Pkg.First` -> `None`; `-DefaultGame=Pkg.Second` after `.DefaultGame=Pkg.First` + `.DefaultGame=Pkg.Second` -> `Some("Pkg.First")`.
2. **`SetGameInfo` precedence (`game_info.rs`):**
   - `NetMode == NM_Client`: returns no-op without spawning `WorldInfo.Game`.
   - `NetMode == NM_ListenServer` with `?Listen`: selects `DefaultServerGame` instead of `DefaultGame`.
   - `GAME=shortalias` matching `GameInfoClassAliases`: resolves alias, loads class, calls `SetGameType` on loaded class's CDO.
   - `GAME=Missing.Class` with `WorldInfo.DefaultGameType = Pkg.MapGame`: falls through to `Pkg.MapGame`, calls `SetGameType` on `Pkg.MapGame`'s CDO.
   - `DefaultGameType == None`, `GAME=` absent, `DefaultGame` missing: spawns `Engine.GameInfo` and does **not** invoke `SetGameType`.
3. **`SpawnPlayActor` (`player.rs`):**
   - Standalone: passes `RemoteRole = ROLE_SimulatedProxy`, sets `Role = ROLE_Authority`, overwrites an already-populated `LocalPlayer.Actor`.
   - `Login` returns `None` with `Error == ""`: sets `LocalPlayer.Actor = None`, returns `LoginFailed { error: "" }` (not `NotRead`).
   - `NM_Client`: spawns `PendingLevelPlayerControllerClassName` (or `Engine.PlayerController` fallback) without calling `Login`, sets `NetPlayerIndex` from `GamePlayers` position (or `255`).
4. **Bring-up (`bringup.rs`):**
   - `PhysXLevel == 0` with `bLoadIfPhysXLevel0 == false`: non-static actor is destroyed; static actor becomes hidden with `COLLIDE_NoCollision`.
   - `NM_Client` with `!bScriptInitialized`: dynamic actor (`!bStatic && !bNoDelete`) destroyed; `bNoDelete` actor swaps `Role`/`RemoteRole` and sets `bExchangedRoles = true`.
   - `RouteMode::SkipStatic`: `bStatic` actor with `bRouteBeginPlayEvenIfStatic == true` is skipped in both init and routing passes.

---

## 6. `bl-sdk` live-check plan (to promote rules from `UNVERIFIED`)

1. Launch Sanctuary standalone (`NM_Standalone`); inspect `WorldInfo.Game` class, `WorldInfo.bBegunPlay`, `LocalPlayer.Actor.Role` (`3`), `LocalPlayer.Actor.RemoteRole` (`1`), and `Engine.PhysXLevel`.
2. Hook `Engine.GameInfo.SetGameType` during a map travel with `?GAME=` set and with `DefaultGameType` set; confirm the receiver object is the candidate class's CDO and that `WillowGame.ini` overrides `DefaultGame.ini`.
3. Inspect a static actor in Sanctuary whose `bLoadIfPhysXLevel0` is false at low PhysX setting (`PhysXLevel == 0`); confirm `bHidden == true` and `CollisionType == COLLIDE_NoCollision`, and confirm non-static actors failing the filter are absent from `Level.Actors`.
4. Confirm `WorldInfo.NavigationPointList` head matches the persistent level's first navigation point and walks cleanly through `nextNavigationPoint`.
