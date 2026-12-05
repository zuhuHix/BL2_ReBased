## 2026-12-05: Record WillowAIPawn.AddHitLocation and TakeDamage post-kill tail

AI-assisted (Antigravity). Lane `ANALYST-ADD-HIT-LOCATION`, analyst only. Docs only: no code, no dependency, and no
bounds check changed.

- **Why:** Link 3 (`kill_enemy`, `hit:0:9999::Bullet`) cleared `TryFullBodyGib` cleanly and hit one remaining unbound
  native at the tail of `WillowAIPawn.TakeDamage`: `WillowGame.WillowAIPawn.AddHitLocation(vector)`. Reading
  `AddHitLocation` and auditing the rest of `WillowAIPawn.TakeDamage` (including `PlayHardFlinch`'s early-exit gates)
  unblocks the final tail of links 3 and 5 in one pass.
- **What:**
  - the new note `docs/verification/NATIVE_ADD_HIT_LOCATION.md`;
  - two new rows in `docs/verification/NATIVE_INDEX.md`;
  - a docs-only row in `docs/verification/GATES.md`.
- **Evidence:** local read-only headless Ghidra 12.1.4 readings of `AWillowAIPawn::execAddHitLocation`,
  `AWillowAIPawn::execGetHitLocationBody`, and `AWillowAIPawn::execPlayHardFlinch` in `Borderlands2.exe` under
  `tools/ue_lock.ps1`, cooked class/struct layouts (`WillowGame.WillowAIPawn`, `WillowGame.WillowAIPawn.DamageLocationData`,
  `WillowGame.BodyClassDefinition`) via `tools/ghidra/class_layout.py`, and read-only UnrealScript inspection of
  `WillowGame.upk` (`WillowAIPawn.TakeDamage`, `WillowAIPawn.DamageCanCauseHardFlinch`, `WillowAIPawn.ReplicatedEvent`,
  `WillowMind.PawnDied`) via `research/script_disasm.py`. Raw output stays under ignored `local/analysis/add_hit_loc/`.
- **Findings** (all **UNVERIFIED** in the running game):
  - **`WillowAIPawn.AddHitLocation(vector HitLocation)`:** walks `BodyClass` along `AnimationParentBody` unconditionally
    to the root `BodyClassDefinition` (without checking `bUseDamageLocationParent`, shared with `GetHitLocationBody`);
    requires a live world (`WorldInfo`), non-`None` root `BodyClassDefinition`, and `rootBody.bShowDamageLocations ==
    true`. When `WorldInfo.TimeSeconds - DamageLocationInfo.Time >= rootBody.DamageLocationTime`, writes
    `DamageLocationInfo.Location = HitLocation - Actor.Location`, sets `bNetDirty = true`, and updates
    `DamageLocationInfo.Time = WorldInfo.TimeSeconds`; otherwise no-op.
  - **`WillowAIPawn.TakeDamage` post-kill tail audit:** after `AddHitLocation`, `GetHitRegionForTakenDamage` and
    `CheckInjured` are already bound in `ow-combat`, `MyWillowMind.NotifyAttackedBy` is skipped on a lethal kill because
    `MyWillowMind` is already destroyed, and the only other reachable unbound native (if a damage type sets
    `bCauseHardFlinch`) is `WillowAIPawn.PlayHardFlinch`, whose early-exit gates (`BodyClass == None`,
    `Controller == None`, `MyWillowMind == None`, `MyWillowMind.SpecialMoveComponent == None`, or `IsDead()`) return
    immediately with zero writes on every lethal kill. Zero Hub rulings needed.
- **Verification:** docs only; `python tools/leak_gate.py --range origin/main..HEAD` and `git diff --check` pass cleanly
  (no code or tests changed). All rules stay **UNVERIFIED** in the running game until checked with `bl-sdk`.
