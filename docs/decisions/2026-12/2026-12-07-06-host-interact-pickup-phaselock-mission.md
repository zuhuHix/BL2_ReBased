## 2026-12-07: Host interaction facade for aimed pickups, Phaselock, and missions (H-INTERACT)

AI-assisted (Antigravity / Gemini 4 Neon).

### Context

The Phase 4 headless vertical slice (`--slice-gate`, 14/14 ok in `ParityMode::Off`) proves pickups (Links 6 and 7),
Phaselock (Link 9), and the Fire mission (Links 10 to 12) in separate CLI driver worlds (`slice_pickup.rs`,
`slice_gate.rs`), while `ow-host --play` still had no host interaction layer connecting the player's eye pose,
look direction, and H4 `CollisionWorld` to `ow-inventory`, `ow-skills`, and `ow-mission`. Advancing the `ow-host --play`
vertical slice (`docs/rust-port/SLICE_RUN_PLAN.md` sections 4 to 6) needs a self-contained host interaction facade
(`HostInteract`) ready for play-loop wiring without modifying `world.rs`, `play.rs`, `main.rs`, or any engine crate
boundary.

### Decision

Add `crates/ow-host/src/interact.rs` and `crates/ow-host/src/interact/tests.rs` (exported via `pub mod interact;` in
`crates/ow-host/src/lib.rs`), providing `HostInteract` and supporting types in `ParityMode::Off`:

1. **Aimed pickup & decoy selection + take/equip (Links 6 and 7):**
   - `AimPose` validates finite `f32`-representable eye coordinates and non-zero look directions (`new`,
     `from_eye_and_direction`, `from_view_pose`), converting to UE3 rotators via `crate::frame::direction_to_rotator`
     and `ow_inventory::pickup_targeting::View`.
   - `HostPickupHost` implements `ow_inventory::pickup_targeting::Host` over an explicit `AimPose` and H4
     `CollisionWorld`: `bounds_height` delegates directly to `ow_world::world::bounding_cylinder::answer` without
     loosening any `NotYet` guard, and `line_blocker` / `line_blocker_for` trace H4 `CollisionWorld::trace` (a labelled
     host stand-in, UNVERIFIED in game, because H4 collision holds static brushes only).
   - `HostInteract::select_aimed_pickup` performs a read-only, load-free aimed-pickup selection over a caller-supplied
     pickup slice using `ow_inventory::pickup_targeting` cone/segment/score math (`DEFAULT_PICKUP_RANGE = 400.0`,
     `DEFAULT_HOVER_WIDTH_PICKUP = 300.0`, `DEFAULT_HOVER_PROJECTION_HEIGHT = 50.0`, H4 occlusion beyond `0.25 * range`
     stopping 25 uu short of target), preferring an aimed pickup over a closer off-axis decoy.
   - `HostInteract::aim_pickup` drives real `ow_inventory::pickup_targeting::tick` over `WorldGlobals::prepare` and
     `HostPickupHost`, preserving `hud_of`'s `NotYet { LayerAbsent }` when `myHUD == None` and returning typed
     `PickupLookResult` (`outcome`, `seen_pickup`, `touched_pickup`, `effective_pickup`).
   - `HostInteract::touch_pickup`, `HostInteract::take_pickup`, `HostInteract::use_aimed_pickup`, and
     `HostInteract::equip_weapon_effects` invoke `WillowPickup.Touch` (requiring `Pickup` state and `bPickupable`),
     `WillowPlayerController.PickupSomething(bEquip)` (prioritizing `CurrentSeenPickupable` over
     `CurrentTouchedPickupable`), and `ow_inventory::equip::apply_weapon_external_effects` without loosening any
     `NotYet` guard.
2. **Action skill / Phaselock target selection and cast (Link 9):**
   - `HostInteract::select_phaselock_target` projects live resident non-dead `Engine.Pawn` candidates into camera space
     via `crate::frame::rotator_axes`, checks H4 `CollisionWorld` line of sight (host stand-in, UNVERIFIED in game),
     and delegates scoring/selection to `ow_skills::phaselock::pick_target` and `ow_skills::phaselock::score`
     (`default_phaselock_auto_aim()` host stand-in defaults, configurable via `with_phaselock_auto_aim`).
   - `HostInteract::cast_phaselock` supports both `PhaselockEntry::LiftActionSkill` (`LiftActionSkill.OnActionSkillStarted`)
     and `PhaselockEntry::StartActionSkill` (`WillowPlayerController.ServerStartActionSkill` / `StartActionSkill`),
     enforcing optional cooldown gating via `ow_skills::action_skill::oracle::cooldown_flags` (`OnCooldown` write-free
     when `CurrentValue > 0.0`) and returning typed `PhaselockCastState` (`active_target` from `LiftedPawn`,
     `state_name` from `CurrentState` enum layout, `lifted` matching `PHASELOCK_LIFTED_STATE = "EPLS_Intro"`,
     `duration_seconds` from `SkillDuration`, and cooldown pool `CurrentValue` / `MaxValue`).
   - `HostInteract::drain_phaselock_cooldown` delegates to `ow_skills::action_skill::drain`.
3. **Interactive objects & mission triggers (Links 10 to 12):**
   - `HostInteract::select_usable_interactive` composes H4 `CollisionWorld::trace` (up to `DEFAULT_INTERACTION_DISTANCE`
     = `ow_mission::interactive::PLAYER_INTERACTION_DISTANCE` = `350.0` uu) with `crate::weapon::ray_intersect_shape`
     and feeds distance-sorted hits (wall wins exact ties, earlier slice entry wins target ties) to
     `ow_mission::interactive::choose_usable`.
   - `HostInteract::use_interactive_object` and `HostInteract::query_interactive_cost` dispatch loaded
     `IUsable.UseObject(Pawn User, PrimitiveComponent UsedComponent, EUsabilityType UsedType)` (resolving `User` from
     `controller.Pawn` when parameter 0 expects `Engine.Pawn` and passing `(user, None, use_type)` for the 3-parameter
     signature, while keeping 0/1/2-parameter synthetic forms) and `ow_mission::interactive::query_cost` cleanly in `Off`.
   - `HostInteract::accept_mission`, `advance_mission_objective`, `turn_in_mission`, `tick_mission`, and
     `interact_fire_mission` provide Off-only trigger helpers over `ow_mission::tracker::MissionSystem` and
     `ow_mission::slice::FireMissionSlice`.
4. **Preflight, scalar validation, partial-write tagging, and `ParityMode::Reference` invariance:**
   - Every VM-facing entry point refuses `ParityMode::Reference` write-free with `NotYet { NotRead }` (zero heap
     writes, zero RNG draws, zero loads).
   - Every entry point validates receiver liveness, residency, class ancestry (`by_path` / `is_child_of`, zero loads),
     strict scalar/array declarations (`array_dim == 1` for scalars, `1..=2` for `bCanBeUsed` and `bUsable`, exact
     `PropKind`, decode-skip taint check via `DefStore::is_skipped_or_inherited`, finite floats), loaded methods
     (`find_loaded_method`), and `Vm::check_call` before any write.
   - Post-write refusals are tagged with `"stopped after partial writes: "` via `ow_world::pools::after_counted_writes`
     only when write/draw/load counters actually moved.

### Verification Status

- **UNVERIFIED in the running game:** Every game rule and host stand-in here (H4 static-brush line checks for pickup
  targeting, Phaselock LOS, and interactive rays; `default_phaselock_auto_aim()` and hover fallback constants; cylinder
  interactive bounds; and the `HostInteract` dispatch wiring) comes from existing clean-room records and is UNVERIFIED
  in a live bl-sdk session.
- **Automated tests (synthetic fixtures only, AGENTS.md rule 9):** 18 unit tests in `crates/ow-host/src/interact/tests.rs`
  covering single pickup touch/take and equip guard (Link 6), aimed-vs-nearest decoy pickup selection and real HUD
  targeting with H4 wall occlusion and `myHUD == None` `LayerAbsent` preservation (Link 7), Phaselock target selection,
  `LiftActionSkill` and `StartActionSkill` casts, cooldown gating, and cooldown drain (Link 9), interactive-object
  selection (including 2-element `bUsable[2]` NPC arrays), 2- and 3-parameter `UseObject(Pawn, UsedComponent, UsedType)`
  dispatch with `UT_PRIMARY`/`UT_SECONDARY`, and real synthetic `.upk` `MissionSystem` accept/objective/tick/turn-in
  lifecycle (Links 10 to 12), write-free preflight refusal on non-finite/mistyped/non-scalar/slotless inputs,
  post-write `"stopped after partial writes: "` tagging, and `ParityMode::Reference` invariance across every VM-facing
  entry point. No heavy installed runs (`--slice-gate`, `--walk`, `--play` window) were run by this feature lane.
