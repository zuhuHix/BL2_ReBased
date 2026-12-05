# Native rules: `UObject::IsTemplate` and export `ObjectFlags` for `Actor.GetBoundingCylinder` (2026-12-05)

AI-assisted (Antigravity / Gemini 4 Neon), analyst lane `ANALYST-GET-BOUNDING-CYLINDER-TEMPLATE` (decision
`2026-12-05-22`), supplying clean-room evidence to unblock refusal **T** (`Actor.GetBoundingCylinder: whether the actor is
a template`) in `crates/ow-world/src/world/bounding_cylinder.rs` (which remains in place on `main` awaiting a follow-up
implementation lane) for vertical-slice links 3 and 5 (`kill_enemy` / `loot_drop_on_kill`).

**How it was read.** No `bl-sdk` session was granted and no live evidence was recorded for this pass. Native behaviour
was read from the installed `Borderlands2.exe` with Ghidra 12.1.4 in read-only mode under the machine run lock
(`tools/ghidra/run.ps1 -ReadOnly`, `tools/ue_lock.ps1`) and checked against structural oracles across the nine cooked
code packages and four cooked level/dynamic packages (`Sanctuary_P.upk`, `Sanctuary_Dynamic.upk`, `Glacial_Dynamic.upk`,
`SouthernShelf_Dynamic.upk`). Written in our own words as observable behaviour only: no decompiler listings, executable
addresses, struct byte offsets, vtable indices, or call skeletons are reproduced here. **Every rule here is UNVERIFIED
in the running game** until the live checks in section 6 confirm it.

**Clean room.** This lane writes documentation only and touches no runtime code. A fresh implementation lane implements
from this note alone (and must warn the maintainer on any edit to `crates/ow-package/`, a sensitive file under
`AGENTS.md`).

## Summary

| Piece | Native rule | Confidence | Status |
|---|---|---|---|
| `RF_ClassDefaultObject` bit | Bit 9 of 64-bit `ObjectFlags` (`1 << 9`, decimal `512`, `0x200`) | high | UNVERIFIED |
| `RF_ArchetypeObject` bit | Bit 10 of 64-bit `ObjectFlags` (`1 << 10`, decimal `1024`, `0x400`) | high | UNVERIFIED |
| Default `UObject::IsTemplate` mask | `RF_ClassDefaultObject \| RF_ArchetypeObject` (bits 9 and 10; decimal `1536`, `0x600`), passed by `Pawn.GetBoundingCylinder` | high | UNVERIFIED |
| `UObject::IsTemplate` predicate | True iff the requested 64-bit mask has all 64 bits set, or at least one object in the receiver and its `Outer` ancestor chain (up to `None`) has a non-zero intersection between its 64-bit `ObjectFlags` and the requested mask; false otherwise | high | UNVERIFIED |
| Package export `ObjectFlags` transfer | The 8 flag bytes in each package export table entry (`crates/ow-package/src/tables.rs`) are a little-endian 64-bit unsigned integer; `ULinkerLoad::CreateExport` preserves bits 9 and 10 directly into the constructed object's in-memory `ObjectFlags` without shifting or remapping | high | UNVERIFIED |
| Structural oracle across cooked UPKs | Bit 9 matches `Default__*` 3,339/3,339 across all 9 code packages (0 false positives/negatives across 102,676 exports); all 574 local archetype targets in `Engine.upk` and `WillowGame.upk` carry bit 9 or 10 on their `Outer` chain; all 6,319 `TheWorld.PersistentLevel.*` exports in `Sanctuary_P.upk` and all 10 placed `WillowAIPawn` exports in `Sanctuary_Dynamic.upk` have both bits clear, while all 19 `WillowAIPawn` archetypes in `Sanctuary_Dynamic.upk` have bit 10 set | high | UNVERIFIED |
| Hub rulings required | None | — | — |

## 1. Exact `ObjectFlags` bit positions and `UObject::IsTemplate`

- **Flag word.** Every `UObject` carries a 64-bit `ObjectFlags` bitmask. Two bits govern whether an object is a
  template:
  - **`RF_ClassDefaultObject`**: bit **9** (`1u64 << 9`, decimal `512`, `0x200`).
  - **`RF_ArchetypeObject`**: bit **10** (`1u64 << 10`, decimal `1024`, `0x400`).
  - **Combined default template mask**: `RF_ClassDefaultObject | RF_ArchetypeObject` (bits 9 and 10, decimal `1536`,
    `0x600`).
- **Predicate of `UObject::IsTemplate(TemplateTypes)`:**
  - Accepts a 64-bit flag mask `TemplateTypes` (defaulting to the combined mask `0x600`).
  - An object satisfies `IsTemplate(TemplateTypes)` if and only if either `TemplateTypes` has all 64 bits set (all-ones
    mask), or at least one object in the chain formed by the receiver and its successive `Outer` ancestors (terminating
    at `None`) has a non-zero bitwise intersection between its 64-bit `ObjectFlags` and `TemplateTypes`. Otherwise the
    predicate is `false`.
- **Call site in `Pawn.GetBoundingCylinder`:**
  - `Pawn.GetBoundingCylinder` calls `IsTemplate` with the combined mask `0x600` (`RF_ClassDefaultObject |
    RF_ArchetypeObject`) when `CylinderComponent != CollisionComponent` to decide whether to read `CylinderComponent`'s
    `CollisionRadius` and `CollisionHeight` directly (when template and non-`None`) or fall back to the actor default
    component-bounds walk.
  - `Actor.GetComponentsBoundingBox` itself does not call `IsTemplate`; the template distinction in
    `bounding_cylinder.rs` (`actor_default`) exists only to choose between reading a template component's `bAttached`
    flag versus the port's live attachment tracking (already documented in `NATIVE_GET_BOUNDING_CYLINDER.md`).

## 2. Export-table serialization and `ULinkerLoad::CreateExport` transfer

- **On-disk layout in cooked UPKs.** In each export table entry (right after the `archetype` reference and immediately
  before `size`, currently skipped by `r.skip(8)?` in `crates/ow-package/src/tables.rs`), the 8 flag bytes store the
  export's 64-bit `ObjectFlags` as a little-endian unsigned 64-bit integer (low 32 bits first, high 32 bits second).
- **Transfer at load time.** When `ULinkerLoad::CreateExport` constructs an exported object via
  `StaticConstructObject`, it masks the serialized 64-bit `ObjectFlags` from the export entry directly into the new
  object's in-memory `ObjectFlags`. Both bit 9 (`RF_ClassDefaultObject`, `0x200`) and bit 10 (`RF_ArchetypeObject`,
  `0x400`) are included in the preserved low-word load mask and pass through unmodified with no bit shift or remapping.

## 3. Structural oracle verification on cooked packages

Checked across all nine cooked code packages (`Core.upk`, `Engine.upk`, `GameFramework.upk`, `GearboxFramework.upk`,
`GFxUI.upk`, `IpDrv.upk`, `OnlineSubsystemSteamworks.upk`, `WillowGame.upk`, `AkAudio.upk`; 102,676 exports total) and
four cooked level/dynamic packages (`Sanctuary_P.upk`, `Sanctuary_Dynamic.upk`, `Glacial_Dynamic.upk`,
`SouthernShelf_Dynamic.upk`):

1. **`RF_ClassDefaultObject` (bit 9, `0x200`) vs `Default__*`:** across all nine code packages, bit 9 is set on every
   single `Default__*` export and on zero non-`Default__*` exports (**3,339 / 3,339 exact match**, zero false positives,
   zero false negatives):
   - `Core.upk`: 10/10; `Engine.upk`: 1,426/1,426; `GameFramework.upk`: 14/14; `GearboxFramework.upk`: 338/338;
     `GFxUI.upk`: 23/23; `IpDrv.upk`: 26/26; `OnlineSubsystemSteamworks.upk`: 6/6; `WillowGame.upk`: 1,476/1,476;
     `AkAudio.upk`: 20/20.
2. **Local `archetype` references vs outer-chain template check:** in `Engine.upk` (363 distinct local exports referenced
   as another export's `archetype`) and `WillowGame.upk` (211 distinct local exports referenced as an `archetype`),
   **574 / 574 (100%)** have bit 9 or bit 10 set on themselves or on an ancestor in their `Outer` chain (subobjects of
   `Default__*` inherit template status from their `Default__*` outer, matching the `Outer`-chain walk).
3. **Placed level instances vs archetypes in map/dynamic packages:**
   - `Sanctuary_P.upk` (14,268 exports): all **6,319** exports under `TheWorld.PersistentLevel.*` (placed level actors
     and their components, including `WillowMissionPickupSpawner` instances) have both bit 9 and bit 10 **clear**
     (0/6,319); 319 non-level asset/archetype exports carry bit 10.
   - `Sanctuary_Dynamic.upk` (17,200 exports, 29 `WillowAIPawn` exports): all **19** `WillowAIPawn` archetypes
     (`Pawn_VanOwen`, `Pawn_TannisNPC`, `Pawn_Zed`, `Pawn_Marcus`, `Pawn_RolandNPC`, etc.) have bit 10 **set** and bit 9
     **clear**; all **10** placed `TheWorld.PersistentLevel.WillowAIPawn_*` instances have both bit 9 and bit 10
     **clear**.
   - `Glacial_Dynamic.upk` (7 `WillowAIPawn` exports): 6 archetypes carry bit 10; `SouthernShelf_Dynamic.upk` (27
     `WillowAIPawn` exports): 25 archetypes carry bit 10.

## 4. `ParityMode::Off` contract (for implementers)

All reads remain strictly **load-free** and **write-free** inside `Actor.GetBoundingCylinder`:

1. **`ow-package` (`crates/ow-package/src/tables.rs`):** read the 8 export flag bytes as a little-endian `u64`
   (`object_flags: u64` on `ObjectEntry`; `0` for imports). Because `crates/ow-package/` is a sensitive file under
   `AGENTS.md`, the implementation lane must warn the maintainer, add a decision file for the parsing change, and keep
   `ctest`, `cargo test --workspace`, and `tools/verify_packages.py` green.
2. **`ow-object` (`crates/ow-object/src/heap.rs`) and `ow-store`:** carry the export's recorded `object_flags: Option<u64>`
   (or equivalent recorded flag bits for `RF_ClassDefaultObject` / `RF_ArchetypeObject`) on `Object` whenever an
   `Origin::Export` or `Origin::Resource` handle is created from a package export table entry, without adding any lazy
   load inside `template()`.
3. **`ow-world` (`crates/ow-world/src/world/bounding_cylinder.rs`, `template()`):** evaluate the `IsTemplate(0x600)`
   predicate read-only (with cycle protection) over the receiver and its `Outer` ancestor chain:
   - A class-default handle (`Origin::Default`) always satisfies the predicate (`RF_ClassDefaultObject` is inherently
     present), so any receiver that is itself a class default or has a class-default ancestor answers `true`.
   - A runtime-allocated handle (`Origin::Runtime`) carries neither template bit itself and therefore inherits template
     status solely from its `Outer` chain.
   - An export or resource handle (`Origin::Export` or `Origin::Resource`) whose export flags were recorded satisfies
     the predicate whenever bits 9 or 10 (`0x600`) are set on those flags, and otherwise defers to its `Outer` chain.
   - **Missing-flag refusal boundary:** When an export or resource handle on the chain has no recorded export flags
     (for example, a synthetic handle constructed without package export flags), template status is unknown for that
     node alone. Any confirmed template ancestor higher in the `Outer` chain still resolves the answer to `true`;
     however, if the chain terminates without any confirmed template match and at least one export or resource handle
     on the chain lacked recorded flags, `template()` must refuse with refusal **T** (`NotYet { NotRead }`) rather
     than assuming `false`.
   - The answer is `false` (live) only when the `Outer` chain terminates at `None` with no template match and no
     missing-flag export or resource handles.
4. **No `ParityMode::Reference` change:** `Actor.GetBoundingCylinder` remains Off-only; `ParityMode::Reference` is
   unchanged.
5. **No Hub rulings required:** every bit position and transfer rule is directly read from the executable and confirmed
   by structural oracles across cooked packages.

## 5. Synthetic test oracle checklist (for implementers)

Use synthetic fixtures only (`AGENTS.md` rule 9):

1. **`ow-package` export flags round-trip:** synthetic package with exports carrying `0`, `0x200`, `0x400`, `0x600`, and
   high-word bits decodes `ObjectEntry.object_flags` identically as little-endian `u64`; imports decode as `0`.
2. **Direct CDO / archetype / placed export:**
   - `Origin::Default` -> `template() == Ok(true)`.
   - `Origin::Export` with `object_flags = Some(0x200)` -> `Ok(true)`.
   - `Origin::Export` with `object_flags = Some(0x400)` -> `Ok(true)`.
   - `Origin::Export` with `object_flags = Some(0)` (and `outer = None` or live outer) -> `Ok(false)`.
   - `Origin::Export` with `object_flags = None` and no template ancestor -> refusal **T** (`NotYet { NotRead }`).
3. **Outer-chain inheritance:**
   - `Origin::Runtime` (or live `Origin::Export` with `flags = Some(0)`) whose `outer` is an `Origin::Export` with
     `flags = Some(0x400)` -> `Ok(true)`.
   - `Origin::Export` with `flags = None` whose `outer` is `Origin::Default` or `flags = Some(0x400)` -> `Ok(true)`
     (template ancestor wins over unknown child).
   - Multi-hop `Runtime -> Export(0) -> Export(0) -> None` -> `Ok(false)`.
4. **End-to-end `Pawn.GetBoundingCylinder`:**
   - Live placed `WillowAIPawn` (`Origin::Export`, `object_flags = Some(0)`) with `CylinderComponent !=
     CollisionComponent` takes the live `actor_default` path instead of returning refusal **T** (and does not take the
     template `CylinderComponent` shortcut).
   - Archetype `WillowAIPawn` (`Origin::Export`, `object_flags = Some(0x400)`) with `CylinderComponent !=
     CollisionComponent` and a resident `CylinderComponent` returns that component's `(CollisionRadius,
     CollisionHeight)`.

## 6. Live `bl-sdk` confirmation checklist (RTSE way)

No live session was run for this note. To promote the `GetBoundingCylinder` template rules from `UNVERIFIED` to verified
in a future `bl-sdk` session:

1. **Direct flags on CDO, archetype, placed, and spawned pawns:** Inspect `ObjectFlags` on a `Default__WillowAIPawn`
   CDO, a loaded `WillowAIPawn` archetype (e.g. from `Sanctuary_Dynamic.upk`), a placed `WillowAIPawn` under
   `TheWorld.PersistentLevel`, and a dynamically spawned `WillowAIPawn`, confirming bit 9 (`0x200`) on the CDO, bit 10
   (`0x400`) on the archetype, and both bits clear on the placed and spawned pawns.
2. **Outer-chain template inheritance (guards against a receiver-only implementation):** Inspect a subobject whose own
   bits 9 and 10 are clear while its `Outer` is a template (for example, a default subobject component owned by
   `Default__WillowAIPawn` or a component owned by a loaded `WillowAIPawn` archetype in `Sanctuary_Dynamic.upk`), and
   confirm `IsTemplate` (or `GetBoundingCylinder` template-path behaviour on a template-owned actor/subobject) treats it
   as a template through its `Outer` chain.
3. **End-to-end `GetBoundingCylinder`:** Call `GetBoundingCylinder` on a placed/spawned `WillowAIPawn` whose
   `CylinderComponent` differs from `CollisionComponent` versus an archetype `WillowAIPawn`, confirming the archetype
   uses `CylinderComponent` while the placed/spawned pawn uses the colliding components' bounding box.
4. **Scope limit (all-ones mask stays `UNVERIFIED`):** Because `GetBoundingCylinder` only queries the two-bit union
   `0x600`, passing items 1–3 above confirms the `0x600` outer-chain predicate only. Calling `IsTemplate(u64::MAX)` on a
   receiver whose own `ObjectFlags` or any ancestor's `ObjectFlags` is nonzero cannot distinguish the all-ones special
   case from ordinary mask intersection (which already returns `true`). Therefore, the all-ones (`u64::MAX`) mask
   special case remains **`UNVERIFIED`** unless a live check targets a receiver whose entire `Outer` chain has zero
   `ObjectFlags` and confirms that `u64::MAX` returns `true` while `0x600` returns `false`.
