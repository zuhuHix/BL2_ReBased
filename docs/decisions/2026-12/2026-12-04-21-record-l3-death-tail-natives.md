## 2026-12-04: Record L3 death tail natives (IsCharmed, IsChampion, PlayTechDeath, ActivateEventRule, CheckInjured)

AI-assisted (Antigravity / Gemini 4 Neon). Analyst lane `ANALYST-L3-DEATH-TAIL-NATIVES` (docs only, clean room).
Record: [NATIVE_L3_DEATH_TAIL.md](../../verification/NATIVE_L3_DEATH_TAIL.md). Status: UNVERIFIED in the running game
(static Ghidra and cooked-package analysis only).

## Context

After `MountDeathNotify` landed on L3/L5 (`kill_enemy` / `loot_drop_on_kill`), Runner R hit the unbound native
`WillowPawn.IsCharmed()`, with four sibling unread death-chain natives remaining from `COMBAT_DEATH.md:99,108-111`:
`Pawn.IsChampion`, `WillowPawn.PlayTechDeath`, `WillowMind.ActivateEventRule`, and `WillowAIPawn.CheckInjured`.

## Decision

Record the clean-room analysis and `ParityMode::Off` implementer contracts in
[NATIVE_L3_DEATH_TAIL.md](../../verification/NATIVE_L3_DEATH_TAIL.md), with `ParityMode::Reference` unchanged and no
production code modified in this lane:

1. **`WillowPawn.IsCharmed()`:** non-virtual (`native final`); returns `CharmedParent != None` (zero overrides, pure
   read).
2. **`Pawn.IsChampion()`:** shared native entry point dispatching directly to `ITargetable.IsChampion()`
   (`NATIVE_TARGETABLE_RESOLVER.md` section 3: `false` on `Pawn`..`WillowPlayerPawn`; balance `DoesSpawnChampion()` on
   `WillowAIPawn`).
3. **`WillowPawn.PlayTechDeath(DamageType, HitInfo)`:** gates on `MyDeathDef != None`, `!bGibbed`,
   `ForceTechDeathIndex` vs `TechDeaths.Length` (calling `GetTechDeathIndexForDamageType`), and censorship/`bCensorGibs`
   (returns `false` on normal kills like L3/L5; active tech-death helper kept `NotRead` in Off).
4. **`WillowMind.ActivateEventRule(EventName)`:** calls `MyRuleEngine.ActivateEventRule` when `MyRuleEngine != None`
   (else `false`), then on `WillowMind` notifies `AIComponent` only when `AIComponent.AI` is bound and
   `AIComponent.AIDef != None` (exact no-op returning `false` when neither is populated; populated paths kept
   `NotRead`).
5. **`WillowAIPawn.CheckInjured(...)`:** first checks `IsDead()` (`bDeleteMe` or `bIsDead`) and returns immediately
   with zero side effects (covering the L3/L5 post-death call); on live pawns, walks `BodyClass` via
   `bInjuredUseParent`, checks `bCanBeInjured`, compares `GetHealth() / GetMaxHealth() < InjuredHealthPct`, and keeps
   live state transitions `NotRead` until the entry/exit helpers and injured special-move launcher are read.

## Verification and open items

- **Verified:** nothing in the running game; every rule stays `UNVERIFIED` until confirmed via bl-sdk (section 8 of the
  verification note). `WillowPawn.CharmedParent` and `WillowAIPawn.bInjured` are identified by layout fit,
  `UNVERIFIED (fitted)`.
- **No hub presentation stand-ins requested:** all five L3/L5 normal-kill paths hit exact C++ return/no-op gates, and
  active tech-death / rule-engine / live injured transitions stay typed `NotRead`.
- **No code changed**, so no runtime test or measured gate baseline moved.
- **Pre-review hygiene (#843):** rebased onto `origin/main` (`ef0b55b3e3`), stripped layout-position arguments,
  low-level implementation phrasing, and draft wording across `NATIVE_L3_DEATH_TAIL.md`, `NATIVE_INDEX.md`, and this
  decision, standardized fitted field labels (`identified by layout fit, UNVERIFIED (fitted)`), aligned `AIDef.NodeList`
  with cooked `GearboxFramework.upk`, and refreshed the `GATES.md` baseline note.
