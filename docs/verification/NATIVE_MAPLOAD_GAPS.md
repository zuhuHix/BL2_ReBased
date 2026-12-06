# Native analysis: map-load `NotRead` gaps (`game_info`, `player`, `bringup`, `mapload`)

AI-assisted (Antigravity).

**Status: UNVERIFIED in the running game.** Every behavioral rule below comes from clean-room native binary analysis of `Borderlands2.exe` (Ghidra 12.1.4 headless, raw artifacts kept under ignored `local/analysis/mapload_gaps/`), UnrealScript bytecode inspection (`research/script_disasm.py`), and cooked-UPK class censuses across the installed packages (`Engine.upk`, `WillowGame.upk`, and the seven other core packages). No live `bl-sdk` session was run in this lane.

This note is the follow-up gap closure for [NATIVE_MAP_LOAD.md](NATIVE_MAP_LOAD.md). It audits the 30 listed `NotRead` / `not_read` mentions (23 runtime sites) across:

1. `crates/ow-world/src/world/mapload/game_info.rs` (11 mentions; 8 runtime sites)
2. `crates/ow-world/src/world/mapload/player.rs` (9 mentions; 6 runtime sites)
3. `crates/ow-world/src/world/mapload/bringup.rs` (7 mentions; 6 runtime sites)
4. `crates/ow-world/src/world/mapload.rs` (3 mentions; 3 runtime sites)

No production code is edited in this lane.

---

## 0. `NotRead` disposition map (30 listed mentions, 23 runtime sites)

Doc-comment mentions (`game_info.rs` lines 9, 39, 102; `player.rs` line 29; `bringup.rs` line 77) and helper definitions (`game_info.rs` lines 104, 207–208; `player.rs` lines 118–119) update alongside the runtime sites below.

| # | File & line | Guard / pending item | Disposition | Summary of native rule (`UNVERIFIED`) |
|---|---|---|---|---|
| 1 | `game_info.rs:129` | Prefixed `DefaultGame` key (`+`, `-`, `.`, `!`) in game INI | **Closed** (§1.4) | Overlay config files execute `+` add-unique, `-` remove-single, `.` add-duplicate, and `!` remove-all; base config files treat prefix characters as literal key characters. |
| 2 | `game_info.rs:132` | Second `DefaultGame` in `[Engine.GameInfo]` | **Closed** (§1.4) | Last assignment wins in single-value config lookup: overlay plain lines overwrite in place, and base/duplicate inserts place newer entries ahead of earlier ones so lookup sees the newest entry first. |
| 3 | `game_info.rs:136` | Quoted `DefaultGame` value in game INI | **Closed** (§1.4) | When a trimmed value starts with `"`, the config parser unescapes characters up to the closing `"` (or end of line), decoding `\\`, `\"`, `\n`, and two-hex-digit `\XX` escapes. |
| 4 | `game_info.rs:256` | `NetMode != NM_Standalone` in `spawn_game_info` | **Closed** (§1.1) | Game-info setup skips ONLY when a network client connection or demo playback client connection is active (`NetMode == NM_Client`), or when `WorldInfo.Game` is already set. Standalone, dedicated server, and listen server all run it. |
| 5 | `game_info.rs:262` | `begun_play()` true in `spawn_game_info` | **Closed** (§1.1) | Game-info setup does not check `bBegunPlay`; map load invokes it before world begin-play, and calling it afterwards simply spawns the `GameInfo` actor with standard post-begin-play spawning. |
| 6 | `game_info.rs:267` | `WorldInfo.DefaultGameType` set | **Closed** (§1.1, §1.2) | When `GAME=` does not load a class and `WorldInfo.DefaultGameType` is non-None, the candidate game class takes `DefaultGameType` and `Engine.GameInfo.SetGameType` is invoked on that class's class default object (CDO). |
| 7 | `game_info.rs:276` | `GAME=` URL option present | **Closed** (§1.1, §1.2) | Parses `GAME=` from the `?`-joined options, resolves short aliases via `Engine.GameInfo` CDO `GameInfoClassAliases`, loads as a subclass of `Engine.GameInfo`; on failure logs a warning and falls through to `DefaultGameType` or INI; on success invokes `SetGameType` on the loaded class's CDO. |
| 8 | `game_info.rs:282` | Missing `[Engine.GameInfo] DefaultGame` & `WillowGame.ini` override | **Closed** (§1.1, §1.3) | Game INI merges `BaseGame.ini` then `DefaultGame.ini` (`BasedOn=` chain) with user `WillowGame.ini` overlaid on top (so `WillowGame.ini` overrides `DefaultGame.ini`). Uses `DefaultServerGame` on dedicated/listen servers (no client viewport, or `?Listen`), `DefaultGame` otherwise. If absent or unloadable, falls back to `Engine.GameInfo` and skips `SetGameType`. |
| 9 | `player.rs:140` | Local-player spawn on a network client | **Closed** (§2.1) | On a network client (`NM_Client`), loads `Engine.GameEngine.PendingLevelPlayerControllerClassName` (falling back to `Engine.PlayerController`), spawns at origin, assigns `LocalPlayer.Actor`, sets `NetPlayerIndex` from `Engine.GamePlayers` index (or `255` if absent), notifies the viewport client, and clears `bSentSplitJoin`. |
| 10 | `player.rs:143` | `GetUniqueNetId` unknown answer | **Closed** (§2.2) | `Engine.LocalPlayer.GetUniqueNetId` is pure UnrealScript: queries `GameEngine.OnlineSubsystem.PlayerInterface.GetUniquePlayerId(ControllerId, out Result)` when present, otherwise returns a zeroed `UniqueNetId`. Without an online subsystem, `Empty` is exact; a present online subsystem is `LayerAbsent("online subsystem")`. |
| 11 | `player.rs:148` | Non-default `remote_role` passed by caller | **Closed** (§2.1) | Local-player spawn unconditionally passes `ROLE_SimulatedProxy` (`1`) as `RemoteRole` to world play-actor spawn. |
| 12 | `player.rs:153` | `remote_role == None` ("which role the engine passes") | **Closed** (§2.1) | Local-player spawn unconditionally passes `ROLE_SimulatedProxy` (`1`); world play-actor spawn sets `Role = ROLE_Authority` (`3`) and `RemoteRole = ROLE_SimulatedProxy` (`1`). |
| 13 | `player.rs:156` | Local player that already has `Actor` set | **Closed** (§2.1) | Neither local-player spawn nor world play-actor spawn refuses an already-set `LocalPlayer.Actor`; `LocalPlayer.Actor` is unconditionally overwritten with the new controller (or `None` on failure). |
| 14 | `player.rs:198` | `Login` returned `None` with empty `ErrorMessage` | **Closed** (§2.3) | World play-actor spawn returns `None`, local-player spawn sets `LocalPlayer.Actor = None` and returns `false`, and map load skips error localization when the error string is empty and continues cleanly. |
| 15 | `bringup.rs:158` | `game_info()` outside map route when `WorldInfo.Game == None` | **Closed** (§1.1) | Same full game-info setup rule as items 4–8 (or, inside world begin-play itself, `WorldInfo.Game == None` simply skips `InitGame` and post-bringup `GameInfo` hooks without spawning a `GameInfo`). |
| 16 | `bringup.rs:271` | `bringup::pending()` list of 9 `NotYet::not_read` items | **Closed / Reclassified** (§3.4) | All 9 listed items are now identified: `WillowGame.WillowGameInfo.PreBeginPlay`'s `Hardcore` command-line check discards its result (no-op); the pre-bringup flag is an engine global, not a `GameInfo` field; `PhysicsVolume`, pending-kill flag, script execution-frame setup, `DefaultPhysicsVolume`, and the local-player spawn call site are closed; remaining engine-subsystem items (time-reset helper, Kismet `GameSequences`, level actor-list sort, component/volume/registration layers) reclassify from `NotRead` to `LayerAbsent`. |
| 17 | `bringup.rs:279` | `bLoadIfPhysXLevel0/1/2` filter in `init_actor` | **Closed** (§3.2) | Reads `Engine.PhysXLevel` (`0`, `1`, `2`). Keeps an actor if and only if the matching `bLoadIfPhysXLevel{0,1,2}` flag is set. If clear: non-static actors are destroyed; static actors are hidden (`SetHidden(true)`) and have collision disabled (`SetCollisionType(COLLIDE_NoCollision)`). |
| 18 | `bringup.rs:328` | Network client bring-up pass | **Closed** (§3.2) | During the level actor play-initialization pass on a network client, for actors not yet script-initialized: destroys dynamic deletable actors (neither `bStatic` nor `bNoDelete`); otherwise, when `bExchangedRoles` is clear, swaps `Role` and `RemoteRole` and sets `bExchangedRoles` to true. |
| 19 | `bringup.rs:387` | `map_route_pending()`: `WorldInfo.NavigationPointList` at load | **Partially Closed / Layer Guard** (§3.5) | Level navigation-list join prepends each level's `NavListStart..NavListEnd` (plus `CoverList` and `PylonList`) onto `WorldInfo.NavigationPointList` after running each point's level-added registration hook; dynamic additions append to the level's tail. Reading the untagged tail of `Engine.Level` from cooked packages stays a package-loader gap (`LayerAbsent` / loader follow-up; see §3.5). |
| 20 | `bringup.rs:410` | `skip_static()` (`RouteMode::SkipStatic`) | **Closed** (§3.1, §3.3) | Map load calls world begin-play with time reset enabled (`bResetTime = true`), and world begin-play runs both actor initialization and routing with `bSkipStatic = false` (`RouteMode::EveryActor`). When `bSkipStatic = true` is passed (for example during level streaming), both passes skip `bStatic` actors completely and actor routing skips the level navigation-list join and world-level navigation/path setup. |
| 21 | `mapload.rs:252` | `mapload::pending()`: "the begin-play pass" | **Reclassified** (§3.6) | Placeholder predating `bringup.rs`; behavior is read and implemented in `bringup::bring_up_for_play`. Keep as caller-boundary `LayerAbsent` (not run by `load_map` itself) or remove once wired. |
| 22 | `mapload.rs:256` | `mapload::pending()`: "the game info" | **Reclassified** (§3.6) | Placeholder predating `game_info.rs`; behavior is read and implemented in `game_info::spawn_game_info`. Reclassify from `NotRead` to caller-boundary `LayerAbsent`. |
| 23 | `mapload.rs:260` | `mapload::pending()`: "the local player's play actor" | **Reclassified** (§3.6) | Placeholder predating `player.rs`; behavior is read and implemented in `player::spawn_play_actor`. Reclassify from `NotRead` to caller-boundary `LayerAbsent`. |

---

## 1. World game-info setup and game INI resolution (`game_info.rs`)

### 1.1 Observable behavior of world game-info setup

**Class census (cooked packages, all 9 core UPKs):**
- `Engine.WorldInfo`: 1 class (no subclasses).
- `Engine.GameInfo`: 5 classes total across all cooked packages: `Engine.GameInfo`, `GameFramework.PlayerCollectorGame`, `GearboxFramework.GearboxGameInfo`, `WillowGame.WillowCoopGameInfo`, and `WillowGame.WillowGameInfo`.
- `SetGameType(string MapName, string Options, string Portal)`: defined **only** on `Engine.GameInfo`. Zero subclass overrides exist in the cooked packages. Its UnrealScript body simply returns `default.Class`.

**Observable native rules (world game-info setup, `UNVERIFIED` in game):**

- **Early no-op boundary:** Game-info setup performs no writes whenever `WorldInfo.Game` is already set, or whenever a network client connection (an active client network driver with a server connection, i.e., `NM_Client`) or a demo playback client connection is active. Standalone (`NM_Standalone`), dedicated server (`NM_DedicatedServer`), and listen server (`NM_ListenServer`) worlds all proceed. `WorldInfo.bBegunPlay` is **not** checked; map load always runs game-info setup before world begin-play, and calling it after play begins runs standard post-begin-play actor spawning.
- **Class selection precedence:** Joining the URL's option entries with leading `?` separators and parsing `GAME=` case-insensitively, the engine resolves the candidate game class in strict priority order:
  - **Priority 1 (`GAME=` URL option):** When `GAME=` is non-empty, the engine first maps short aliases through `Engine.GameInfo`'s class default object (`GameInfoClassAliases`: a case-insensitive match on `ShortName` yields `GameClassName`, otherwise the raw string is kept) and loads the class as a subclass of `Engine.GameInfo`. If loading fails, it logs a warning and falls through to Priority 2.
  - **Priority 2 (`WorldInfo.DefaultGameType`):** When Priority 1 did not yield a class and `WorldInfo.DefaultGameType` is non-`None`, the candidate game class takes `WorldInfo.DefaultGameType`.
  - **Priority 3 (Game INI fallback):** When neither Priority 1 nor Priority 2 produced a class, the engine loads the class named by `game-ini:Engine.GameInfo.DefaultGame` (when the engine has a client viewport and the URL lacks `?Listen`) or `game-ini:Engine.GameInfo.DefaultServerGame` (on dedicated servers or `?Listen` listen servers). If that INI key is absent, empty, or fails to load, the engine falls back directly to `Engine.GameInfo` and **skips `SetGameType`**.
- **`SetGameType` hook and spawn:** Whenever the candidate game class came from Priority 1, Priority 2, or a successful Priority 3 INI load, the engine invokes `SetGameType(MapName, Options, Portal)` on **the candidate game class's class default object (CDO)** (replacing the candidate class with the returned class). It then spawns an instance of that class into the persistent level and stores it in `WorldInfo.Game` (logging and leaving `WorldInfo.Game` unset if spawning returns `None`), without setting any extra flag on the spawned `GameInfo`.

### 1.2 Receiver of `SetGameType` (closes `game_info.rs:267` and `:276`)

The receiver of `SetGameType(MapName, Options, Portal)` is **always the class default object (CDO) of the candidate game class selected by Priorities 1–3** — never `WorldInfo`, never an already-spawned instance, and never fixed to `Engine.GameInfo`'s CDO when a subclass was chosen.

- If `GAME=` loaded `WillowGame.WillowCoopGameInfo`, the receiver is `WillowCoopGameInfo`'s CDO.
- If `GAME=` was absent (or failed to load) and `WorldInfo.DefaultGameType` is `WillowGame.WillowGameInfo`, the receiver is `WillowGameInfo`'s CDO.
- If both were absent and `DefaultGame` loaded `WillowGame.WillowCoopGameInfo`, the receiver is `WillowCoopGameInfo`'s CDO.
- Only when Priority 3's INI lookup fails and falls back to `Engine.GameInfo` is `SetGameType` skipped entirely.

### 1.3 Game INI hierarchy (`WillowGame.ini` vs `DefaultGame.ini`, closes `game_info.rs:282`)

Behavioral contract for merged game INI (`game-ini:`) resolution (`UNVERIFIED` in game):

- **Inputs:** `BaseGame.ini` (referenced via `[Configuration] BasedOn=`), `DefaultGame.ini` (overridable via `DEFGAMEINI=`), and user `WillowGame.ini` (overridable via `GAMEINI=`).
- **Observable results:**
  - `DefaultGame.ini` overlays `BaseGame.ini`, and user `WillowGame.ini` overlays that merged hierarchy (or is read directly when already generated and up to date with defaults), so **`WillowGame.ini` overrides `DefaultGame.ini`** whenever present and active.
  - When `[Engine.GameInfo] DefaultGame` (or `DefaultServerGame` on servers) is absent or empty across the merged game INI, Priority 3 falls back to `Engine.GameInfo` without error (skipping `SetGameType`).
- **Side effects and observable ordering constraints:** layering applies in strict precedence order `BaseGame.ini` -> `DefaultGame.ini` -> `WillowGame.ini`.

### 1.4 INI parsing semantics: quotes, prefixes, and duplicates (closes `game_info.rs:129, 132, 136`)

The engine's config-file loader has two distinct parsing modes (`UNVERIFIED` in game):

- **Common rules (both base-file reading and overlay combining):**
  - Splits lines on `\r` and `\n`, joining continuation lines that end with `\\` (replacing the trailing `\\` and line-break whitespace with spaces).
  - Recognizes `[Section]` headers when a line begins with `[` and ends with `]` (matched case-insensitively).
  - Skips lines before any section header, blank lines, lines starting with `;`, and lines without `=`.
  - Splits each entry at the first `=`. Strips leading and trailing spaces (`' '`) and tabs (`'\t'`) from both key and value.
  - **Quoted values:** If the trimmed value begins with `"`, the parser scans from the character after the opening `"` until the next unescaped `"` or end of line, decoding four escape sequences:
    - `\\` decodes to `\`
    - `\"` decodes to `"`
    - `\n` decodes to a newline
    - `\XX` (any other backslash followed by two characters) decodes to a single character whose code point is parsed from the two hex digits (non-hex digits contribute `0`).
    - Anything after the closing `"` on the same line is ignored. A value that does *not* start with `"` (even if it contains or ends with `"`) is taken literally after trimming spaces/tabs.

- **Overlay mode (used when layering `DefaultGame.ini` over `BaseGame.ini`):**
  - After trimming leading spaces/tabs from the key (and before trimming trailing spaces/tabs), checks the first character for one of four array/map prefix operators:
    - `+Key=Value`: **add unique** — inserts `(Key, Value)` only if an identical `(Key, Value)` entry does not already exist in the section.
    - `-Key=Value`: **remove single** — removes one matching `(Key, Value)` entry from the section.
    - `.Key=Value`: **add duplicate** — unconditionally inserts another `(Key, Value)` entry, even if the key or pair already exists.
    - `!Key=...`: **remove all** — deletes every entry for `Key` in the section (value is ignored).
    - **Plain `Key=Value` (no prefix):** Looks up `Key` in the section; if an entry already exists, **overwrites its value in place**; otherwise inserts `(Key, Value)`.

- **Base-file mode (used when reading `BaseGame.ini` and user `WillowGame.ini`):**
  - Does **not** strip `+`, `-`, `.`, or `!` from keys; those characters remain part of the key name.
  - Every `Key=Value` line unconditionally inserts `(Key, Value)` into the section's multimap.

- **Duplicate-key resolution for single-value lookup (used for `DefaultGame`):**
  - Config-key class name resolution recognizes five case-insensitive config prefixes (`engine-ini:`, `game-ini:`, `input-ini:`, `editor-ini:`, `ui-ini:`), splits the suffix after `:` at the **last `.`** into `(Section, Key)` (so `game-ini:Engine.GameInfo.DefaultGame` queries section `Engine.GameInfo`, key `DefaultGame`), performs single-value lookup on the merged game INI, and if missing returns failure cleanly so game-info setup falls back to `Engine.GameInfo`. When found, class name resolution also strips optional UE3 single-quoted class syntax (`Class'Pkg.Name'` becomes `Pkg.Name`) before loading.
  - Each section stores entries in a hash multimap whose insertion **prepends** each new element to the front of its bucket chain (and whose post-parse rehash walks elements in ascending insertion order, likewise prepending later entries ahead of earlier ones).
  - Single-value lookup walks the bucket chain from the head and returns the first match.
  - Consequently, **last assignment wins** in all cases:
    - Two plain `DefaultGame=` lines in an overlay file (`DefaultGame.ini`): the second overwrites the first in place, so the **last wins**.
    - Two `DefaultGame=` lines in a base file (`WillowGame.ini` or `BaseGame.ini`), or `.DefaultGame=` in an overlay file: the later entry sits ahead of the earlier one in the bucket chain, so the **last wins**.
    - `+DefaultGame=X` when `(DefaultGame, X)` is absent: prepends `X` so `X` wins; when `(DefaultGame, X)` is already present: no-op.
    - `-DefaultGame=X`: removes one matching `(DefaultGame, X)` pair, exposing any earlier value beneath it.
    - `!DefaultGame=`: clears all entries for `DefaultGame` until a subsequent line defines one.

---

## 2. Local-player and world play-actor spawn (`player.rs`)

### 2.1 Network client branch, `RemoteRole`, and existing `Actor` (closes `player.rs:140, 148, 153, 156`)

**Class census (cooked packages, all 9 core UPKs):**
- `Engine.LocalPlayer`: 1 class (no subclasses).
- `Engine.PlayerController`: subclassed through `WillowGame.WillowPlayerController` (and split-screen/debug subclasses).

**Behavioral contract (local-player spawn and world play-actor spawn, `UNVERIFIED` in game):**

- **Inputs:** receiver `LocalPlayer` (which may already have `LocalPlayer.Actor` set), world `NetMode`, travel URL, `Engine.GamePlayers`, and (on `NM_Client`) `Engine.GameEngine.PendingLevelPlayerControllerClassName`.
- **Observable results:**
  - **Existing `LocalPlayer.Actor` (closes `player.rs:156`):** neither local-player spawn nor world play-actor spawn guards against an already-set `LocalPlayer.Actor`; both branches unconditionally overwrite `LocalPlayer.Actor` with the newly spawned controller (or `None` if server `Login` fails).
  - **Server / standalone (`NM_Standalone`, `NM_DedicatedServer`, `NM_ListenServer`; closes `player.rs:148, 153`):**
    - Queries `Engine.LocalPlayer.GetUniqueNetId()` (§2.2) and passes **`RemoteRole = ROLE_SimulatedProxy` (`1`)** unconditionally to world play-actor spawn along with the URL, `LocalPlayer`, unique net ID, output error string, and net player index.
    - When `GameInfo.Login` returns a non-`None` `PlayerController`, sets `Role = ROLE_Authority` (`3`) and `RemoteRole = ROLE_SimulatedProxy` (`1`), binds the controller to the `LocalPlayer` via `SetPlayer`, stores it in `LocalPlayer.Actor`, and returns `true` (or `false` with `LocalPlayer.Actor = None` on failure).
  - **Network client (`NM_Client`; closes `player.rs:140`):**
    - Does **not** call `GameInfo.Login`. When the engine instance is an `Engine.GameEngine`, loads `PendingLevelPlayerControllerClassName` (`StrProperty` on `Engine.GameEngine`) as a subclass of `Engine.PlayerController`, falling back to `Engine.PlayerController` when empty or unloadable.
    - Spawns the controller directly at zero location and zero rotation, stores the `Engine.PlayerController` in `LocalPlayer.Actor`, sets `NetPlayerIndex` to the `LocalPlayer`'s index in `Engine.GamePlayers` (or `255` if absent), binds via `SetPlayer`, notifies the viewport client, clears `LocalPlayer.bSentSplitJoin`, and returns whether `LocalPlayer.Actor` is non-`None`.
- **Side effects and observable ordering constraints:** `GetUniqueNetId()` runs before `GameInfo.Login` on server/standalone worlds; on `NM_Client`, controller spawning and `LocalPlayer.Actor` assignment precede `SetPlayer` binding, viewport notification, and clearing `bSentSplitJoin`.

### 2.2 `Engine.LocalPlayer.GetUniqueNetId` (closes `player.rs:143`)

Disassembled directly from `Engine.upk` (`research/script_disasm.py`, `UNVERIFIED` in game):

- `Engine.LocalPlayer.GetUniqueNetId()` is pure UnrealScript (not native).
- Casts `Outer` to `Engine.GameEngine`.
- If the cast succeeds and `GameEngine.OnlineSubsystem` is non-None and `OnlineSubsystem.PlayerInterface` is non-None, calls `PlayerInterface.GetUniquePlayerId(ControllerId, out Result)` and returns `Result`.
- Otherwise returns a zeroed `UniqueNetId` struct (`Empty`).
- **Disposition:** When no online subsystem is present (all offline/headless runs), `NetIdAnswer::Empty` is the exact game answer — not a `NotRead`. If a caller explicitly models an active `OnlineSubsystem`, that is `LayerAbsent("online subsystem")`, not `NotRead`.

### 2.3 `Login` returning `None` with empty `ErrorMessage` (closes `player.rs:198`)

Traced across world play-actor spawn, local-player spawn, and map load (`UNVERIFIED` in game): when `GameInfo.Login` returns `None`, world play-actor spawn logs the failure and returns `None` regardless of whether the error string is empty; local-player spawn clears `LocalPlayer.Actor` to `None` and returns `false`; and map load skips error localization whenever the error string is empty, logs the failure, and continues its `GamePlayers` loop cleanly. Accordingly, `player.rs:198` should return the same login-failed outcome with an empty error string rather than refusing with `NotRead`.

---

## 3. World begin-play, actor play-initialization, and actor routing (`bringup.rs`, `mapload.rs`)

### 3.1 Exact call arguments during map load and world begin-play (closes `bringup.rs:410`)

Observed directly from the map-load and world begin-play call sites (`UNVERIFIED` in game):

- Map load calls world begin-play with the URL and time reset enabled (`bResetTime = true`).
- Inside world begin-play, when `WorldInfo.bBegunPlay` is false, both the level actor play-initialization pass and the level actor initialization routing pass are called with **`bSkipStatic = false`** (`RouteMode::EveryActor`).
- When a caller (such as level streaming) passes `bSkipStatic = true` (`RouteMode::SkipStatic`):
  - Actor play-initialization skips every actor with `bStatic` true.
  - Actor initialization routing skips the upfront level navigation-list join and world navigation/cover/pylon setup block AND skips every actor with `bStatic` true in both Pass 1 and Pass 2 (so static actors do not receive `PreBeginPlay`, `PostBeginPlay`, `SetInitialState`, component begin-play, or `bScriptInitialized = true` during that call).

### 3.2 Level actor play-initialization: network client pass, PhysX filter, and actor init (closes `bringup.rs:279, 328`)

Across non-null entries in `Level.Actors` (in index order, skipping `bStatic` actors completely whenever `bSkipStatic` is true), the level actor play-initialization pass enforces three ordered per-actor rules (`UNVERIFIED` in game):

- **Network client pass (closes `bringup.rs:328`):** On `NM_Client` for any actor with `bScriptInitialized` clear, destroys actors that are neither `bStatic` nor `bNoDelete` (actor destruction with network-force false and level-modify true); otherwise, if `bExchangedRoles` is clear, swaps `Role` and `RemoteRole` and sets `bExchangedRoles` to true.
- **PhysX level filter (closes `bringup.rs:279`):** Reads `Engine.PhysXLevel` (`0` = low, `1` = medium, `2` = high). An actor passes only when the flag corresponding to that level (`bLoadIfPhysXLevel0`, `bLoadIfPhysXLevel1`, or `bLoadIfPhysXLevel2`) is set. When an actor fails the filter (or `PhysXLevel` is outside `0..=2`), non-static actors are destroyed while `bStatic` actors are hidden (`SetHidden(true)`) and have collision disabled (`SetCollisionType(COLLIDE_NoCollision)`, value `1`).
- **Core actor initialization:** For surviving actors with both `bDeleteMe` and the pending-kill object flag clear, initializes `LastRenderTime` to the largest-magnitude negative finite IEEE-754 single-precision float (`-f32::MAX` / `f32::MIN`), assigns `PhysicsVolume` to the world's default physics volume, empties `Touching`, and initializes the actor's script execution state frame whenever `bScriptInitialized` is clear or the actor has no script state frame.

### 3.3 Level actor initialization routing details

Confirmed from the actor initialization routing pass (`UNVERIFIED` in game): when `bSkipStatic` is false, the engine first joins the level's navigation list onto `WorldInfo` and runs world navigation/path setup before two sequential passes over non-null actors in `Level.Actors` (skipping `bStatic` actors in both passes when `bSkipStatic` is true). An actor routes begin-play events when `bStatic` is false or `bRouteBeginPlayEvenIfStatic` is true. Pass 1 runs actor `PreBeginPlay` on routing actors with `bScriptInitialized` clear (firing script `PreBeginPlay`, running post-pre setup, and adjusting `TickGroup` for `PHYS_RigidBody` actors) and collects non-blocking physics volumes into a temporary list. Pass 2 assigns physics volumes to uninitialized actors, invokes component begin-play on attached components of routing actors, and—for uninitialized actors—either runs actor `PostBeginPlay` (firing script `PostBeginPlay`, then `SetInitialState` when `bDeleteMe` is clear, then `FindBase` when `Base` is `None`, `bCollideWorld` and `bShouldBaseAtStartup` are true, and `Physics` is `PHYS_None` or `PHYS_Rotating`) plus `Engine.Pawn` / `Engine.SkeletalMeshActor` subsystem registration on routing actors, or simply marks `bScriptInitialized` true on non-routing static actors.

### 3.4 Resolution of all 9 listed items in `bringup::pending()` (closes `bringup.rs:271`)

| # | Existing `bringup::pending()` text | Native identity (`UNVERIFIED`) | New disposition |
|---|---|---|---|
| 1 | Flag set on the new `GameInfo` before bring-up | Map load sets an engine-global map-load flag right before game-info setup, **not** a property on `WorldInfo.Game`. Nothing mutates `GameInfo` between game-info setup and world begin-play. | **Closed (no-op on `GameInfo`)** — remove from `pending()`. |
| 2 | Time reset's two engine calls | First call lazily initializes a singleton engine timing/physics helper; second resets its state to `0`. Zero UnrealScript property writes. | **Reclassify to `LayerAbsent`** ("engine timing helper"). |
| 3 | Bring-up's URL options and setup calls | Copies URL parts into the world's internal URL state (unless `?load`), clears two world strings and streaming-level bookkeeping fields, and initializes rendering/physics/nav subsystems. No UnrealScript events or gameplay fields. | **Reclassify to `LayerAbsent`** ("world subsystem setup"). |
| 4 | Flagged engine object and second engine object of `BeginPlay` | First obtains or spawns the world's default physics volume (`Engine.DefaultPhysicsVolume`, setting `Priority = -1000000` and `bNoDelete = true`); second obtains the persistent level's first Kismet game sequence (`PersistentLevel.GameSequences[0]`) and starts its begin-play. | **First: Closed** (implement `DefaultPhysicsVolume` creation or `LayerAbsent("physics volume")` if unmodeled); **Second: Reclassify to `LayerAbsent`** ("Kismet sequence"). |
| 5 | `init_actor`: `PhysicsVolume`, unnamed object flag, script-execution virtual | `PhysicsVolume` is set to the world's default physics volume; the unnamed object flag is the pending-kill object flag; the hook initializes the actor's script execution state frame. | **Closed** — implement `PhysicsVolume` + pending-kill check (or mark `DefaultPhysicsVolume` as `LayerAbsent` if not spawned). |
| 6 | Per-level engine call after `BeginPlay` | Level actor-list sort: keeps slot 0 (`WorldInfo`) and slot 1 (`DefaultBrush`), partitions remaining non-`bDeleteMe` actors into static non-replicated, static replicated, and dynamic ranges, and rebuilds the tickable-actors cache. | **Reclassify to `LayerAbsent`** ("level actor-list sort / tick cache"). |
| 7 | Routing engine calls without script events (physics volumes, component begin play, pre extra virtual, `Pawn`/`SkeletalMeshActor` registration) | Engine subsystem bookkeeping (physics-volume assignment, attached component begin-play, `Engine.Actor.PreBeginPlay` physics/tick-group hook, world `Engine.Pawn` and `Engine.SkeletalMeshActor` registration). | **Reclassify to `LayerAbsent`** ("collision/component/registration subsystems"). |
| 8 | `WillowGameInfo`'s `PreBeginPlay` override call with text `Hardcore` | `WillowGame.WillowGameInfo.PreBeginPlay` calls its parent `PreBeginPlay`, then checks the command line for the `Hardcore` parameter and **discards the return value**. Exact no-op. | **Closed (exact no-op)** — remove from `pending()`. |
| 9 | Where map load calls `SpawnPlayActor` and where `GamePlayers` is filled | Map load iterates `Engine.GamePlayers` immediately after world begin-play and an async-loading flush, spawning each local player's play actor; `Engine.GamePlayers` is populated during game engine startup and viewport-client initialization. | **Closed** — remove from `pending()` (handled by `player::spawn_play_actor`). |

### 3.5 `map_route_pending()`: `WorldInfo.NavigationPointList` and cooked `Engine.Level` tail order (item 19, `bringup.rs:387`)

- **Runtime join:** Level navigation-list join walks the level's `NavListStart` along `nextNavigationPoint`, running each point's level-added registration hook, then prepends `NavListStart..NavListEnd` onto `WorldInfo.NavigationPointList` (setting `NavListEnd.nextNavigationPoint = WorldInfo.NavigationPointList` and `WorldInfo.NavigationPointList = NavListStart`). It performs the analogous head-prepend for `CoverListStart..CoverListEnd` and `PylonListStart..PylonListEnd` when present.
- **Dynamic additions:** Dynamically spawned navigation points append to the level's tail (and trigger the level navigation-list join if the level's nav list was previously empty while running).
- **Cooked `Engine.Level` binary tail order (package version 832 / licensee 46, `UNVERIFIED` in game):** After the level base's tagged properties, `Actors` array, and URL fields, cooked `Engine.Level` deserialization reads in exact sequence:
  1. `Model` (object reference), `ModelComponents` (object-reference array), and `GameSequences` (object-reference array).
  2. When loading a cooked archive (not a reference-collector pass): texture-instance maps (`TextureToInstancesMap`, `DynamicTextureInstances`), a length-prefixed legacy block that is skipped on load, cached PhysX BSP / static-mesh / per-triangle / convex-BSP data blocks and their version integers, and `ForceStreamTextures`.
  3. **The six navigation/cover/pylon object references in exact order:** `NavListStart`, `NavListEnd`, `CoverListStart`, `CoverListEnd`, `PylonListStart`, `PylonListEnd`.
  4. Trailing cross-level references (`CrossLevelActors`, cross-level cover GUIDs), precomputed visibility / light-volume / volume-distance-field blocks, and two trailing Gearbox licensee-version object references.
- **Remaining boundary:** Decoding the binary physics/texture-map prefix in step 2 inside `ow-package` / `ow-world` to reach the six object references in step 3 is a package-deserialization follow-up (`LayerAbsent`, not an unread runtime behavior of the navigation-list join). Once the loader exposes `NavListStart..PylonListEnd`, `bringup.rs` can run the exact prepend join above; until then, keep a single `LayerAbsent` ("Engine.Level binary tail / nav-list loader") entry in `map_route_pending()`.

### 3.6 `mapload.rs` pending list (items 21–23, `mapload.rs:252, 256, 260`)

The three `NotYet::not_read` items in `mapload::pending()` ("the begin-play pass", "the game info", "the local player's play actor") were placeholders written before `bringup.rs`, `game_info.rs`, and `player.rs` existed. All three stages are now read and implemented in their dedicated modules. Reclassify those three entries in `mapload::pending()` from `NotRead` to caller-delegated `LayerAbsent` (stating that `load_map` itself loads the package and leaves those stages to `spawn_game_info`, `bring_up_for_play`, and `spawn_play_actor`), or omit them where a higher-level orchestrator runs all four stages together.

---

## 4. Implementer checklists (for the follow-up implementation lane)

Every mutating entry point (`spawn_game_info`, `spawn_play_actor`, `bring_up_for_play`, `bring_up_map_for_play`) must preserve write-free preflight before its first mutation (including lazy class/code loads tracked by `WriteMark`) and mark any subsequent failure after any committed write with `after_partial_writes`.

### 4.1 `crates/ow-world/src/world/mapload/game_info.rs`
1. **INI parser (`default_game_from_ini` + overlay support):**
   - Support quoted values (`"`...`"` with `\\`, `\"`, `\n`, `\XX` unescaping).
   - Support duplicate `DefaultGame` keys with **last-wins** semantics.
   - Support overlay prefix operators (`+`, `-`, `.`, `!`) for `DefaultGame.ini` (overlay mode) while keeping literal keys for base-file mode (and allow passing merged `BaseGame.ini`, `DefaultGame.ini`, and `WillowGame.ini` text or layering them in order).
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
5. Line 198: Handle `Login` returning `None` with empty `ErrorMessage` cleanly as a login-failed outcome with an empty error string rather than `NotRead`.

### 4.3 `crates/ow-world/src/world/mapload/bringup.rs` and `mapload.rs`
1. `bringup.rs:158`: Either route through the full `spawn_game_info` or allow `WorldInfo.Game == None` inside `bring_up_for_play` (skipping `InitGame` and post-bringup `GameInfo` hooks, matching native world begin-play).
2. `bringup.rs:279`: Read `Engine.PhysXLevel` (defaulting to the configured engine level `0`/`1`/`2`), check the matching `bLoadIfPhysXLevel0`/`1`/`2` flag, destroy failing non-static actors, and set `Hidden` + `COLLIDE_NoCollision` on failing static actors.
3. `bringup.rs:328`: Implement the `NM_Client` actor-init pass (destroy actors that are neither `bStatic` nor `bNoDelete`; otherwise swap `Role` and `RemoteRole` and set `bExchangedRoles` to true when `bExchangedRoles` is clear).
4. `bringup.rs:410`: Implement `RouteMode::SkipStatic` (skip `bStatic` actors in both `init_actor` and `route`, and skip nav-list join). Document `RouteMode::EveryActor` + `bResetTime = true` as map load's call arguments.
5. `bringup.rs:271`, `bringup.rs:387`, `mapload.rs:252/256/260`: Remove closed items (`Hardcore`, pre-bringup flag, local-player spawn call site) and reclassify remaining engine-subsystem / loader items from `NotRead` to `LayerAbsent`.

---

## 5. Synthetic test vectors

All vectors use invented names and synthetic packages (`AGENTS.md` rule 9).

1. **INI parsing (`game_info.rs`):**
   - Quoted value `"TestPkg.TestGame"` yields `Some("TestPkg.TestGame")`; escaped `"TestPkg.\\\"A\\n\\41"` yields `Some("TestPkg.\"A\nA")`.
   - Duplicate plain `DefaultGame=Pkg.First` then `DefaultGame=Pkg.Second` yields `Some("Pkg.Second")` (last wins).
   - Overlay `!DefaultGame=` after `DefaultGame=Pkg.First` yields `None`; `-DefaultGame=Pkg.Second` after `.DefaultGame=Pkg.First` and `.DefaultGame=Pkg.Second` yields `Some("Pkg.First")`.
2. **Game-info selection precedence (`game_info.rs`):**
   - `NetMode == NM_Client`: returns no-op without spawning `WorldInfo.Game`.
   - `NetMode == NM_ListenServer` with `?Listen`: selects `DefaultServerGame` instead of `DefaultGame`.
   - `GAME=shortalias` matching `GameInfoClassAliases`: resolves alias, loads class, calls `SetGameType` on loaded class's CDO.
   - `GAME=Missing.Class` with `WorldInfo.DefaultGameType = Pkg.MapGame`: falls through to `Pkg.MapGame`, calls `SetGameType` on `Pkg.MapGame`'s CDO.
   - `DefaultGameType == None`, `GAME=` absent, `DefaultGame` missing: spawns `Engine.GameInfo` and does **not** invoke `SetGameType`.
3. **Play-actor spawn (`player.rs`):**
   - Standalone: passes `RemoteRole = ROLE_SimulatedProxy`, sets `Role = ROLE_Authority`, overwrites an already-populated `LocalPlayer.Actor`.
   - `Login` returns `None` with empty `Error`: clears `LocalPlayer.Actor` to `None` and returns a login-failed outcome with empty error string (not `NotRead`).
   - `NM_Client`: spawns `PendingLevelPlayerControllerClassName` (or `Engine.PlayerController` fallback) without calling `Login`, sets `NetPlayerIndex` from `GamePlayers` position (or `255`).
4. **Bring-up (`bringup.rs`):**
   - `PhysXLevel == 0` with `bLoadIfPhysXLevel0 == false`: non-static actor is destroyed; static actor becomes hidden with `COLLIDE_NoCollision`.
   - `NM_Client` with `bScriptInitialized` clear: dynamic deletable actor (neither `bStatic` nor `bNoDelete`) destroyed; `bNoDelete` actor swaps `Role` and `RemoteRole` and sets `bExchangedRoles` to true.
   - `RouteMode::SkipStatic`: `bStatic` actor with `bRouteBeginPlayEvenIfStatic == true` is skipped in both init and routing passes.

---

## 6. `bl-sdk` live-check plan (to promote rules from `UNVERIFIED`)

1. Launch Sanctuary standalone (`NM_Standalone`); inspect `WorldInfo.Game` class, `WorldInfo.bBegunPlay`, `LocalPlayer.Actor.Role` (`3`), `LocalPlayer.Actor.RemoteRole` (`1`), and `Engine.PhysXLevel`.
2. Hook `Engine.GameInfo.SetGameType` during a map travel with `?GAME=` set and with `DefaultGameType` set; confirm the receiver object is the candidate class's CDO and that `WillowGame.ini` overrides `DefaultGame.ini`.
3. Inspect a static actor in Sanctuary whose `bLoadIfPhysXLevel0` is false at low PhysX setting (`PhysXLevel == 0`); confirm `bHidden == true` and `CollisionType == COLLIDE_NoCollision`, and confirm non-static actors failing the filter are absent from `Level.Actors`.
4. Confirm `WorldInfo.NavigationPointList` head matches the persistent level's first navigation point and walks cleanly through `nextNavigationPoint`.
