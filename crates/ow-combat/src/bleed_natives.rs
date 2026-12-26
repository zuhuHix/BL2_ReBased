//! Owner: lane IMPL-LINK14-BLEED-NATIVES. Clean-room `ParityMode::Off` bindings for section 5 of
//! `docs/verification/NATIVE_RECENT_DAMAGE_AND_LINK14_BLEED.md` (#827, decision 2026-12-04-05), excluding section 5.2
//! (`Skill.NotifySkillEvent`, owned by Lane E / #828). AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! **Every rule here is UNVERIFIED in the running game.** `ParityMode::Reference` binds nothing and stays unchanged.
//! Every native checks receiver/argument residency without loading (unloaded -> typed `NotRead`), validates declared
//! property and argument kinds (`VmError::Script` on mismatch), and dry-runs all heap/out writes via
//! `Heap::check_write_in` / `NativeCall::check_out` before mutating anything.
//!
//! **Explicit Off headless settings (hub rulings 2026-12-04, decisions `2026-12-04-05`, `2026-12-04-09`, `2026-12-04-13`):**
//! - [`HeadlessPresentation`] ([`enable_headless_presentation`]): enables logged presentation stand-ins in `Off` for
//!   `WillowPawn.StopSounds`, `WillowPlayerPawn.MarkDLEsForUpdate`, `Actor.SetHidden`'s component refresh (retaining
//!   `SetHidden`'s `bHidden`/`bNetDirty` writes), `WillowPawn.RefreshPawnGearLikenessComponents`'s 3D holstered gear
//!   likeness mesh refresh (Hub ruling L14-R6 extending `2026-12-04-05`, retaining the counter zeroes),
//!   `WillowPlayerController.PlayUIAkEvent` and `WillowPlayerPawn.PlayUIAkEvent` (without loading the `AkEvent`;
//!   `WillowPlayerController.PlayUIAkEvent` stays owned by `l13_injured_tail::ControllerHelperRoutes` on `origin/main`
//!   for zero native shadows and shares the same `HeadlessPresentation` rule), and
//!   `StatusEffectsComponent.ClearAllStatusEffects`'s `ActiveEffectSounds` Wwise audio stop/fade (retaining array
//!   clearing). Default off; without it each refuses with typed `NotPorted` / `NotRead` before writing.
//! - [`HeadlessNoGeometryTeleport`] ([`enable_headless_no_geometry_teleport`]): enables logged no-geometry collision
//!   teleport stand-ins in `Off` for `WillowPlayerController.NoFailSetPawnLocation`, `Actor.SetRotation`, and
//!   `Actor.SetLocation` (approved Hub rulings `2026-12-04-09`, `2026-12-05-11` L14-R3 Option A, and
//!   `2026-12-05-122`, extending `2026-12-04-05`) ONLY when no collision geometry is installed (`collision_model` is
//!   `None` or `Some(m)` with `m.holds_no_geometry() == true`, i.e. `NoLevel`), root `Base` is `None`, and `Touching`
//!   is empty on every moving actor (`Attached` actors move recursively per `NATIVE_SHIELD_PENETRATION_AND_SETLOCATION.md`
//!   §3.1 with full write-free subtree preflight before commit, keeping each child's `Base` and recomputing eligible
//!   `RelativeLocation` values). Default off; both `None` and `Some(NoLevel)` share the same write-free `NotRead`
//!   refusal when the setting is off, and held geometry (`holds_no_geometry() == false`) always runs `FindSpot` /
//!   `CheckEncroachment` and refuses write-free before `SetZone` / `FindTouchingActors`.
//!
//! `WillowGameInfo.ResetAI` moved to `crate::reset_ai` (lane `IMPL-RESET-AI-AND-CLEAR-DEN-STATS`,
//! `docs/verification/NATIVE_RESET_AI_AND_SHIELD_DEPLETED.md` §2).

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use ow_core::detmap::{DetMap, DetSet};
use ow_core::{NotYet, ParityMode};
use ow_object::ids::{FuncId, ObjRef, PropAddr, PropId, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;

use crate::hit::{bind_fn, this, with_state};
use crate::reset_ai::{
    DenRemovalPlan, commit_remove_den_stats, preflight_remove_den_stats_for_ai_pawn, translate_status_to_den_stat,
};

/// Where these rules are recorded.
pub const RECORD: &str = "docs/verification/NATIVE_RECENT_DAMAGE_AND_LINK14_BLEED.md";
/// Finalized `Actor.SetLocation` and `PlayUIAkEvent` specification (`#831` @ `c39bc37e3`, decision `2026-12-04-09`).
pub const RECORD_SET_LOCATION: &str = "docs/verification/NATIVE_SHIELD_PENETRATION_AND_SETLOCATION.md";
pub const RECORD_SETLOC: &str = RECORD_SET_LOCATION;
/// Record for non-empty `StatusEffectsComponent.ClearAllStatusEffects` (#835, decision `2026-12-04-13`).
pub const RECORD_STATUS_CLEAR: &str = "docs/verification/NATIVE_SKILL_EVENT_DISPATCH_AND_STATUS_CLEAR.md";
/// Shared write-free `NotRead` refusal when `bCollideActors` is true and `FindTouchingActors` / `SetZone` are unread.
pub const SET_LOCATION_TOUCH_AND_ZONE_NOT_READ: &str = "Actor.SetLocation: FindTouchingActors overlap query and SetZone";
/// Shared write-free `NotRead` refusal when `bCollideActors` is false and `SetZone` is unread.
pub const SET_LOCATION_ZONE_NOT_READ: &str = "Actor.SetLocation: SetZone (physics zone update)";
/// Write-free `NotRead` refusal when `Touching` is non-empty (`FindTouchingActors` un-touch).
pub const SET_LOCATION_UNTOUCH_NOT_READ: &str = "Actor.SetLocation: FindTouchingActors un-touch";

/// Native paths bound by this module in `ParityMode::Off` (keep-existing).
pub const CLEAR_ALL_STATUS_EFFECTS: &str = "WillowGame.StatusEffectsComponent.ClearAllStatusEffects";
pub const CLEAR_POST_PROCESS_OVERLAY_QUEUE: &str = "WillowGame.WillowPlayerController.ClearPostProcessOverlayQueue";
pub const PLAY_CAMERA_ANIM: &str = "WillowGame.WillowPlayerController.PlayCameraAnim";
pub const STOP_CAMERA_ANIM: &str = "WillowGame.WillowPlayerController.StopCameraAnim";
pub const CONTROLLER_IS_LOCAL: &str = "Engine.Controller.IsLocalController";
pub const PLAYER_CONTROLLER_IS_LOCAL: &str = "Engine.PlayerController.IsLocalController";
pub const STOP_SOUNDS: &str = "WillowGame.WillowPawn.StopSounds";
pub const SET_COLLISION: &str = "Engine.Actor.SetCollision";
pub const IS_USING_VEHICLE_EX: &str = "Engine.Controller.IsUsingVehicleEx";
pub const TERM_RAGDOLL: &str = "Engine.Pawn.TermRagdoll";
pub const SET_LOCATION: &str = "Engine.Actor.SetLocation";
pub const NO_FAIL_SET_PAWN_LOCATION: &str = "WillowGame.WillowPlayerController.NoFailSetPawnLocation";
pub const SET_ROTATION: &str = "Engine.Actor.SetRotation";
pub const MARK_DLES_FOR_UPDATE: &str = "WillowGame.WillowPlayerPawn.MarkDLEsForUpdate";
pub const REFRESH_GEAR_LIKENESS: &str = "WillowGame.WillowPawn.RefreshPawnGearLikenessComponents";
pub const SET_HIDDEN: &str = "Engine.Actor.SetHidden";
/// Owned on `origin/main` by `l13_injured_tail::ControllerHelperRoutes` (shared with `ow-mission` for zero native
/// shadows); not bound by `bleed_natives::register`.
pub const PLAY_UI_AK_EVENT_PC: &str = "WillowGame.WillowPlayerController.PlayUIAkEvent";
pub const PLAY_UI_AK_EVENT_PAWN: &str = "WillowGame.WillowPlayerPawn.PlayUIAkEvent";

/// Setup log lines for the two explicit Off headless settings.
pub const HEADLESS_PRESENTATION_INPUT: &str = "harness input: the world turns on headless presentation stand-ins \
     for StopSounds, MarkDLEsForUpdate, and SetHidden's component refresh (hub ruling 2026-12-04-05; UNVERIFIED)";
pub const HEADLESS_TELEPORT_INPUT: &str = "harness input: the world turns on headless no-geometry teleport stand-in \
     for NoFailSetPawnLocation, Actor.SetRotation, and Actor.SetLocation when no collision geometry is held (hub ruling \
     2026-12-05-11 extending 2026-12-04-05; UNVERIFIED)";

/// Per-call harness input log lines under the approved headless stand-ins.
pub const STOP_SOUNDS_HEADLESS_LINE: &str = "harness input: WillowPawn.StopSounds skipped AkComponent Wwise audio \
     stop (headless presentation stand-in, hub ruling 2026-12-04-05; UNVERIFIED)";
pub const MARK_DLES_HEADLESS_LINE: &str = "harness input: WillowPlayerPawn.MarkDLEsForUpdate skipped \
     DynamicLightEnvironmentComponent render update (headless presentation stand-in, hub ruling 2026-12-04-05; UNVERIFIED)";
pub const SET_HIDDEN_HEADLESS_LINE: &str = "harness input: Actor.SetHidden committed bHidden/bNetDirty and skipped \
     ForceUpdateComponents render refresh (headless presentation stand-in, hub ruling 2026-12-04-05; UNVERIFIED)";
pub const SET_LOCATION_HEADLESS_LINE: &str = "harness input: Actor.SetLocation skipped spot search, encroachment check, \
     and collision touch update (no collision geometry held; headless teleport stand-in, hub ruling 2026-12-05-11 \
     L14-R3 Option A; UNVERIFIED)";
pub const NO_FAIL_TELEPORT_HEADLESS_LINE: &str = "harness input: WillowPlayerController.NoFailSetPawnLocation skipped \
     collision touch update (no collision geometry held; headless teleport stand-in, hub ruling 2026-12-04-05; UNVERIFIED)";
pub const SET_ROTATION_HEADLESS_LINE: &str = "harness input: Actor.SetRotation skipped collision touch update (no \
     collision geometry held; headless teleport stand-in, hub ruling 2026-12-04-05; UNVERIFIED)";
pub const PLAY_UI_AK_EVENT_HEADLESS_LINE: &str = "harness input: PlayUIAkEvent skipped Wwise UI audio event without \
     loading AkEvent (headless presentation stand-in, hub ruling 2026-12-04-09; UNVERIFIED)";
pub const CLEAR_STATUS_SOUNDS_HEADLESS_LINE: &str = "harness input: StatusEffectsComponent.ClearAllStatusEffects \
     skipped Wwise ActiveEffectSounds audio stop/fade and cleared array (headless presentation stand-in, hub ruling \
     2026-12-04-13; UNVERIFIED)";
pub const REFRESH_GEAR_LIKENESS_HEADLESS_LINE: &str = "harness input: WillowPawn.RefreshPawnGearLikenessComponents \
     skipped holstered gear likeness mesh refresh (headless presentation stand-in, hub ruling L14-R6 extending \
     2026-12-04-05; UNVERIFIED)";
pub const HEADLESS_DYING_SCREAM_INPUT: &str = "harness input: the world turns on headless DyingScream audio-stop \
     stand-in for TryFullBodyGib (clears active DyingScream without Wwise audio device; UNVERIFIED)";
pub const GIB_DYING_SCREAM_HEADLESS_LINE: &str = "harness input: TryFullBodyGib cleared active GearboxPawn.DyingScream \
     without Wwise audio stop (headless DyingScream stand-in; UNVERIFIED)";

/// Maximum number of structured events retained by [`OffPresentationTelemetry`] (FIFO drop-oldest when full).
pub const MAX_PRESENTATION_TELEMETRY_EVENTS: usize = 256;

/// Bounded, deterministic presentation/audio event recorded in `ParityMode::Off` when [`OffPresentationTelemetry`] is
/// installed on the VM (UNVERIFIED in the running game; never recorded in `ParityMode::Reference`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OffPresentationEvent {
    SetHidden { actor: ObjRef, hidden: bool },
    StopSounds { pawn: ObjRef },
    PlayUiAkEvent { event: Option<ObjRef> },
    SetShadowCasting { pawn: ObjRef, cast_shadows: bool, component_count: usize },
    StopTalking { component: ObjRef, forced: bool, had_live_line: bool },
    DyingScreamStopped { pawn: ObjRef, source_component: Option<ObjRef>, ak_playing_id: i32 },
}

/// Bounded ring-like telemetry log for `ParityMode::Off` presentation/audio stand-ins (UNVERIFIED in game).
/// Installed via [`enable_off_presentation_telemetry`]; records zero heap writes, zero RNG draws, and zero log lines.
#[derive(Debug, Clone, Default)]
pub struct OffPresentationTelemetry {
    events: VecDeque<OffPresentationEvent>,
    dropped: u64,
}

impl OffPresentationTelemetry {
    /// Records one event, dropping the oldest entry if [`MAX_PRESENTATION_TELEMETRY_EVENTS`] is reached.
    fn record(&mut self, event: OffPresentationEvent) {
        if self.events.len() >= MAX_PRESENTATION_TELEMETRY_EVENTS {
            self.events.pop_front();
            self.dropped = self.dropped.saturating_add(1);
        }
        self.events.push_back(event);
    }

    /// Returns a deterministic snapshot of retained events in oldest-to-newest order.
    pub fn snapshot(&self) -> Vec<OffPresentationEvent> {
        self.events.iter().copied().collect()
    }

    /// Number of events currently retained.
    pub fn len(&self) -> usize {
        self.events.len()
    }

    /// Whether no events are currently retained.
    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    /// Number of oldest events dropped after reaching [`MAX_PRESENTATION_TELEMETRY_EVENTS`].
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    /// Clears retained events and resets the dropped counter.
    pub fn clear(&mut self) {
        self.events.clear();
        self.dropped = 0;
    }
}

/// Installs [`OffPresentationTelemetry`] in `ParityMode::Off`. Refuses in `Reference` or if already installed.
pub fn enable_off_presentation_telemetry(vm: &mut Vm) -> Result<Rc<RefCell<OffPresentationTelemetry>>, VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: "OffPresentationTelemetry".to_string(),
            reason: "presentation telemetry is an Off-only service; Reference binds nothing",
        });
    }
    vm.add_service(OffPresentationTelemetry::default())
}

/// Records an [`OffPresentationEvent`] when in `ParityMode::Off` and [`OffPresentationTelemetry`] is installed.
pub(crate) fn record_presentation_event(vm: &Vm, event: OffPresentationEvent) {
    if vm.parity != ParityMode::Off {
        return;
    }
    if let Some(tel) = vm.service::<OffPresentationTelemetry>() {
        if let Ok(mut guard) = tel.try_borrow_mut() {
            guard.record(event);
        }
    }
}

/// Explicit Off-only VM service enabling headless clearing of active `GearboxPawn.DyingScream` during
/// `WillowPawn.TryFullBodyGib` without a Wwise audio device (UNVERIFIED in game; kept separate from
/// [`HeadlessPresentation`] so `2026-12-04-05` alone continues to refuse active `DyingScream`).
#[derive(Debug, Clone, Copy, Default)]
pub struct HeadlessDyingScream;

/// Enables [`HeadlessDyingScream`] in `ParityMode::Off`, logging [`HEADLESS_DYING_SCREAM_INPUT`].
/// Refuses in `Reference` or if already enabled.
pub fn enable_headless_dying_scream(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: "HeadlessDyingScream".to_string(),
            reason: "headless DyingScream stop is an Off harness setting; Reference binds nothing",
        });
    }
    vm.add_service(HeadlessDyingScream)?;
    vm.log.push(HEADLESS_DYING_SCREAM_INPUT.to_string());
    Ok(())
}

/// Whether [`HeadlessDyingScream`] is active in `ParityMode::Off`.
pub(crate) fn headless_dying_scream(vm: &Vm) -> bool {
    vm.parity == ParityMode::Off && vm.service::<HeadlessDyingScream>().is_some()
}

/// Number of zeroed `OngoingEffectInfo` structs `ClearAllStatusEffects` refills `OngoingEffects` with (§5.1).
pub const ONGOING_EFFECT_SLOTS: usize = 7;

// ---------------------------------------------------------------------------------------------------------------
// Explicit Off headless settings
// ---------------------------------------------------------------------------------------------------------------

/// Explicit Off-only VM service enabling headless presentation stand-ins (hub ruling `2026-12-04-05`).
#[derive(Debug, Clone, Copy, Default)]
pub struct HeadlessPresentation;

/// Enables [`HeadlessPresentation`] in `ParityMode::Off`, logging [`HEADLESS_PRESENTATION_INPUT`].
/// Refuses in `Reference` or if already enabled.
pub fn enable_headless_presentation(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: "HeadlessPresentation".to_string(),
            reason: "headless presentation stand-ins are an Off harness setting; Reference binds nothing",
        });
    }
    vm.add_service(HeadlessPresentation)?;
    vm.log.push(HEADLESS_PRESENTATION_INPUT.to_string());
    Ok(())
}

/// Explicit Off-only VM service enabling no-geometry teleport touch stand-ins for `NoFailSetPawnLocation` and
/// `Actor.SetRotation` (hub ruling `2026-12-04-05`).
#[derive(Debug, Clone, Copy, Default)]
pub struct HeadlessNoGeometryTeleport;

/// Enables [`HeadlessNoGeometryTeleport`] in `ParityMode::Off`, logging [`HEADLESS_TELEPORT_INPUT`].
/// Refuses in `Reference` or if already enabled.
pub fn enable_headless_no_geometry_teleport(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: "HeadlessNoGeometryTeleport".to_string(),
            reason: "headless no-geometry teleport is an Off harness setting; Reference binds nothing",
        });
    }
    vm.add_service(HeadlessNoGeometryTeleport)?;
    vm.log.push(HEADLESS_TELEPORT_INPUT.to_string());
    Ok(())
}

/// Binds all section 5 link 13–14 natives (except §5.2 `Skill.NotifySkillEvent`, and §5.12 `WillowGameInfo.ResetAI`
/// which moved to `crate::reset_ai`) in `ParityMode::Off` (keep-existing).
pub fn register(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    bind_fn(vm, CLEAR_ALL_STATUS_EFFECTS, clear_all_status_effects)?;
    bind_fn(vm, CLEAR_POST_PROCESS_OVERLAY_QUEUE, clear_post_process_overlay_queue)?;
    bind_fn(vm, PLAY_CAMERA_ANIM, camera_anim_noop)?;
    bind_fn(vm, STOP_CAMERA_ANIM, camera_anim_noop)?;
    bind_fn(vm, CONTROLLER_IS_LOCAL, is_local_controller)?;
    bind_fn(vm, PLAYER_CONTROLLER_IS_LOCAL, is_local_controller)?;
    bind_fn(vm, STOP_SOUNDS, stop_sounds)?;
    bind_fn(vm, SET_COLLISION, set_collision)?;
    bind_fn(vm, IS_USING_VEHICLE_EX, is_using_vehicle_ex)?;
    bind_fn(vm, TERM_RAGDOLL, term_ragdoll)?;
    bind_fn(vm, SET_LOCATION, set_location)?;
    bind_fn(vm, NO_FAIL_SET_PAWN_LOCATION, no_fail_set_pawn_location)?;
    bind_fn(vm, SET_ROTATION, set_rotation)?;
    bind_fn(vm, MARK_DLES_FOR_UPDATE, mark_dles_for_update)?;
    bind_fn(vm, REFRESH_GEAR_LIKENESS, refresh_pawn_gear_likeness)?;
    bind_fn(vm, SET_HIDDEN, set_hidden)?;
    // `WillowGame.WillowPlayerController.PlayUIAkEvent` is owned on `origin/main` by
    // `l13_injured_tail::ControllerHelperRoutes` (shared with `ow-mission` for 0 native shadows).
    bind_fn(vm, PLAY_UI_AK_EVENT_PAWN, play_ui_ak_event_pawn)?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------
// Shared preflight & property helpers
// ---------------------------------------------------------------------------------------------------------------

fn bad(what: &str, message: impl Into<String>) -> VmError {
    VmError::Script {
        function: what.to_string(),
        message: message.into(),
    }
}

fn path_of(vm: &Vm, o: ObjRef) -> String {
    vm.space
        .heap
        .get(o)
        .ok()
        .and_then(|x| vm.space.classes.get_layout(x.class))
        .map_or_else(String::new, |l| l.path().to_string())
}

fn resident(vm: &Vm, o: ObjRef) -> Result<(), VmError> {
    let x = vm.space.heap.get(o)?;
    let short = vm
        .space
        .classes
        .get_layout(x.class)
        .is_some_and(|l| x.slots.len() < l.slot_count() as usize);
    if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || short {
        let name = vm.defs.handle_path(o).unwrap_or_else(|| path_of(vm, o));
        return Err(NotYet::not_read(
            format!("{name}: an object the store has not loaded (a load is a write)"),
            RECORD,
        )
        .into());
    }
    Ok(())
}

fn is_a(vm: &Vm, o: ObjRef, wanted: &str) -> Result<bool, VmError> {
    let mut cursor = Some(vm.space.heap.get(o)?.class);
    let mut steps = 0usize;
    while let Some(c) = cursor.filter(|_| steps < 256) {
        steps += 1;
        let Some(l) = vm.space.classes.get_layout(c) else {
            return Ok(false);
        };
        if l.path().as_str().eq_ignore_ascii_case(wanted) {
            return Ok(true);
        }
        cursor = l.super_class();
    }
    Ok(false)
}

fn class_named_in_chain(vm: &Vm, o: ObjRef, leaf: &str) -> Result<bool, VmError> {
    let mut cursor = Some(vm.space.heap.get(o)?.class);
    let mut steps = 0usize;
    while let Some(c) = cursor.filter(|_| steps < 256) {
        steps += 1;
        let Some(l) = vm.space.classes.get_layout(c) else {
            return Ok(false);
        };
        let p = l.path().as_str();
        let tail = p.rsplit('.').next().unwrap_or(p);
        if tail.eq_ignore_ascii_case(leaf) {
            return Ok(true);
        }
        cursor = l.super_class();
    }
    Ok(false)
}

fn prop_decl(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, PropertyDecl), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm
        .space
        .prop(class, name)
        .ok_or_else(|| bad(what, format!("{} declares no {name}", path_of(vm, o))))?;
    let decl = vm
        .space
        .classes
        .decl(p)
        .cloned()
        .ok_or_else(|| bad(what, format!("{name} has no declaration")))?;
    Ok((p, decl))
}

fn read_bool(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, bool), VmError> {
    let (p, d) = prop_decl(vm, o, name, what)?;
    if !matches!(d.kind, PropKind::Bool) || d.array_dim != 1 {
        return Err(bad(what, format!("{name} is not declared as a scalar bool")));
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Bool(b) => Ok((p, *b)),
        other => Err(bad(what, format!("{name} holds {}, not a bool", other.kind_name()))),
    }
}

fn read_byte(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, PropertyDecl, u8), VmError> {
    let (p, d) = prop_decl(vm, o, name, what)?;
    if !matches!(d.kind, PropKind::Byte { .. }) || d.array_dim != 1 {
        return Err(bad(what, format!("{name} is not declared as a scalar byte")));
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Byte(b) => Ok((p, d, *b)),
        other => Err(bad(what, format!("{name} holds {}, not a byte", other.kind_name()))),
    }
}

fn read_obj(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, Option<ObjRef>), VmError> {
    let (p, d) = prop_decl(vm, o, name, what)?;
    if !matches!(d.kind, PropKind::Object { .. }) || d.array_dim != 1 {
        return Err(bad(what, format!("{name} is not declared as a scalar object")));
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Object(r) => Ok((p, *r)),
        other => Err(bad(what, format!("{name} holds {}, not an object", other.kind_name()))),
    }
}

fn read_opt_obj(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<ObjRef>, VmError> {
    let class = vm.space.heap.get(o)?.class;
    if vm.space.prop(class, name).is_none() {
        return Ok(None);
    }
    Ok(read_obj(vm, o, name, what)?.1)
}

fn read_struct(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, StructId, Value), VmError> {
    let (p, d) = prop_decl(vm, o, name, what)?;
    let PropKind::Struct(sid) = d.kind else {
        return Err(bad(what, format!("{name} is not declared as a struct")));
    };
    if d.array_dim != 1 {
        return Err(bad(what, format!("{name} is not declared as a scalar struct")));
    }
    let v = vm.space.read(o, PropAddr::scalar(p))?.clone();
    if !matches!(v, Value::Struct(_)) {
        return Err(bad(what, format!("{name} holds {}, not a struct", v.kind_name())));
    }
    Ok((p, sid, v))
}

fn read_any_array(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, Vec<Value>), VmError> {
    let (p, d) = prop_decl(vm, o, name, what)?;
    if !matches!(d.kind, PropKind::Array(_)) || d.array_dim != 1 {
        return Err(bad(what, format!("{name} is not declared as a dynamic array")));
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Array(items) => Ok((p, items.as_ref().clone())),
        other => Err(bad(what, format!("{name} holds {}, not an array", other.kind_name()))),
    }
}

fn read_obj_array(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, Vec<Option<ObjRef>>), VmError> {
    let (p, d) = prop_decl(vm, o, name, what)?;
    match &d.kind {
        PropKind::Array(inner) if matches!(**inner, PropKind::Object { .. }) && d.array_dim == 1 => {}
        _ => return Err(bad(what, format!("{name} is not declared as an array of objects"))),
    }
    let Value::Array(items) = vm.space.read(o, PropAddr::scalar(p))? else {
        return Err(bad(what, format!("{name} does not hold an array")));
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items.iter() {
        match item {
            Value::Object(r) => out.push(*r),
            other => {
                return Err(bad(
                    what,
                    format!("{name} contains {}, not an object", other.kind_name()),
                ));
            }
        }
    }
    Ok((p, out))
}

fn check_struct_defined_rec(
    vm: &Vm,
    sid: StructId,
    seen: &mut Vec<StructId>,
    what: &str,
) -> Result<(), VmError> {
    if seen.contains(&sid) {
        return Err(bad(what, format!("cyclic struct layout {sid:?}")));
    }
    let layout = vm
        .space
        .classes
        .struct_layout(sid)
        .ok_or_else(|| bad(what, format!("struct layout {sid:?} is not defined")))?;
    seen.push(sid);
    let nested: Vec<StructId> = layout
        .fields()
        .filter_map(|(_, d)| match d.kind {
            PropKind::Struct(inner) => Some(inner),
            _ => None,
        })
        .collect();
    for inner in nested {
        check_struct_defined_rec(vm, inner, seen, what)?;
    }
    seen.pop();
    Ok(())
}

pub(crate) fn safe_zero_value(vm: &Vm, kind: &PropKind, what: &str) -> Result<Value, VmError> {
    if let PropKind::Struct(sid) = kind {
        check_struct_defined_rec(vm, *sid, &mut Vec::new(), what)?;
    }
    Ok(vm.space.classes.zero_value(kind))
}

fn read_struct_array(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, StructId, Vec<Value>), VmError> {
    let (p, d) = prop_decl(vm, o, name, what)?;
    let PropKind::Array(inner) = &d.kind else {
        return Err(bad(what, format!("{name} is not declared as an array of structs")));
    };
    let PropKind::Struct(sid) = **inner else {
        return Err(bad(what, format!("{name} is not declared as an array of structs")));
    };
    if d.array_dim != 1 {
        return Err(bad(what, format!("{name} is not declared as a dynamic array of structs")));
    }
    let Value::Array(items) = vm.space.read(o, PropAddr::scalar(p))? else {
        return Err(bad(what, format!("{name} does not hold an array")));
    };
    for item in items.iter() {
        if !matches!(item, Value::Struct(_)) {
            return Err(bad(
                what,
                format!("{name} contains {}, not a struct", item.kind_name()),
            ));
        }
    }
    Ok((p, sid, items.as_ref().clone()))
}

fn check_write(vm: &Vm, o: ObjRef, p: PropId, v: &Value, what: &str) -> Result<(), VmError> {
    vm.space
        .heap
        .check_write_in(&vm.space.classes, o, PropAddr::scalar(p), &[], v)
        .map_err(|e| bad(what, format!("write preflight failed: {e}")))
}

fn opt_bool_arg(c: &NativeCall<'_>, i: usize, default: bool, what: &str) -> Result<bool, VmError> {
    if !c.has(i) {
        return Ok(default);
    }
    match c.arg(i)? {
        Value::None => Ok(default),
        Value::Bool(b) => Ok(*b),
        other => Err(bad(what, format!("argument {i} holds {}, not a bool", other.kind_name()))),
    }
}

fn req_bool_arg(c: &NativeCall<'_>, i: usize, what: &str) -> Result<bool, VmError> {
    if !c.has(i) {
        return Err(bad(what, format!("missing bool argument {i}")));
    }
    match c.arg(i)? {
        Value::Bool(b) => Ok(*b),
        other => Err(bad(what, format!("argument {i} holds {}, not a bool", other.kind_name()))),
    }
}

fn req_int_arg(c: &NativeCall<'_>, i: usize, what: &str) -> Result<i32, VmError> {
    if !c.has(i) {
        return Err(bad(what, format!("missing int argument {i}")));
    }
    match c.arg(i)? {
        Value::Int(n) => Ok(*n),
        other => Err(bad(what, format!("argument {i} holds {}, not an int", other.kind_name()))),
    }
}

fn marks(vm: &Vm) -> (u64, u64, u64) {
    (
        vm.space.heap.committed_writes(),
        vm.rng.draws(),
        vm.defs.load_transitions(),
    )
}

pub(crate) fn headless_presentation(vm: &Vm) -> bool {
    vm.parity == ParityMode::Off && vm.service::<HeadlessPresentation>().is_some()
}

fn headless_no_geometry_teleport(vm: &Vm) -> Result<bool, VmError> {
    if vm.parity != ParityMode::Off || vm.service::<HeadlessNoGeometryTeleport>().is_none() {
        return Ok(false);
    }
    Ok(match ow_world::placement::collision_model(vm)? {
        None => true,
        Some(m) => m.holds_no_geometry(),
    })
}

fn world_begun_play(vm: &Vm) -> Result<bool, VmError> {
    if let Some(actors) = vm.service::<ow_world::actors::Actors>() {
        return Ok(actors
            .try_borrow()
            .map_err(|_| VmError::ServiceBorrowed("Actors"))?
            .begun_play());
    }
    Ok(false)
}

fn resolve_world_info(vm: &Vm, actor: ObjRef, what: &str) -> Result<Option<ObjRef>, VmError> {
    if let Some(w) = read_opt_obj(vm, actor, "WorldInfo", what)? {
        return Ok(Some(w));
    }
    if let Some(actors) = vm.service::<ow_world::actors::Actors>()
        && let Some(w) = actors
            .try_borrow()
            .map_err(|_| VmError::ServiceBorrowed("Actors"))?
            .world_info()
    {
        return Ok(Some(w));
    }
    if vm.service::<crate::hit::CombatState>().is_some() {
        return with_state(vm, |s| s.world);
    }
    Ok(None)
}

fn net_mode_matches(vm: &Vm, world: ObjRef, want: &str, what: &str) -> Result<bool, VmError> {
    let (_, decl, mode) = read_byte(vm, world, "NetMode", what)?;
    let PropKind::Byte { enum_: Some(e) } = decl.kind else {
        return Err(bad(what, "WorldInfo.NetMode is not declared with its enum"));
    };
    let target = vm
        .space
        .classes
        .enum_layout(e)
        .and_then(|l| {
            l.values()
                .iter()
                .position(|v| vm.space.names.text(*v).eq_ignore_ascii_case(want))
        })
        .and_then(|i| u8::try_from(i).ok())
        .ok_or_else(|| bad(what, format!("WorldInfo.NetMode enum has no {want}")))?;
    Ok(mode == target)
}

// ---------------------------------------------------------------------------------------------------------------
// §5.1 / #835 §2 StatusEffectsComponent.ClearAllStatusEffects(optional bool bFadeOut)
// ---------------------------------------------------------------------------------------------------------------

/// One active status-effect entry planned for teardown during `ClearAllStatusEffects`.
struct ActiveEffectStep {
    on_duration_end: Option<Value>,
    notify_skill_event: Option<(ObjRef, FuncId, Vec<Value>)>,
}

/// Validated, preflighted write & dispatch plan for `StatusEffectsComponent.ClearAllStatusEffects` (shared with
/// `crate::reset_ai`).
pub(crate) struct ClearAllStatusEffectsPlan {
    comp: ObjRef,
    owner: Option<ObjRef>,
    p_ongoing: PropId,
    refilled: Value,
    p_cleared: PropId,
    p_active: PropId,
    clear_active: bool,
    p_emitters: PropId,
    clear_emitters: bool,
    p_sounds: PropId,
    clear_sounds: bool,
    log_sound_headless: bool,
    p_last_primary: PropId,
    active_steps: Vec<ActiveEffectStep>,
    den_plan: Option<DenRemovalPlan>,
}

impl ClearAllStatusEffectsPlan {
    pub(crate) fn den_plan(&self) -> Option<&DenRemovalPlan> {
        self.den_plan.as_ref()
    }
}

fn prepare_react_to_primary_status_effect(
    vm: &Vm,
    target: ObjRef,
    what: &str,
) -> Result<(FuncId, Vec<Value>), VmError> {
    resident(vm, target)?;
    match ow_vm::states::find_loaded_event(vm, target, "ReactToPrimaryStatusEffect")? {
        Some(Some(f)) if vm.is_bound_unaudited(f) || vm.function(f).is_some_and(|d| d.native_key.is_none()) => {
            let mut args = vec![Value::Object(None)];
            if let Some(decl) = vm.function(f) {
                let trailing: Vec<PropKind> = decl.params.iter().skip(args.len()).map(|p| p.kind.clone()).collect();
                for kind in trailing {
                    args.push(safe_zero_value(vm, &kind, what)?);
                }
            }
            vm.check_call(f, args.clone()).map_err(|e| match e {
                VmError::NotYet(_) | VmError::StepLimit | VmError::ServiceBorrowed(_) => e,
                other => bad(
                    what,
                    format!("IStatusEffectTarget.ReactToPrimaryStatusEffect call check failed: {other}"),
                ),
            })?;
            Ok((f, args))
        }
        _ => Err(NotYet::not_read(
            "IStatusEffectTarget.ReactToPrimaryStatusEffect",
            RECORD_STATUS_CLEAR,
        )
        .into()),
    }
}

fn read_opt_interface_or_obj(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<ObjRef>, VmError> {
    let class = vm.space.heap.get(o)?.class;
    if vm.space.prop(class, name).is_none() {
        return Ok(None);
    }
    let (p, d) = prop_decl(vm, o, name, what)?;
    if !matches!(d.kind, PropKind::Interface { .. } | PropKind::Object { .. }) || d.array_dim != 1 {
        return Err(bad(
            what,
            format!("{name} is not declared as a scalar interface or object"),
        ));
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Interface(r) | Value::Object(r) => Ok(*r),
        other => Err(bad(
            what,
            format!("{name} holds {}, not an interface or object", other.kind_name()),
        )),
    }
}

/// Returns `true` if `emitters` contains any non-None emitter actor (handling both cooked `HitRegionEmitters.Emitters`
/// arrays of `SocketEmitter { Emitter }` structs and simplified object arrays, failing closed on unrecognized entries).
fn active_emitters_has_live_actor(vm: &Vm, emitters: &[Value]) -> bool {
    if emitters.is_empty() {
        return false;
    }
    for elem in emitters {
        let Value::Struct(st) = elem else {
            return true;
        };
        let Some(layout) = vm.space.classes.struct_layout(st.ty) else {
            return true;
        };
        let Some(field_name) = vm.space.names.find("Emitters") else {
            return true;
        };
        let Some((idx, _)) = layout.field(field_name) else {
            return true;
        };
        let Some(Value::Array(inner)) = st.fields.get(idx as usize) else {
            return true;
        };
        for v in inner.iter() {
            match v {
                Value::Object(None) | Value::None => {}
                Value::Struct(se) => {
                    let is_empty_socket = vm
                        .space
                        .names
                        .find("Emitter")
                        .and_then(|eid| vm.space.classes.struct_layout(se.ty)?.field(eid))
                        .and_then(|(eidx, _)| se.fields.get(eidx as usize))
                        .is_some_and(|ev| matches!(ev, Value::Object(None) | Value::None));
                    if !is_empty_socket {
                        return true;
                    }
                }
                _ => return true,
            }
        }
    }
    false
}

/// Strictly write-free, load-free, dispatch-free preflight for `StatusEffectsComponent.ClearAllStatusEffects`
/// (`#827` §5.1 + `#835` §2 + hub ruling `2026-12-04-13`).
pub(crate) fn preflight_clear_all_status_effects(
    vm: &mut Vm,
    me: ObjRef,
    what: &str,
) -> Result<ClearAllStatusEffectsPlan, VmError> {
    resident(vm, me)?;
    let (p_emitters, emitters) = read_any_array(vm, me, "ActiveEmitters", what)?;
    let (p_sounds, sounds) = read_any_array(vm, me, "ActiveEffectSounds", what)?;
    let (p_active, active_sid, active) = read_struct_array(vm, me, "ActiveStatusEffects", what)?;
    let (p_ongoing, ongoing_sid, _) = read_struct_array(vm, me, "OngoingEffects", what)?;
    let (p_cleared, _) = read_bool(vm, me, "bStatusEffectsCleared", what)?;
    let (p_last_primary, last_primary) = read_obj(vm, me, "LastPrimaryStatusEffect", what)?;
    let owner_target = read_opt_interface_or_obj(vm, me, "OwnerTarget", what)?;

    // Validate ActiveStatusEffects element struct declares scalar object StatusEffectDefinition (cooked WillowGame.upk).
    let active_layout = vm
        .space
        .classes
        .struct_layout(active_sid)
        .ok_or_else(|| bad(what, "ActiveStatusEffects element struct has no layout"))?;
    let def_name = vm
        .space
        .names
        .find("StatusEffectDefinition")
        .ok_or_else(|| bad(what, "ActiveStatusEffects element declares no StatusEffectDefinition"))?;
    let (def_idx, def_decl) = active_layout
        .field(def_name)
        .ok_or_else(|| bad(what, "ActiveStatusEffects element declares no StatusEffectDefinition"))?;
    if !matches!(def_decl.kind, PropKind::Object { .. }) || def_decl.array_dim != 1 {
        return Err(bad(
            what,
            "ActiveStatusEffects.StatusEffectDefinition is not declared as a scalar object",
        ));
    }

    // Dry-run heap writes up front via Heap::check_write_in (including array and LastPrimaryStatusEffect slots
    // unconditionally so post-callback live teardown can safely clear any newly populated LastPrimaryStatusEffect).
    let zero_info = safe_zero_value(vm, &PropKind::Struct(ongoing_sid), what)?;
    let refilled = Value::array(vec![zero_info; ONGOING_EFFECT_SLOTS]);
    check_write(vm, me, p_ongoing, &refilled, what)?;
    check_write(vm, me, p_cleared, &Value::Bool(true), what)?;
    check_write(vm, me, p_active, &Value::array(Vec::new()), what)?;
    check_write(vm, me, p_emitters, &Value::array(Vec::new()), what)?;
    check_write(vm, me, p_sounds, &Value::array(Vec::new()), what)?;
    check_write(vm, me, p_last_primary, &Value::Object(None), what)?;

    // §2.3 step 4 (hub ruling 2026-12-04-13): non-empty ActiveEmitters stays typed NotRead.
    if active_emitters_has_live_actor(vm, &emitters) {
        return Err(NotYet::not_read(
            "StatusEffectsComponent.ClearAllStatusEffects: non-empty ActiveEmitters actor destroy/TearOff",
            RECORD_STATUS_CLEAR,
        )
        .into());
    }

    // §2.3 step 5 (hub ruling 2026-12-04-13): non-empty ActiveEffectSounds uses HeadlessPresentation stand-in
    // when enabled, else refuses with typed NotRead before any write.
    let mut log_sound_headless = false;
    if !sounds.is_empty() {
        if headless_presentation(vm) {
            log_sound_headless = true;
        } else {
            return Err(NotYet::not_read(
                "StatusEffectsComponent.ClearAllStatusEffects: ActiveEffectSounds audio stop",
                RECORD_STATUS_CLEAR,
            )
            .into());
        }
    }

    // Inspect Owner -> Controller -> WorldInfo -> Game -> GlobalSkillManager without calling GetSkillManager.
    let owner = read_opt_obj(vm, me, "Owner", what)?;
    let mut skill_mgr: Option<(ObjRef, ObjRef)> = None;
    if let Some(o) = owner {
        resident(vm, o)?;
        if is_a(vm, o, "Engine.Pawn")?
            && let Some(controller) = read_obj(vm, o, "Controller", what)?.1
        {
            resident(vm, controller)?;
            if is_a(vm, controller, "WillowGame.WillowPlayerController")? {
                let Some(wi) = resolve_world_info(vm, controller, what)? else {
                    return Err(NotYet::layer_absent("the world's WorldInfo", "ow-world (World::new)", RECORD).into());
                };
                resident(vm, wi)?;
                if let Some(game) = read_obj(vm, wi, "Game", what)?.1 {
                    resident(vm, game)?;
                    if is_a(vm, game, "WillowGame.WillowGameInfo")? {
                        match read_obj(vm, game, "GlobalSkillManager", what)?.1 {
                            None => {
                                return Err(NotYet::not_read(
                                    "StatusEffectsComponent.ClearAllStatusEffects: lazy GlobalSkillManager creation",
                                    RECORD,
                                )
                                .into());
                            }
                            Some(mgr) => {
                                resident(vm, mgr)?;
                                skill_mgr = Some((mgr, controller));
                            }
                        }
                    }
                }
            }
        }
    }

    // §2.3 step 6: preflight non-empty ActiveStatusEffects (`OnDurationEnd`, deduplicated `NotifySkillEvent(41)`,
    // and `ClearDenStats`).
    let mut active_steps = Vec::new();
    let mut den_plan = None;
    if !active.is_empty() {
        let notify_fn = if let Some((mgr, wpc)) = skill_mgr {
            let func_id = match ow_vm::states::find_loaded_event(vm, mgr, "NotifySkillEvent")? {
                Some(Some(f)) if vm.is_bound_unaudited(f) || vm.function(f).is_some_and(|d| d.native_key.is_none()) => f,
                Some(Some(_)) => {
                    return Err(NotYet::not_read(
                        "StatusEffectsComponent.ClearAllStatusEffects: SkillEffectManager.NotifySkillEvent is not bound",
                        RECORD_STATUS_CLEAR,
                    )
                    .into());
                }
                Some(None) => {
                    return Err(bad(
                        what,
                        format!("{} declares no NotifySkillEvent", path_of(vm, mgr)),
                    ));
                }
                None => {
                    return Err(NotYet::not_read(
                        "StatusEffectsComponent.ClearAllStatusEffects: SkillEffectManager.NotifySkillEvent is not loaded",
                        RECORD_STATUS_CLEAR,
                    )
                    .into());
                }
            };
            let dmg_source_zero = match vm.function(func_id).and_then(|f| f.params.get(3).map(|p| p.kind.clone())) {
                Some(kind) => safe_zero_value(vm, &kind, what)?,
                None => Value::Class(None),
            };
            Some((mgr, func_id, wpc, dmg_source_zero))
        } else {
            None
        };

        let mut notified_types: Vec<u8> = Vec::new();
        let mut den_present = [false; 7];

        for elem in &active {
            let Value::Struct(st) = elem else {
                return Err(bad(what, "ActiveStatusEffects element is not a struct"));
            };
            let def = match st.fields.get(def_idx as usize) {
                Some(Value::Object(Some(d))) => *d,
                Some(Value::Object(None)) => {
                    return Err(bad(
                        what,
                        "ActiveStatusEffects element holds None StatusEffectDefinition",
                    ));
                }
                Some(other) => {
                    return Err(bad(
                        what,
                        format!("StatusEffectDefinition holds {}, not an object", other.kind_name()),
                    ));
                }
                None => return Err(bad(what, "StatusEffectDefinition missing from ActiveStatusEffects element")),
            };
            resident(vm, def)?;
            let (_, _, eff_type) = read_byte(vm, def, "StatusEffectType", what)?;
            if (1..=6).contains(&eff_type) {
                den_present[eff_type as usize] = true;
            }

            let on_duration_end = if vm.space.prop(vm.space.heap.get(def)?.class, "OnDurationEnd").is_some() {
                let (p_beh, beh_objs) = read_obj_array(vm, def, "OnDurationEnd", what)?;
                for b in beh_objs.iter().copied().flatten() {
                    resident(vm, b)?;
                }
                if beh_objs.iter().any(Option::is_some) {
                    let beh_val = vm.space.read(def, PropAddr::scalar(p_beh))?.clone();
                    ow_behavior::kernel::run::preflight_run_behaviors_counted(vm, &beh_val, owner, None)?;
                    Some(beh_val)
                } else {
                    None
                }
            } else {
                None
            };

            let notify_skill_event = if let Some((mgr, func_id, wpc, ref dmg_zero)) = notify_fn
                && !notified_types.contains(&eff_type)
            {
                notified_types.push(eff_type);
                let mut args = vec![
                    Value::Byte(41),
                    Value::Object(None),
                    Value::Object(Some(wpc)),
                    dmg_zero.clone(),
                    Value::Object(None),
                    Value::Object(Some(def)),
                ];
                if let Some(decl) = vm.function(func_id) {
                    let trailing: Vec<PropKind> = decl.params.iter().skip(args.len()).map(|p| p.kind.clone()).collect();
                    for kind in trailing {
                        args.push(safe_zero_value(vm, &kind, what)?);
                    }
                }
                vm.check_call(func_id, args.clone()).map_err(|e| match e {
                    VmError::NotYet(_) | VmError::StepLimit | VmError::ServiceBorrowed(_) => e,
                    other => bad(what, format!("SkillEffectManager.NotifySkillEvent call check failed: {other}")),
                })?;
                if crate::skill_event::is_production_notify_skill_event(vm, func_id)? {
                    crate::skill_event::preflight_notify_skill_event(vm, mgr, 41, None, false)?;
                }
                Some((mgr, func_id, args))
            } else {
                None
            };

            active_steps.push(ActiveEffectStep {
                on_duration_end,
                notify_skill_event,
            });
        }

        if let Some(o) = owner
            && is_a(vm, o, "WillowGame.WillowAIPawn")?
        {
            let mut den_stats = Vec::new();
            for t in 1u8..=6u8 {
                if den_present[t as usize] {
                    den_stats.push(translate_status_to_den_stat(t));
                }
            }
            den_plan = preflight_remove_den_stats_for_ai_pawn(vm, o, &den_stats, what)?;
        }
    }

    // §2.3 step 7: write-free preflight of initial LastPrimaryStatusEffect and OwnerTarget.ReactToPrimaryStatusEffect(None).
    // Commit step 5 re-reads live LastPrimaryStatusEffect and OwnerTarget after callbacks run.
    if last_primary.is_some()
        && let Some(target) = owner_target
    {
        let _ = prepare_react_to_primary_status_effect(vm, target, what)?;
    }

    Ok(ClearAllStatusEffectsPlan {
        comp: me,
        owner,
        p_ongoing,
        refilled,
        p_cleared,
        p_active,
        clear_active: !active.is_empty(),
        p_emitters,
        clear_emitters: !emitters.is_empty(),
        p_sounds,
        clear_sounds: !sounds.is_empty(),
        log_sound_headless,
        p_last_primary,
        active_steps,
        den_plan,
    })
}

fn live_den_stats_from_active_status_effects(vm: &Vm, comp: ObjRef, what: &str) -> Result<Vec<u8>, VmError> {
    let (_, active_sid, active) = read_struct_array(vm, comp, "ActiveStatusEffects", what)?;
    let active_layout = vm
        .space
        .classes
        .struct_layout(active_sid)
        .ok_or_else(|| bad(what, "ActiveStatusEffects element struct has no layout"))?;
    let def_name = vm
        .space
        .names
        .find("StatusEffectDefinition")
        .ok_or_else(|| bad(what, "ActiveStatusEffects element declares no StatusEffectDefinition"))?;
    let (def_idx, def_decl) = active_layout
        .field(def_name)
        .ok_or_else(|| bad(what, "ActiveStatusEffects element declares no StatusEffectDefinition"))?;
    if !matches!(def_decl.kind, PropKind::Object { .. }) || def_decl.array_dim != 1 {
        return Err(bad(
            what,
            "ActiveStatusEffects.StatusEffectDefinition is not declared as a scalar object",
        ));
    }
    let mut present = [false; 7];
    for elem in &active {
        let Value::Struct(st) = elem else {
            return Err(bad(what, "ActiveStatusEffects element is not a struct"));
        };
        let def_opt = match st.fields.get(def_idx as usize) {
            Some(Value::Object(o)) => *o,
            Some(other) => {
                return Err(bad(
                    what,
                    format!("StatusEffectDefinition holds {}, not an object", other.kind_name()),
                ));
            }
            None => return Err(bad(what, "StatusEffectDefinition missing from ActiveStatusEffects element")),
        };
        let Some(def) = def_opt else {
            continue;
        };
        resident(vm, def)?;
        let (_, _, eff_type) = read_byte(vm, def, "StatusEffectType", what)?;
        if (1..=6).contains(&eff_type) {
            present[eff_type as usize] = true;
        }
    }
    let mut den_stats = Vec::new();
    for t in 1u8..=6u8 {
        if present[t as usize] {
            den_stats.push(translate_status_to_den_stat(t));
        }
    }
    Ok(den_stats)
}

/// Commits a preflighted [`ClearAllStatusEffectsPlan`] in `#835` §2.1 / §2.3 order.
pub(crate) fn commit_clear_all_status_effects(
    vm: &mut Vm,
    plan: ClearAllStatusEffectsPlan,
) -> Result<(), VmError> {
    const WHAT: &str = "StatusEffectsComponent.ClearAllStatusEffects";
    // Commit step 1 (§2.3): audio teardown before OnDurationEnd.
    if plan.clear_sounds {
        if plan.log_sound_headless {
            vm.log.push(CLEAR_STATUS_SOUNDS_HEADLESS_LINE.to_string());
        }
        vm.space
            .write(plan.comp, PropAddr::scalar(plan.p_sounds), Value::array(Vec::new()))?;
    }
    // Commit step 2: OnDurationEnd behaviors and deduplicated NotifySkillEvent(41).
    for step in plan.active_steps {
        if let Some(behaviors) = step.on_duration_end {
            ow_behavior::kernel::run::run_behaviors_counted(vm, &behaviors, plan.owner, None)?;
        }
        if let Some((mgr, func_id, args)) = step.notify_skill_event {
            vm.call(func_id, Some(mgr), args)?;
        }
    }
    // Commit step 3 (§2.1 step 5): check live Owner first, and derive live ClearDenStats from post-callback
    // ActiveStatusEffects only when the component has a live AI owner (not gated on the initial plan, so effects
    // added or removed by earlier callbacks—including across pawns during ResetAI—properly decrement den stats before
    // step 4 clears the array, while player-owned and ownerless components skip den-specific definition reads).
    let live_owner = read_opt_obj(vm, plan.comp, "Owner", WHAT)?;
    if let Some(o) = live_owner
        && is_a(vm, o, "WillowGame.WillowAIPawn")?
    {
        let live_den_stats = live_den_stats_from_active_status_effects(vm, plan.comp, WHAT)?;
        if !live_den_stats.is_empty() {
            resident(vm, o)?;
            if let Some(live_den_plan) = preflight_remove_den_stats_for_ai_pawn(vm, o, &live_den_stats, WHAT)? {
                commit_remove_den_stats(vm, live_den_plan, WHAT)?;
            }
        }
    }
    // Commit step 4 (§2.1 steps 6–7): reset OngoingEffects (7 zeroed structs), clear any live non-empty
    // ActiveStatusEffects / ActiveEmitters / ActiveEffectSounds arrays (including entries added by callbacks),
    // and set bStatusEffectsCleared := true.
    vm.space
        .write(plan.comp, PropAddr::scalar(plan.p_ongoing), plan.refilled)?;
    if plan.clear_active || !read_any_array(vm, plan.comp, "ActiveStatusEffects", WHAT)?.1.is_empty() {
        vm.space
            .write(plan.comp, PropAddr::scalar(plan.p_active), Value::array(Vec::new()))?;
    }
    if plan.clear_emitters || !read_any_array(vm, plan.comp, "ActiveEmitters", WHAT)?.1.is_empty() {
        vm.space
            .write(plan.comp, PropAddr::scalar(plan.p_emitters), Value::array(Vec::new()))?;
    }
    if plan.clear_sounds || !read_any_array(vm, plan.comp, "ActiveEffectSounds", WHAT)?.1.is_empty() {
        vm.space
            .write(plan.comp, PropAddr::scalar(plan.p_sounds), Value::array(Vec::new()))?;
    }
    vm.space
        .write(plan.comp, PropAddr::scalar(plan.p_cleared), Value::Bool(true))?;
    // Commit step 5 (§2.1 step 8): read live LastPrimaryStatusEffect and resolve live OwnerTarget after callbacks.
    let (_, live_last_primary) = read_obj(vm, plan.comp, "LastPrimaryStatusEffect", WHAT)?;
    if live_last_primary.is_some() {
        let live_owner_target = read_opt_interface_or_obj(vm, plan.comp, "OwnerTarget", WHAT)?;
        let react_call = match live_owner_target {
            Some(target) => Some((target, prepare_react_to_primary_status_effect(vm, target, WHAT)?)),
            None => None,
        };
        vm.space
            .write(plan.comp, PropAddr::scalar(plan.p_last_primary), Value::Object(None))?;
        if let Some((target, (func_id, args))) = react_call {
            vm.call(func_id, Some(target), args)?;
        }
    }
    Ok(())
}

fn clear_all_status_effects(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "StatusEffectsComponent.ClearAllStatusEffects";
    let me = this(c, WHAT)?;
    resident(c.vm, me)?;
    let _fade_out = opt_bool_arg(c, 0, false, WHAT)?;
    let plan = preflight_clear_all_status_effects(c.vm, me, WHAT)?;
    let entry_marks = marks(c.vm);
    match commit_clear_all_status_effects(c.vm, plan) {
        Ok(()) => Ok(Value::None),
        Err(e) if marks(c.vm) != entry_marks => Err(ow_world::pools::after_partial_writes(e)),
        Err(e) => Err(e),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// §5.3 WillowPlayerController.ClearPostProcessOverlayQueue(int IndexToKeep)
// ---------------------------------------------------------------------------------------------------------------

fn clear_post_process_overlay_queue(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPlayerController.ClearPostProcessOverlayQueue";
    let me = this(c, WHAT)?;
    resident(c.vm, me)?;
    let index_to_keep = req_int_arg(c, 0, WHAT)?;
    let (prop, _, mut items) = read_struct_array(c.vm, me, "PostProcessOverlayList", WHAT)?;

    if index_to_keep < 0 {
        items.clear();
    } else {
        let keep = index_to_keep as usize;
        if keep > 0 && keep < items.len() {
            items.drain(0..keep);
        }
        if items.len() > 1 {
            items.truncate(1);
        }
    }

    let next = Value::array(items);
    check_write(c.vm, me, prop, &next, WHAT)?;
    c.vm.space.write(me, PropAddr::scalar(prop), next)?;
    Ok(Value::None)
}

// ---------------------------------------------------------------------------------------------------------------
// §5.4 WillowPlayerController.PlayCameraAnim / StopCameraAnim
// ---------------------------------------------------------------------------------------------------------------

fn camera_anim_noop(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPlayerController.PlayCameraAnim / StopCameraAnim";
    let me = this(c, WHAT)?;
    resident(c.vm, me)?;
    let (_, player) = read_obj(c.vm, me, "CameraAnimPlayer", WHAT)?;
    if player.is_none() {
        return Ok(Value::None);
    }
    Err(NotYet::not_read(
        "WillowPlayerController.PlayCameraAnim / StopCameraAnim: active CameraAnimPlayer",
        RECORD,
    )
    .into())
}

// ---------------------------------------------------------------------------------------------------------------
// §5.5 Controller.IsLocalController / PlayerController.IsLocalController
// ---------------------------------------------------------------------------------------------------------------

fn is_local_controller(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "Controller.IsLocalController";
    let me = this(c, WHAT)?;
    resident(c.vm, me)?;
    if !is_a(c.vm, me, "Engine.PlayerController")? {
        return Ok(Value::Bool(true));
    }
    let Some(world) = resolve_world_info(c.vm, me, WHAT)? else {
        return Err(NotYet::layer_absent("the world's WorldInfo", "ow-world (World::new)", RECORD).into());
    };
    resident(c.vm, world)?;
    if net_mode_matches(c.vm, world, "NM_Standalone", WHAT)? {
        return Ok(Value::Bool(true));
    }
    Ok(Value::Bool(ow_world::world::is_local_player(c.vm, me)?))
}

// ---------------------------------------------------------------------------------------------------------------
// §5.6 WillowPawn.StopSounds()
// ---------------------------------------------------------------------------------------------------------------

fn stop_sounds(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPawn.StopSounds";
    let me = this(c, WHAT)?;
    resident(c.vm, me)?;
    let (_, comps) = read_obj_array(c.vm, me, "Components", WHAT)?;
    let mut has_ak = false;
    for comp in comps.into_iter().flatten() {
        resident(c.vm, comp)?;
        if class_named_in_chain(c.vm, comp, "AkComponent")? {
            has_ak = true;
        }
    }
    if !has_ak {
        return Ok(Value::None);
    }
    if headless_presentation(c.vm) {
        c.vm.log.push(STOP_SOUNDS_HEADLESS_LINE.to_string());
        record_presentation_event(c.vm, OffPresentationEvent::StopSounds { pawn: me });
        return Ok(Value::None);
    }
    Err(NotYet::not_ported("WillowPawn.StopSounds: AkComponent audio stop", RECORD).into())
}

// ---------------------------------------------------------------------------------------------------------------
// §5.7 Actor.SetCollision(optional bNewColActors, optional bNewBlockActors, optional bNewIgnoreEncroachers)
// ---------------------------------------------------------------------------------------------------------------

fn set_collision(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "Actor.SetCollision";
    let me = this(c, WHAT)?;
    resident(c.vm, me)?;
    let (_, cur_col) = read_bool(c.vm, me, "bCollideActors", WHAT)?;
    let (_, cur_block) = read_bool(c.vm, me, "bBlockActors", WHAT)?;
    let (_, cur_ignore) = read_bool(c.vm, me, "bIgnoreEncroachers", WHAT)?;

    let new_col = opt_bool_arg(c, 0, cur_col, WHAT)?;
    let new_block = opt_bool_arg(c, 1, cur_block, WHAT)?;
    let new_ignore = opt_bool_arg(c, 2, cur_ignore, WHAT)?;

    let Some(plan) = crate::default_physics::plan_set_collision(c.vm, me, new_col, new_block, new_ignore)? else {
        return Ok(Value::None);
    };

    let entry = marks(c.vm);
    let code_loads = c.vm.class_code_loads();
    match crate::default_physics::commit_set_collision(c.vm, me, &plan) {
        Ok(()) => Ok(Value::None),
        Err(e) if marks(c.vm) != entry || c.vm.class_code_loads() != code_loads => {
            Err(ow_world::pools::after_partial_writes(e))
        }
        Err(e) => Err(e),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// §5.8 Controller.IsUsingVehicleEx(bool bCheckDrivenVehicle, out Vehicle)
// ---------------------------------------------------------------------------------------------------------------

fn is_using_vehicle_ex(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "Controller.IsUsingVehicleEx";
    let me = this(c, WHAT)?;
    resident(c.vm, me)?;
    let (_, pawn) = read_obj(c.vm, me, "Pawn", WHAT)?;

    if !c.has(0) {
        return Err(bad(WHAT, "missing bCheckDrivenVehicle argument"));
    }
    let check_driven = match c.arg(0)? {
        Value::Bool(b) => *b,
        Value::Byte(b) => *b != 0,
        other => {
            return Err(bad(
                WHAT,
                format!("argument 0 holds {}, not a bool", other.kind_name()),
            ));
        }
    };

    let out_param = c
        .vm
        .function(c.function)
        .and_then(|f| f.params.get(1))
        .ok_or_else(|| bad(WHAT, "function declares no out Vehicle parameter at index 1"))?;
    if !out_param.is_out() || !matches!(out_param.kind, PropKind::Object { .. }) || out_param.array_dim != 1 {
        return Err(bad(
            WHAT,
            "parameter 1 (Vehicle) must be declared as a scalar out object",
        ));
    }

    c.check_out(1, &Value::Object(None))
        .map_err(|e| bad(WHAT, format!("out Vehicle check failed: {e}")))?;

    let Some(p) = pawn else {
        c.set_out(1, Value::Object(None))?;
        return Ok(Value::Bool(false));
    };

    resident(c.vm, p)?;
    if is_a(c.vm, p, "Engine.Vehicle")? || !is_a(c.vm, p, "Engine.Pawn")? {
        return Err(NotYet::not_read(
            "Controller.IsUsingVehicleEx: vehicle pawn or DrivenVehicle",
            RECORD,
        )
        .into());
    }
    if check_driven {
        let (_, driven) = read_obj(c.vm, p, "DrivenVehicle", WHAT)?;
        if driven.is_some() {
            return Err(NotYet::not_read(
                "Controller.IsUsingVehicleEx: vehicle pawn or DrivenVehicle",
                RECORD,
            )
            .into());
        }
    }
    c.set_out(1, Value::Object(None))?;
    Ok(Value::Bool(false))
}

// ---------------------------------------------------------------------------------------------------------------
// §5.9 Pawn.TermRagdoll()
// ---------------------------------------------------------------------------------------------------------------

fn term_ragdoll(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "Pawn.TermRagdoll";
    let me = this(c, WHAT)?;
    resident(c.vm, me)?;
    let (_, deleted) = read_bool(c.vm, me, "bDeleteMe", WHAT)?;
    let (_, mesh) = read_obj(c.vm, me, "Mesh", WHAT)?;
    let (_, col) = read_obj(c.vm, me, "CollisionComponent", WHAT)?;
    if deleted || mesh.is_none() || mesh != col {
        return Ok(Value::Bool(false));
    }
    Err(NotYet::not_read("Pawn.TermRagdoll: active PhysicsAssetInstance teardown", RECORD).into())
}

// ---------------------------------------------------------------------------------------------------------------
// §5.10 Actor.SetLocation / WillowPlayerController.NoFailSetPawnLocation
// ---------------------------------------------------------------------------------------------------------------

const PHYS_INTERPOLATING: u8 = 7;

fn vector_xyz(vm: &Vm, v: &Value, expected: StructId, what: &str) -> Result<[f32; 3], VmError> {
    let Value::Struct(st) = v else {
        return Err(bad(what, format!("expected a Vector struct, got {}", v.kind_name())));
    };
    if st.ty != expected {
        return Err(bad(what, "argument struct type does not match Location's Vector struct"));
    }
    let layout = vm
        .space
        .classes
        .struct_layout(st.ty)
        .ok_or_else(|| bad(what, "Vector struct has no layout"))?;
    let mut out = [0.0f32; 3];
    for (i, axis) in ["X", "Y", "Z"].iter().enumerate() {
        let name = vm
            .space
            .names
            .find(axis)
            .ok_or_else(|| bad(what, format!("Vector declares no {axis}")))?;
        let (idx, decl) = layout
            .field(name)
            .ok_or_else(|| bad(what, format!("Vector declares no {axis}")))?;
        if !matches!(decl.kind, PropKind::Float) || decl.array_dim != 1 {
            return Err(bad(what, format!("Vector.{axis} is not a scalar float")));
        }
        match st.fields.get(idx as usize) {
            Some(Value::Float(f)) if f.is_finite() => out[i] = *f,
            Some(Value::Float(_)) => return Err(bad(what, format!("Vector.{axis} is not finite"))),
            _ => return Err(bad(what, format!("Vector.{axis} is not a float"))),
        }
    }
    Ok(out)
}

fn build_vector(vm: &Vm, sid: StructId, xyz: [f32; 3], what: &str) -> Result<Value, VmError> {
    if !xyz.iter().all(|f| f.is_finite()) {
        return Err(bad(what, "computed Vector component is not finite"));
    }
    let layout = vm
        .space
        .classes
        .struct_layout(sid)
        .ok_or_else(|| bad(what, "Vector struct has no layout"))?;
    let Value::Struct(st) = vm.space.classes.zero_value(&PropKind::Struct(sid)) else {
        return Err(bad(what, "Vector struct zero value is not a struct"));
    };
    let mut fields = st.fields.clone();
    for (i, axis) in ["X", "Y", "Z"].iter().enumerate() {
        let name = vm
            .space
            .names
            .find(axis)
            .ok_or_else(|| bad(what, format!("Vector declares no {axis}")))?;
        let (idx, decl) = layout
            .field(name)
            .ok_or_else(|| bad(what, format!("Vector declares no {axis}")))?;
        if !matches!(decl.kind, PropKind::Float) || decl.array_dim != 1 {
            return Err(bad(what, format!("Vector.{axis} is not a scalar float")));
        }
        let slot = fields
            .get_mut(idx as usize)
            .ok_or_else(|| bad(what, format!("Vector.{axis} index out of bounds")))?;
        *slot = Value::Float(xyz[i]);
    }
    Ok(Value::structure(sid, fields))
}

fn physics_is_interpolating(vm: &Vm, decl: &PropertyDecl, mode: u8, what: &str) -> Result<bool, VmError> {
    let PropKind::Byte { enum_: Some(eid) } = decl.kind else {
        return Ok(mode == PHYS_INTERPOLATING);
    };
    let layout = vm
        .space
        .classes
        .enum_layout(eid)
        .ok_or_else(|| bad(what, "Physics enum has no layout"))?;
    let Some(name_id) = layout.values().get(mode as usize) else {
        return Err(bad(what, format!("Physics byte {mode} is out of enum range")));
    };
    Ok(vm.space.names.text(*name_id).eq_ignore_ascii_case("PHYS_Interpolating"))
}

/// `Actor.IsEncroacher()` (`NATIVE_SHIELD_PENETRATION_AND_SETLOCATION.md` §3.1): requires `bCollideActors` AND
/// (`PHYS_RigidBody` || `PHYS_Interpolating` || `bCollideAsEncroacher`). A `PHYS_RigidBody` or `PHYS_Interpolating`
/// actor with `bCollideActors` clear is a non-encroacher (taking the external-relocation early exit).
pub(crate) fn is_encroacher(
    vm: &Vm,
    b_collide_actors: bool,
    b_collide_as_encroacher: bool,
    phys_decl: &PropertyDecl,
    phys_byte: u8,
    what: &str,
) -> Result<bool, VmError> {
    let rigid_or_interp = physics_is_rigid_or_interpolating(vm, phys_decl, phys_byte, what)?;
    Ok(b_collide_actors && (rigid_or_interp || b_collide_as_encroacher))
}

#[derive(Default)]
struct FarMovePlan {
    writes: Vec<(ObjRef, PropId, Value)>,
    /// Locations already scheduled as written in commit order; ancestors are NOT present while their
    /// `Attached` children run, matching UE3 `FarMoveActor`'s order (`NATIVE_SHIELD_PENETRATION_AND_SETLOCATION.md` §3.1).
    committed_locs: DetMap<ObjRef, [f32; 3]>,
    visited: DetSet<ObjRef>,
    used_headless_teleport: bool,
}

enum FarMoveFrame {
    Enter {
        actor: ObjRef,
        dest_override: Option<Value>,
        delta: [f32; 3],
        is_attached: bool,
    },
    Exit {
        actor: ObjRef,
        p_loc: PropId,
        dest_val: Value,
        dest_xyz: [f32; 3],
        eligible_rel: Option<(ObjRef, PropId, StructId)>,
    },
}

#[allow(clippy::too_many_arguments)]
fn plan_far_move(
    vm: &Vm,
    target: ObjRef,
    new_loc: Value,
    no_check: bool,
    can_headless_teleport: bool,
    has_geometry: bool,
    world_begun: bool,
    what: &str,
    plan: &mut FarMovePlan,
) -> Result<bool, VmError> {
    let mut stack = vec![FarMoveFrame::Enter {
        actor: target,
        dest_override: Some(new_loc),
        delta: [0.0; 3],
        is_attached: false,
    }];
    let mut root_moved = false;

    while let Some(frame) = stack.pop() {
        match frame {
            FarMoveFrame::Enter { actor, dest_override, delta, is_attached } => {
                resident(vm, actor)?;
                if !plan.visited.insert(actor) {
                    return Err(bad(what, "Attached hierarchy contains a cycle or duplicate actor"));
                }

                // Full `#831` §3.2 preflight (write-free, load-free, before any refusal or write).
                let (_, b_static) = read_bool(vm, actor, "bStatic", what)?;
                let (_, b_movable) = read_bool(vm, actor, "bMovable", what)?;
                // Attached children exit immediately when static/immovable after play began, before
                // reading `Location` or other movement fields (preserving top-level `!is_attached`
                // preflight order unchanged).
                if is_attached && (b_static || !b_movable) && world_begun {
                    continue;
                }

                let (_, b_collide_world) = read_bool(vm, actor, "bCollideWorld", what)?;
                let (_, b_collide_placing) = read_bool(vm, actor, "bCollideWhenPlacing", what)?;
                let (_, _b_collide_complex) = read_bool(vm, actor, "bCollideComplex", what)?;
                let (_, b_collide_actors) = read_bool(vm, actor, "bCollideActors", what)?;
                let (_, b_no_encroach) = read_bool(vm, actor, "bNoEncroachCheck", what)?;
                let (_, b_collide_as_encroacher) = read_bool(vm, actor, "bCollideAsEncroacher", what)?;
                let (p_teleported, _) = read_bool(vm, actor, "bJustTeleported", what)?;
                let (_, phys_decl, phys_byte) = read_byte(vm, actor, "Physics", what)?;
                // Validate Physics enum range and compute the `#831` §3.1 encroacher predicate
                // (`bCollideActors && (PHYS_RigidBody || PHYS_Interpolating || bCollideAsEncroacher)`).
                let _encroacher =
                    is_encroacher(vm, b_collide_actors, b_collide_as_encroacher, &phys_decl, phys_byte, what)?;
                let (p_loc, loc_sid, old_loc) = read_struct(vm, actor, "Location", what)?;
                let (_, base) = read_obj(vm, actor, "Base", what)?;
                let (_, attached) = read_obj_array(vm, actor, "Attached", what)?;
                let (_, touching) = read_obj_array(vm, actor, "Touching", what)?;

                let old_xyz = vector_xyz(vm, &old_loc, loc_sid, what)?;

                let (dest_val, dest_xyz, move_delta) = match dest_override {
                    Some(v) => {
                        let d_xyz = vector_xyz(vm, &v, loc_sid, what)?;
                        if (b_static || !b_movable) && world_begun {
                            return Ok(false);
                        }
                        let d = [d_xyz[0] - old_xyz[0], d_xyz[1] - old_xyz[1], d_xyz[2] - old_xyz[2]];
                        if !d.iter().all(|f| f.is_finite()) {
                            return Err(bad(what, "move delta is not finite"));
                        }
                        (v, d_xyz, d)
                    }
                    None => {
                        let d_xyz = [old_xyz[0] + delta[0], old_xyz[1] + delta[1], old_xyz[2] + delta[2]];
                        let v = build_vector(vm, loc_sid, d_xyz, what)?;
                        let child_delta = [d_xyz[0] - old_xyz[0], d_xyz[1] - old_xyz[1], d_xyz[2] - old_xyz[2]];
                        if !child_delta.iter().all(|f| f.is_finite()) {
                            return Err(bad(what, "move delta is not finite"));
                        }
                        (v, d_xyz, child_delta)
                    }
                };

                let refusal_record = if no_check { RECORD } else { RECORD_SET_LOCATION };
                if !is_attached && base.is_some() {
                    return Err(NotYet::not_read(format!("{what}: unbasing actor with Base"), refusal_record).into());
                }
                if !touching.is_empty() {
                    return Err(NotYet::not_read(SET_LOCATION_UNTOUCH_NOT_READ, RECORD_SET_LOCATION).into());
                }

                if !no_check {
                    // `Actor.SetLocation` (`NATIVE_SHIELD_PENETRATION_AND_SETLOCATION.md` §3.2):
                    // Partition worlds strictly by whether level geometry is held (`!has_geometry` covers BOTH
                    // `collision_model == None` and `Some(NoLevel)` where `holds_no_geometry() == true`).
                    if !has_geometry {
                        if can_headless_teleport {
                            plan.used_headless_teleport = true;
                        } else {
                            return Err(NotYet::not_read(
                                if b_collide_actors {
                                    SET_LOCATION_TOUCH_AND_ZONE_NOT_READ
                                } else {
                                    SET_LOCATION_ZONE_NOT_READ
                                },
                                RECORD_SET_LOCATION,
                            )
                            .into());
                        }
                    } else {
                        // Level geometry is held (`holds_no_geometry() == false`): headless teleport NEVER applies.
                        let is_client = match resolve_world_info(vm, actor, what)? {
                            Some(wi) => {
                                resident(vm, wi)?;
                                if vm.space.prop(vm.space.heap.get(wi)?.class, "NetMode").is_some() {
                                    net_mode_matches(vm, wi, "NM_Client", what)?
                                } else {
                                    false
                                }
                            }
                            None => false,
                        };
                        let world_placement = b_collide_world || (b_collide_placing && !is_client);
                        let candidate_loc = if world_placement {
                            match ow_world::placement::spot_search_live(vm, actor, &dest_val)? {
                                None => return Ok(false),
                                Some(adjusted) => adjusted,
                            }
                        } else {
                            dest_val
                        };
                        if b_collide_actors && !b_no_encroach {
                            let (_, _, cur_rot) = read_struct(vm, actor, "Rotation", what)?;
                            ow_world::placement::encroachment::check(vm, actor, &candidate_loc, &cur_rot)?;
                        }
                        // Write-free refusal boundary before `FindTouchingActors` / `SetZone` (even if `FindSpot`
                        // succeeded at an adjusted destination `L`, `Location` and `bJustTeleported` stay unchanged).
                        return Err(NotYet::not_read(
                            if b_collide_actors {
                                SET_LOCATION_TOUCH_AND_ZONE_NOT_READ
                            } else {
                                SET_LOCATION_ZONE_NOT_READ
                            },
                            RECORD_SET_LOCATION,
                        )
                        .into());
                    }
                } else if b_collide_actors {
                    // `NoFailSetPawnLocation` (`#827` §5.10): skips spot search & encroachment; touch update requires
                    // `HeadlessNoGeometryTeleport` on a no-geometry world.
                    if can_headless_teleport {
                        plan.used_headless_teleport = true;
                    } else {
                        return Err(NotYet::not_read(
                            "WillowPlayerController.NoFailSetPawnLocation: collision touch update",
                            RECORD,
                        )
                        .into());
                    }
                }

                // Validate eligible attached-move fields before scheduling writes (`Base != None && !bHardAttach &&
                // Physics != PHYS_Interpolating && BaseSkelComponent == None`).
                let eligible_rel = if is_attached && let Some(base_ref) = base {
                    let (_, b_hard_attach) = read_bool(vm, actor, "bHardAttach", what)?;
                    let (_, base_skel) = read_obj(vm, actor, "BaseSkelComponent", what)?;
                    let phys_interp = physics_is_interpolating(vm, &phys_decl, phys_byte, what)?;
                    if !b_hard_attach && !phys_interp && base_skel.is_none() {
                        let (p_rel, rel_sid, _) = read_struct(vm, actor, "RelativeLocation", what)?;
                        Some((base_ref, p_rel, rel_sid))
                    } else {
                        None
                    }
                } else {
                    None
                };

                check_write(vm, actor, p_teleported, &Value::Bool(true), what)?;
                check_write(vm, actor, p_loc, &dest_val, what)?;

                // Commit order (`NATIVE_SHIELD_PENETRATION_AND_SETLOCATION.md` §3.1):
                // 1. Mark `bJustTeleported = true`.
                plan.writes.push((actor, p_teleported, Value::Bool(true)));
                if !is_attached {
                    root_moved = true;
                }

                // 2. Schedule post-order `Exit` (writes this actor's `Location` and eligible `RelativeLocation`)
                //    after all non-`None` `Attached` children finish moving in forward array order.
                stack.push(FarMoveFrame::Exit { actor, p_loc, dest_val, dest_xyz, eligible_rel });
                for child in attached.into_iter().flatten().rev() {
                    stack.push(FarMoveFrame::Enter {
                        actor: child,
                        dest_override: None,
                        delta: move_delta,
                        is_attached: true,
                    });
                }
            }
            FarMoveFrame::Exit { actor, p_loc, dest_val, dest_xyz, eligible_rel } => {
                // 3. Write this actor's `Location` and record it in `committed_locs`.
                plan.writes.push((actor, p_loc, dest_val));
                plan.committed_locs.insert(actor, dest_xyz);

                // 4. For an eligible attached move (`Base != None && !bHardAttach && Physics != PHYS_Interpolating &&
                //    BaseSkelComponent == None`), recompute `RelativeLocation := Location - Base.Location` after
                //    writing this child's `Location`. Because attached children exit before their parent writes its own
                //    `Location`, a child based on its parent observes the parent's pre-move `Location`, while a sibling
                //    based on an earlier moved sibling observes that sibling's updated `Location` in `committed_locs`.
                if let Some((base_ref, p_rel, rel_sid)) = eligible_rel {
                    resident(vm, base_ref)?;
                    let base_xyz = if let Some(&committed) = plan.committed_locs.get(&base_ref) {
                        committed
                    } else {
                        let (_, base_loc_sid, base_loc_val) = read_struct(vm, base_ref, "Location", what)?;
                        vector_xyz(vm, &base_loc_val, base_loc_sid, what)?
                    };
                    let rel_xyz = [
                        dest_xyz[0] - base_xyz[0],
                        dest_xyz[1] - base_xyz[1],
                        dest_xyz[2] - base_xyz[2],
                    ];
                    let rel_val = build_vector(vm, rel_sid, rel_xyz, what)?;
                    check_write(vm, actor, p_rel, &rel_val, what)?;
                    plan.writes.push((actor, p_rel, rel_val));
                }
            }
        }
    }

    Ok(root_moved)
}

fn far_move(vm: &mut Vm, target: ObjRef, new_loc: Value, no_check: bool, what: &str) -> Result<bool, VmError> {
    let model = ow_world::placement::collision_model(vm)?;
    let has_geometry = matches!(model.as_deref(), Some(m) if !m.holds_no_geometry());
    let can_headless_teleport =
        vm.parity == ParityMode::Off && !has_geometry && vm.service::<HeadlessNoGeometryTeleport>().is_some();
    let world_begun = world_begun_play(vm)?;
    let mut plan = FarMovePlan::default();

    let moved = plan_far_move(
        vm,
        target,
        new_loc,
        no_check,
        can_headless_teleport,
        has_geometry,
        world_begun,
        what,
        &mut plan,
    )?;
    if !moved {
        return Ok(false);
    }

    if plan.used_headless_teleport {
        let line = if no_check {
            NO_FAIL_TELEPORT_HEADLESS_LINE
        } else {
            SET_LOCATION_HEADLESS_LINE
        };
        vm.log.push(line.to_string());
    }
    for (obj, prop, val) in plan.writes {
        vm.space.write(obj, PropAddr::scalar(prop), val)?;
    }
    Ok(true)
}

fn set_location(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "Actor.SetLocation";
    let me = this(c, WHAT)?;
    if !c.has(0) {
        return Err(bad(WHAT, "missing NewLocation argument"));
    }
    let new_loc = c.arg(0)?.clone();
    Ok(Value::Bool(far_move(c.vm, me, new_loc, false, WHAT)?))
}

fn no_fail_set_pawn_location(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPlayerController.NoFailSetPawnLocation";
    let me = this(c, WHAT)?;
    resident(c.vm, me)?;
    if !c.has(0) {
        return Err(bad(WHAT, "missing Pawn argument"));
    }
    let pawn = match c.arg(0)? {
        Value::Object(p) => *p,
        other => {
            return Err(bad(
                WHAT,
                format!("argument 0 holds {}, not an object", other.kind_name()),
            ));
        }
    };
    let Some(p) = pawn else {
        return Ok(Value::Bool(false));
    };
    if !c.has(1) {
        return Err(bad(WHAT, "missing Loc argument"));
    }
    let new_loc = c.arg(1)?.clone();
    Ok(Value::Bool(far_move(c.vm, p, new_loc, true, WHAT)?))
}

// ---------------------------------------------------------------------------------------------------------------
// §5.11 Actor.SetRotation(Rotator NewRotation)
// ---------------------------------------------------------------------------------------------------------------

fn rotator_components(vm: &Vm, v: &Value, expected: StructId, what: &str) -> Result<[i32; 3], VmError> {
    let Value::Struct(st) = v else {
        return Err(bad(what, format!("expected a Rotator struct, got {}", v.kind_name())));
    };
    if st.ty != expected {
        return Err(bad(what, "argument struct type does not match Rotation's Rotator struct"));
    }
    let layout = vm
        .space
        .classes
        .struct_layout(st.ty)
        .ok_or_else(|| bad(what, "Rotator struct has no layout"))?;
    let mut out = [0i32; 3];
    for (i, field) in ["Pitch", "Yaw", "Roll"].iter().enumerate() {
        let name = vm
            .space
            .names
            .find(field)
            .ok_or_else(|| bad(what, format!("Rotator declares no {field}")))?;
        let (idx, decl) = layout
            .field(name)
            .ok_or_else(|| bad(what, format!("Rotator declares no {field}")))?;
        if !matches!(decl.kind, PropKind::Int) || decl.array_dim != 1 {
            return Err(bad(what, format!("Rotator.{field} is not a scalar int")));
        }
        match st.fields.get(idx as usize) {
            Some(Value::Int(n)) => out[i] = *n,
            _ => return Err(bad(what, format!("Rotator.{field} is not an int"))),
        }
    }
    Ok(out)
}

fn physics_is_rigid_or_interpolating(vm: &Vm, decl: &PropertyDecl, mode: u8, what: &str) -> Result<bool, VmError> {
    let PropKind::Byte { enum_: Some(eid) } = decl.kind else {
        // Without a declared enum, only 0 (PHYS_None) is known not to be rigid-body / interpolating.
        return Ok(mode != 0);
    };
    let layout = vm
        .space
        .classes
        .enum_layout(eid)
        .ok_or_else(|| bad(what, "Physics enum has no layout"))?;
    let Some(name_id) = layout.values().get(mode as usize) else {
        return Err(bad(what, format!("Physics byte {mode} is out of enum range")));
    };
    let text = vm.space.names.text(*name_id);
    Ok(text.eq_ignore_ascii_case("PHYS_RigidBody") || text.eq_ignore_ascii_case("PHYS_Interpolating"))
}

/// Write-free preflight result for `Actor.SetRotation(NewRotation)` (shared with `crate::stance` ST2).
pub(crate) enum SetRotationPlan {
    /// Rejected by `bDeleteMe` or `(bStatic || !bMovable)` after `world_begun_play`: returns `false`, zero writes.
    Rejected,
    /// Equal rotation with `!bAlwaysEncroachCheck`: returns `true`, zero writes (short-circuits attachment/collision).
    Unchanged,
    /// Applies `new_rot` to `actor.Rotation` (logging `SET_ROTATION_HEADLESS_LINE` when `log_teleport` is set).
    Write {
        actor: ObjRef,
        prop: PropId,
        new_rot: Value,
        log_teleport: bool,
    },
}

/// Write-free preflight of `Actor.SetRotation(NewRotation)` shared by `Actor.SetRotation` and `crate::stance` (ST2).
/// Caller checks `actor` residency first so caller-specific residency boundaries stay intact.
pub(crate) fn plan_set_rotation(vm: &Vm, actor: ObjRef, new_rot: Value) -> Result<SetRotationPlan, VmError> {
    const WHAT: &str = "Actor.SetRotation";
    let check_unskipped = |field: &str| -> Result<(), VmError> {
        let (p, _) = prop_decl(vm, actor, field, WHAT)?;
        if vm.defs.is_skipped_or_inherited(&vm.space, actor, p) {
            return Err(NotYet::not_read(
                format!("{WHAT}: {}.{field} was skipped on decode (tainted default)", path_of(vm, actor)),
                RECORD,
            )
            .into());
        }
        Ok(())
    };
    check_unskipped("bDeleteMe")?;
    let (_, b_delete_me) = read_bool(vm, actor, "bDeleteMe", WHAT)?;
    check_unskipped("bStatic")?;
    let (_, b_static) = read_bool(vm, actor, "bStatic", WHAT)?;
    check_unskipped("bMovable")?;
    let (_, b_movable) = read_bool(vm, actor, "bMovable", WHAT)?;
    check_unskipped("bAlwaysEncroachCheck")?;
    let (_, b_always_encroach) = read_bool(vm, actor, "bAlwaysEncroachCheck", WHAT)?;
    check_unskipped("bCollideActors")?;
    let (_, b_collide_actors) = read_bool(vm, actor, "bCollideActors", WHAT)?;
    check_unskipped("bCollideAsEncroacher")?;
    let (_, b_collide_encroacher) = read_bool(vm, actor, "bCollideAsEncroacher", WHAT)?;
    check_unskipped("Physics")?;
    let (_, phys_decl, phys_byte) = read_byte(vm, actor, "Physics", WHAT)?;
    check_unskipped("Rotation")?;
    let (p_rot, rot_sid, cur_rot) = read_struct(vm, actor, "Rotation", WHAT)?;
    check_unskipped("Attached")?;
    let (_, attached) = read_obj_array(vm, actor, "Attached", WHAT)?;

    let new_parts = rotator_components(vm, &new_rot, rot_sid, WHAT)?;
    let cur_parts = rotator_components(vm, &cur_rot, rot_sid, WHAT)?;

    if b_delete_me || ((b_static || !b_movable) && world_begun_play(vm)?) {
        return Ok(SetRotationPlan::Rejected);
    }
    if new_parts == cur_parts && !b_always_encroach {
        return Ok(SetRotationPlan::Unchanged);
    }
    if !attached.is_empty()
        || is_encroacher(vm, b_collide_actors, b_collide_encroacher, &phys_decl, phys_byte, WHAT)?
    {
        return Err(NotYet::not_read(
            "Actor.SetRotation: attached actors or encroacher collision",
            RECORD,
        )
        .into());
    }

    let mut log_teleport = false;
    if b_collide_actors {
        if headless_no_geometry_teleport(vm)? {
            log_teleport = true;
        } else {
            return Err(NotYet::not_read("Actor.SetRotation: collision touch update", RECORD).into());
        }
    }

    check_write(vm, actor, p_rot, &new_rot, WHAT)?;
    Ok(SetRotationPlan::Write {
        actor,
        prop: p_rot,
        new_rot,
        log_teleport,
    })
}

/// Commits a preflighted [`SetRotationPlan`], returning `Actor.SetRotation`'s boolean result.
pub(crate) fn apply_set_rotation(vm: &mut Vm, plan: SetRotationPlan) -> Result<bool, VmError> {
    match plan {
        SetRotationPlan::Rejected => Ok(false),
        SetRotationPlan::Unchanged => Ok(true),
        SetRotationPlan::Write {
            actor,
            prop,
            new_rot,
            log_teleport,
        } => {
            if log_teleport {
                vm.log.push(SET_ROTATION_HEADLESS_LINE.to_string());
            }
            vm.space.write(actor, PropAddr::scalar(prop), new_rot)?;
            Ok(true)
        }
    }
}

fn set_rotation(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "Actor.SetRotation";
    let me = this(c, WHAT)?;
    resident(c.vm, me)?;
    if !c.has(0) {
        return Err(bad(WHAT, "missing NewRotation argument"));
    }
    let new_rot = c.arg(0)?.clone();
    let plan = plan_set_rotation(c.vm, me, new_rot)?;
    Ok(Value::Bool(apply_set_rotation(c.vm, plan)?))
}

// ---------------------------------------------------------------------------------------------------------------
// §5.13 WillowPlayerPawn.MarkDLEsForUpdate()
// ---------------------------------------------------------------------------------------------------------------

fn mark_dles_for_update(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPlayerPawn.MarkDLEsForUpdate";
    let me = this(c, WHAT)?;
    resident(c.vm, me)?;
    let (_, comps) = read_obj_array(c.vm, me, "Components", WHAT)?;
    let mut has_dle = false;
    for comp in comps.into_iter().flatten() {
        resident(c.vm, comp)?;
        if class_named_in_chain(c.vm, comp, "DynamicLightEnvironmentComponent")? {
            has_dle = true;
        }
    }
    if !has_dle {
        return Ok(Value::None);
    }
    if headless_presentation(c.vm) {
        c.vm.log.push(MARK_DLES_HEADLESS_LINE.to_string());
        return Ok(Value::None);
    }
    Err(NotYet::not_ported(
        "WillowPlayerPawn.MarkDLEsForUpdate: DynamicLightEnvironmentComponent render update",
        RECORD,
    )
    .into())
}

// ---------------------------------------------------------------------------------------------------------------
// §5.14 WillowPawn.RefreshPawnGearLikenessComponents()
// ---------------------------------------------------------------------------------------------------------------

fn value_is_empty(vm: &Vm, v: &Value, what: &str) -> Result<bool, VmError> {
    match v {
        Value::None => Ok(true),
        Value::Bool(b) => Ok(!*b),
        Value::Byte(b) => Ok(*b == 0),
        Value::Int(n) => Ok(*n == 0),
        Value::Float(f) => Ok(*f == 0.0),
        Value::Str(s) => Ok(s.is_empty()),
        Value::Name(n) => {
            let text = vm
                .space
                .names
                .get(*n)
                .ok_or_else(|| bad(what, format!("invalid NameId {n:?}")))?;
            Ok(text.eq_ignore_ascii_case("None"))
        }
        Value::Object(o) | Value::Interface(o) => Ok(o.is_none()),
        Value::Class(c) => Ok(c.is_none()),
        Value::Array(items) => {
            for x in items.iter() {
                if !value_is_empty(vm, x, what)? {
                    return Ok(false);
                }
            }
            Ok(true)
        }
        Value::Struct(st) => {
            for x in st.fields.iter() {
                if !value_is_empty(vm, x, what)? {
                    return Ok(false);
                }
            }
            Ok(true)
        }
        Value::Delegate(_) => Ok(false),
    }
}

fn holstered_slots_all_empty(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<bool, VmError> {
    let (p, d) = prop_decl(vm, o, name, what)?;
    if d.array_dim != 3 {
        return Err(bad(
            what,
            format!("{name} must be declared as a 3-entry fixed array (array_dim == 3), found {}", d.array_dim),
        ));
    }
    for i in 0..3 {
        let v = vm.space.read(o, PropAddr::element(p, i))?;
        if !value_is_empty(vm, v, what)? {
            return Ok(false);
        }
    }
    Ok(true)
}

fn refresh_pawn_gear_likeness(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPawn.RefreshPawnGearLikenessComponents";
    let me = this(c, WHAT)?;
    resident(c.vm, me)?;
    let (_, inv_mgr) = read_obj(c.vm, me, "InvManager", WHAT)?;
    let (_, mesh) = read_obj(c.vm, me, "Mesh", WHAT)?;
    let (p_used, _, _) = read_byte(c.vm, me, "HolsteredWeaponSlotUsed", WHAT)?;
    let (p_count, _, _) = read_byte(c.vm, me, "CurrentNumOfHolsteredWeaponSlots", WHAT)?;
    let slots_empty = holstered_slots_all_empty(c.vm, me, "HolsteredWeaponSlots", WHAT)?;
    let display_empty = holstered_slots_all_empty(c.vm, me, "HolsteredWeaponDisplaySlots", WHAT)?;

    let has_active = inv_mgr.is_some() || mesh.is_some() || !slots_empty || !display_empty;
    if has_active && !headless_presentation(c.vm) {
        return Err(NotYet::not_read(
            "WillowPawn.RefreshPawnGearLikenessComponents: active inventory or likeness meshes",
            RECORD,
        )
        .into());
    }

    check_write(c.vm, me, p_used, &Value::Byte(0), WHAT)?;
    check_write(c.vm, me, p_count, &Value::Byte(0), WHAT)?;
    if has_active {
        c.vm.log.push(REFRESH_GEAR_LIKENESS_HEADLESS_LINE.to_string());
    }
    c.vm.space.write(me, PropAddr::scalar(p_used), Value::Byte(0))?;
    c.vm.space.write(me, PropAddr::scalar(p_count), Value::Byte(0))?;
    Ok(Value::None)
}

// ---------------------------------------------------------------------------------------------------------------
// §5.15 Actor.SetHidden(bool bNewHidden)
// ---------------------------------------------------------------------------------------------------------------

/// Validated, preflighted write plan for `Actor.SetHidden` (shared with `crate::l14_respawn_tail`).
pub(crate) struct SetHiddenPlan {
    target: ObjRef,
    p_hidden: PropId,
    p_dirty: PropId,
    new_hidden: bool,
    log_headless: bool,
    changed: bool,
}

/// Strictly write-free, load-free preflight for `Actor.SetHidden`.
pub(crate) fn preflight_set_hidden(
    vm: &Vm,
    target: ObjRef,
    new_hidden: bool,
    what: &str,
) -> Result<SetHiddenPlan, VmError> {
    resident(vm, target)?;
    let (p_hidden, cur_hidden) = read_bool(vm, target, "bHidden", what)?;
    let (p_dirty, _) = read_bool(vm, target, "bNetDirty", what)?;
    let (_, comps) = read_obj_array(vm, target, "Components", what)?;

    if cur_hidden == new_hidden {
        return Ok(SetHiddenPlan {
            target,
            p_hidden,
            p_dirty,
            new_hidden,
            log_headless: false,
            changed: false,
        });
    }
    let mut log_headless = false;
    if !comps.is_empty() {
        if headless_presentation(vm) {
            log_headless = true;
        } else {
            return Err(NotYet::not_ported("Actor.SetHidden: ForceUpdateComponents", RECORD).into());
        }
    }

    check_write(vm, target, p_hidden, &Value::Bool(new_hidden), what)?;
    check_write(vm, target, p_dirty, &Value::Bool(true), what)?;
    Ok(SetHiddenPlan {
        target,
        p_hidden,
        p_dirty,
        new_hidden,
        log_headless,
        changed: true,
    })
}

/// Commits a preflighted [`SetHiddenPlan`].
pub(crate) fn commit_set_hidden(vm: &mut Vm, plan: SetHiddenPlan) -> Result<(), VmError> {
    if !plan.changed {
        return Ok(());
    }
    if plan.log_headless {
        vm.log.push(SET_HIDDEN_HEADLESS_LINE.to_string());
        record_presentation_event(
            vm,
            OffPresentationEvent::SetHidden {
                actor: plan.target,
                hidden: plan.new_hidden,
            },
        );
    }
    vm.space
        .write(plan.target, PropAddr::scalar(plan.p_hidden), Value::Bool(plan.new_hidden))?;
    vm.space
        .write(plan.target, PropAddr::scalar(plan.p_dirty), Value::Bool(true))?;
    Ok(())
}

fn set_hidden(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "Actor.SetHidden";
    let me = this(c, WHAT)?;
    let new_hidden = req_bool_arg(c, 0, WHAT)?;
    let plan = preflight_set_hidden(c.vm, me, new_hidden, WHAT)?;
    commit_set_hidden(c.vm, plan)?;
    Ok(Value::None)
}

// ---------------------------------------------------------------------------------------------------------------
// #831 §5 WillowPlayerPawn.PlayUIAkEvent (controller PlayUIAkEvent owned by l13_injured_tail::ControllerHelperRoutes)
// ---------------------------------------------------------------------------------------------------------------

pub(crate) fn req_opt_event_arg(c: &NativeCall<'_>, what: &str) -> Result<Option<ObjRef>, VmError> {
    if !c.has(0) {
        return Ok(None);
    }
    match c.arg(0)? {
        Value::None | Value::Object(None) => Ok(None),
        Value::Object(Some(o)) => Ok(Some(*o)),
        other => Err(bad(
            what,
            format!("argument 0 holds {}, not an AkEvent object", other.kind_name()),
        )),
    }
}

/// Shared `PlayUIAkEvent` audio presentation rule (`#831` §5.2, hub ruling `2026-12-04-09`) used by both
/// `WillowPlayerController.PlayUIAkEvent` (`l13_injured_tail`) and `WillowPlayerPawn.PlayUIAkEvent` (`bleed_natives`):
/// `None` is an exact no-op; a non-`None` `AkEvent` reference (never loaded) logs [`PLAY_UI_AK_EVENT_HEADLESS_LINE`]
/// when `HeadlessPresentation` is enabled, or refuses write-free with typed `NotPorted` when it is disabled.
pub(crate) fn apply_play_ui_ak_event_presentation(vm: &mut Vm, event: Option<ObjRef>) -> Result<Value, VmError> {
    if event.is_none() {
        return Ok(Value::None);
    }
    if headless_presentation(vm) {
        vm.log.push(PLAY_UI_AK_EVENT_HEADLESS_LINE.to_string());
        record_presentation_event(vm, OffPresentationEvent::PlayUiAkEvent { event });
        return Ok(Value::None);
    }
    Err(NotYet::not_ported("WillowPlayerController.PlayUIAkEvent: Wwise UI audio", RECORD_SETLOC).into())
}

fn play_ui_ak_event_pawn(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPlayerPawn.PlayUIAkEvent";
    let me = this(c, WHAT)?;
    resident(c.vm, me)?;
    let (_, ctrl) = read_obj(c.vm, me, "Controller", WHAT)?;
    let event = req_opt_event_arg(c, WHAT)?;
    if event.is_none() {
        return Ok(Value::None);
    }
    let Some(ctrl) = ctrl else {
        return Ok(Value::None);
    };
    resident(c.vm, ctrl)?;
    if !is_a(c.vm, ctrl, "WillowGame.WillowPlayerController")? {
        return Ok(Value::None);
    }
    apply_play_ui_ak_event_presentation(c.vm, event)
}

#[cfg(test)]
#[path = "bleed_natives_tests.rs"]
mod tests;
