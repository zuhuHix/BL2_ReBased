## 2026-12-05: Inventory pickup take (`pickup_take.rs`) and HUD harness (`hud_harness.rs`) native gap analysis

AI-assisted (Antigravity).

**Context.** Lane `ANALYST-INVENTORY-PICKUP-TAKE-AND-HUD-HARNESS-GAPS` audited all 18 remaining literal `NotRead` stops
across `crates/ow-inventory/src/pickup_take.rs` (4 sites, plus the delegated `VEHICLE_POOL` check) and
`crates/ow-inventory/src/hud_harness.rs` (14 sites across headless HUD setup and the pickup-targeting line walk),
against `Borderlands2.exe` (Ghidra 12.1.4 read-only headless analysis under the machine lock) and all 9 installed
cooked script packages.

**Decision.** Record the own-words native behaviour and layer classifications in
[NATIVE_INVENTORY_PICKUP_TAKE_AND_HUD_HARNESS_GAPS.md](../../verification/NATIVE_INVENTORY_PICKUP_TAKE_AND_HUD_HARNESS_GAPS.md)
so a separate clean-room implementer lane can close every remaining `NotRead` in both files:

1. **`pickup_take.rs` (4 literal sites closed; `VEHICLE_POOL` already closed by `2026-12-05-44`):**
   - `AMMO_NOT_LOADED` and `BALANCE_NOT_LOADED`: verified zero lazy package loads in `UpdateAmmoCounts` and
     `IsDLCRequirementMet` -> reclassify to host residency (`NotPorted`).
   - `OTHER_INVENTORY`: complete 15-class `Engine.WillowInventory` census shows only 3 native bodies — base
     `Engine.WillowInventory` / `Engine.Weapon` return true unconditionally, while all 4 `WillowWeapon` classes and all
     9 `WillowItem` classes share the same `DefinitionData.BalanceDefinition.DlcItemSet` rule.
   - `DLC_ITEM_SET`: calls `DownloadableItemSetDefinition.CanUse(Other)` -> `DownloadableContentDefinition.CanConsume(Other)`
     -> `IsInstalled() && IsLicensed(Other)` through `WillowDownloadableContentManager`. Missing `PackageDef` or zero
     `LicenseMask` returns false purely from definition data; otherwise maps to a typed `LayerAbsent` boundary for the
     downloadable content entitlement manager.
2. **`hud_harness.rs` — HUD setup (7 literal sites closed):**
   - `SECOND_SET_UP`: inspected `PlayerController.ClientSetHUD`, `WillowPlayerController.ClientSetHUD`, and
     `WillowHUD.Destroyed` (no unread destroy behaviour; `HUD` adds no override and `WillowHUD.Destroyed` clears 3
     timers, closes 3 movie references that are None headlessly, and calls `Actor.Destroyed`).
   - `NO_GAME`, `HUD_CLASS`, `HUD_DEFINITION` (None and non-resident), and `BEGUN_PLAY`: settled from `ClientSetHUD`,
     `SwitchPlayerClass`, `WillowHUD.PostBeginPlay`, and `WillowHUD.CreateHUDMovie`; reclassify non-residency/class
     gaps to `NotPorted`, presentation/HUD-layer boundaries to `LayerAbsent` / `NotPorted`, and allow None `HUDDef`
     (matching `CreateHUDMovie` and targeting idle step 2) or harness precondition rather than `NotRead`.
3. **`hud_harness.rs` — line check (7 literal sites closed):**
   - `LINE_GEOMETRY`: level-BSP collision-geometry layer (`LayerAbsent`).
   - `LINE_UNLOADED` and uncertain stand-in component classes: zero lazy loads -> host residency/class-table boundary
     (`NotPorted`).
   - `LINE_MALFORMED`: exact IEEE 754 octree and axis-aligned slab behaviour read (NaN endpoints skip octree traversal;
     negative extents equal `abs(extent)`; NaN bounds do not cull and flow conservatively into collision; overflowing
     limits still allow finite axes to cull).
   - `LINE_ACTOR`: all 5 `WillowPawn` subclasses (`WillowPawn`, `WillowAIPawn`, `WillowAICranePawn`,
     `DeployableTurretActor`, `WillowPlayerPawn`) reject under flags 134357638; zero `WillowPickup` subclasses exist;
     `Volume` with `bPawnsOnly` calls `SourceActor`'s pawn-cast virtual which returns None for `WillowHUD` (so every
     `bPawnsOnly` volume is rejected); `Terrain.ShouldTrace` returns `(TraceFlags & 8192) != 0` on the resolved
     primitive `Owner` only; surviving blockers map to typed collision-octree / primitive-line-test / terrain
     `LayerAbsent` (and `NotPorted` for unloaded `Owner` chain links).

**Verification status.** Every binary-derived rule is **`UNVERIFIED` in the running game** until checked with a live
`bl-sdk` session. No runtime code was changed in this docs-only lane.
