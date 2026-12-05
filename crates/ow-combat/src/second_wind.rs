//! Owner: lane IMPL-SECOND-WIND-EXIT-AND-KILL-SKILLS. Fight For Your Life (FFYL) Second Wind exit,
//! kill-skill activation, and explicit opt-in headless Off presentation/telemetry stand-ins in
//! `ParityMode::Off` only. AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! **Clean room.** Implemented from `docs/verification/NATIVE_MISSION_KILL_CREDIT_AND_SECOND_WIND.md`
//! (PR #851, decision `2026-12-04-29`, sections 3 and 4) and Hub rulings 1 and 2 (`2026-12-04-29`) alone;
//! this lane did not read the executable, `local/analysis/`, Ghidra, or REA output.
//!
//! **Every rule here is UNVERIFIED in the running game.** `ParityMode::Reference` binds nothing and stays
//! unchanged. Every native runs a strict write-free, load-free preflight before committing any mutation:
//! unloaded/failed/short objects refuse with typed `NotYet { NotRead }`; mistyped receivers, wrong argument
//! or property kinds, `array_dim != 1` scalar fields, and non-finite floats refuse with `VmError::Script`;
//! every heap write is dry-run via `Heap::check_write_in` before any write commits.
//!
//! **Gameplay-state natives (strict; no stand-ins):**
//! - `Actor.SetCanTarget(bool)`: writes `Actor.bCanTarget` with no other side effects.
//! - `WillowPawn.SetRevivePct(float)` / `GetRevivePct()`: virtual pair dispatched by resident class:
//!   - base `WillowPawn`: `GetRevivePct` returns `0.0`, `SetRevivePct` is a no-op;
//!   - `WillowPlayerPawn`: reads/writes `WillowPlayerReplicationInfo.RevivePct`; non-increasing writes (including
//!     `-1.0` on Second Wind exit) and non-authority writes commit directly, while authority upward crossings
//!     (`pct > old_pct`) refuse `NotRead` when opt-in is off and log Hub ruling 1 (`UNVERIFIED: threshold field
//!     unread in #851 §3.2.2`) + commit when enabled;
//!   - `WillowAIPawn`: reads/writes its own `RevivePct` float (`UNVERIFIED` (fitted)).
//! - `WillowPlayerController.NotifyInstinctSkillAction(byte)`: action `!= 2` (`ISA_KilledEnemy`) is a
//!   write-free no-op; action `2` queries `PlayerSkillTree.HasTrainedASkillOfType(3)` (Kill skill),
//!   updates `KillSkillTimeRemaining` from `GlobalsDefinition.KillSkillDurationsPerPlayers[EffectiveNumPlayers - 1]
//!   * KillSkillDurationMultiplier` (`UNVERIFIED` (fitted)), updates `DurationOfLastKillSkillActivation` on
//!   activation from `<= 0.0`, invokes script `UpdateKillSkills(true/false)` with rollback to `0.0` if
//!   `UpdateKillSkills(true)` returns false, and marks `bNetDirty = true`.
//!
//! **Explicit opt-in headless Off stand-ins (Hub rulings 1 and 2 in `2026-12-04-29`):**
//! - [`HeadlessSecondWindPresentationNoOp`] ([`enable_headless_second_wind_presentation_no_op`]): Off-only
//!   opt-in VM service (refused in `Reference`, refused if enabled twice). When disabled, each stand-in
//!   refuses with typed `NotYet { NotPorted }` (or `NotRead` for the unread upward-crossing dialog trigger in
//!   `WillowPlayerPawn.SetRevivePct`); when enabled, each logs a labelled `UNVERIFIED` harness-input line and
//!   performs no presentation/telemetry mutation:
//!   - `WillowHUDGFxMovie.DisplaySecondWind()`
//!   - `WillowHUDGFxMovie.DisplayGenericRevive(ReviveDef, OtherPRI, bIsOtherEventParticipant)`
//!   - `WillowPawn.SetInstanceDataOwnerVisibility(bool)` (clean no-op when no `PrimitiveComponent` entries
//!     exist in `InstanceDataState.Data`; `#851` §3.2.5's per-entry ignore flag name is unread)
//!   - `WillowPlayerPawn.UpdateInjuredOverrideAnimNode()` (clean no-op when `Mesh` is `None`)
//!   - `WillowPlayerStats.IncrementPlayerSecondWindStat(DamageTypeClass, DamageTypeDef, DamageCauser)`
//!     (classifies `#851` §2.3 `DamageCauserType` and §3.2.4 status elements; non-incrementing cases are silent no-ops)
//!   - the authority upward-crossing dialog trigger inside `WillowPlayerPawn.SetRevivePct(float)`
//! - `LocalPlayer.ClearPostProcessSettingsOverride(optional float)`: ALWAYS stays typed `NotYet { NotRead }`
//!   whenever a resident `LocalPlayer` is present, even when [`HeadlessSecondWindPresentationNoOp`] is enabled.

use ow_core::{NotYet, ParityMode};
use ow_object::ids::{ClassId, FuncId, ObjRef, PropAddr, PropId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;
use ow_world::actors::{Actors, ROLE_AUTHORITY};
use ow_world::pools::Counters;
use ow_world::query::WorldQuery;

use crate::hit::bind_fn;

/// Where these rules are recorded.
pub const RECORD: &str = "docs/verification/NATIVE_MISSION_KILL_CREDIT_AND_SECOND_WIND.md";

/// `EInstinctSkillActions.ISA_KilledEnemy` (byte 2).
pub const ISA_KILLED_ENEMY: u8 = 2;
/// `ESkillType.SKILL_TYPE_Kill` (byte 3).
pub const SKILL_TYPE_KILL: u8 = 3;
/// `InstanceDataUnion.Type` byte value for `ComponentData` entries.
pub const INSTANCE_DATA_TYPE_COMPONENT: u8 = 5;

/// Native paths bound by [`register`] in `ParityMode::Off` (keep-existing; zero duplicates).
pub const ACTOR_SET_CAN_TARGET: &str = "Engine.Actor.SetCanTarget";
pub const PAWN_SET_REVIVE_PCT: &str = "WillowGame.WillowPawn.SetRevivePct";
pub const PAWN_GET_REVIVE_PCT: &str = "WillowGame.WillowPawn.GetRevivePct";
pub const PLAYER_PAWN_SET_REVIVE_PCT: &str = "WillowGame.WillowPlayerPawn.SetRevivePct";
pub const PLAYER_PAWN_GET_REVIVE_PCT: &str = "WillowGame.WillowPlayerPawn.GetRevivePct";
pub const AI_PAWN_SET_REVIVE_PCT: &str = "WillowGame.WillowAIPawn.SetRevivePct";
pub const AI_PAWN_GET_REVIVE_PCT: &str = "WillowGame.WillowAIPawn.GetRevivePct";
pub const NOTIFY_INSTINCT_SKILL_ACTION: &str = "WillowGame.WillowPlayerController.NotifyInstinctSkillAction";
pub const DISPLAY_SECOND_WIND: &str = "WillowGame.WillowHUDGFxMovie.DisplaySecondWind";
pub const DISPLAY_GENERIC_REVIVE: &str = "WillowGame.WillowHUDGFxMovie.DisplayGenericRevive";
pub const SET_INSTANCE_DATA_OWNER_VISIBILITY: &str = "WillowGame.WillowPawn.SetInstanceDataOwnerVisibility";
pub const UPDATE_INJURED_OVERRIDE_ANIM_NODE: &str = "WillowGame.WillowPlayerPawn.UpdateInjuredOverrideAnimNode";
pub const INCREMENT_PLAYER_SECOND_WIND_STAT: &str = "WillowGame.WillowPlayerStats.IncrementPlayerSecondWindStat";
pub const CLEAR_POST_PROCESS_SETTINGS_OVERRIDE: &str = "Engine.LocalPlayer.ClearPostProcessSettingsOverride";

/// All 14 unique native keys bound by [`register`] in `ParityMode::Off`.
pub const ALL_KEYS: [&str; 14] = [
    ACTOR_SET_CAN_TARGET,
    PAWN_SET_REVIVE_PCT,
    PAWN_GET_REVIVE_PCT,
    PLAYER_PAWN_SET_REVIVE_PCT,
    PLAYER_PAWN_GET_REVIVE_PCT,
    AI_PAWN_SET_REVIVE_PCT,
    AI_PAWN_GET_REVIVE_PCT,
    NOTIFY_INSTINCT_SKILL_ACTION,
    DISPLAY_SECOND_WIND,
    DISPLAY_GENERIC_REVIVE,
    SET_INSTANCE_DATA_OWNER_VISIBILITY,
    UPDATE_INJURED_OVERRIDE_ANIM_NODE,
    INCREMENT_PLAYER_SECOND_WIND_STAT,
    CLEAR_POST_PROCESS_SETTINGS_OVERRIDE,
];

/// Setup harness-input log line written by [`enable_headless_second_wind_presentation_no_op`].
pub const HEADLESS_SECOND_WIND_INPUT: &str =
    "harness input: the world turns on Second Wind headless presentation and telemetry stand-ins \
     (hub rulings 1 and 2 of decision 2026-12-04-29; UNVERIFIED)";

/// Per-call harness-input log lines written when [`HeadlessSecondWindPresentationNoOp`] is enabled.
pub const SET_REVIVE_PCT_DIALOG_HEADLESS_LINE: &str =
    "harness input: WillowPlayerPawn.SetRevivePct committed PRI.RevivePct and skipped authority \
     upward-crossing revive dialog trigger (headless presentation stand-in, hub ruling 1 of 2026-12-04-29; \
     UNVERIFIED: threshold field unread in #851 §3.2.2)";
pub const DISPLAY_SECOND_WIND_HEADLESS_LINE: &str =
    "harness input: WillowHUDGFxMovie.DisplaySecondWind skipped Flash timeline and PlayUISound presentation \
     (headless presentation stand-in, hub ruling 1 of 2026-12-04-29; UNVERIFIED)";
pub const DISPLAY_GENERIC_REVIVE_HEADLESS_LINE: &str =
    "harness input: WillowHUDGFxMovie.DisplayGenericRevive skipped Flash revive banner presentation \
     (headless presentation stand-in, hub ruling 1 of 2026-12-04-29; UNVERIFIED)";
pub const SET_INSTANCE_DATA_OWNER_VISIBILITY_HEADLESS_PREFIX: &str =
    "harness input: WillowPawn.SetInstanceDataOwnerVisibility skipped SetOwnerNoSee render virtual";
pub const UPDATE_INJURED_OVERRIDE_ANIM_HEADLESS_PREFIX: &str =
    "harness input: WillowPlayerPawn.UpdateInjuredOverrideAnimNode skipped InjuredOverride anim-node switch";
pub const INCREMENT_SECOND_WIND_STAT_HEADLESS_PREFIX: &str =
    "harness input: WillowPlayerStats.IncrementPlayerSecondWindStat skipped player stat/challenge increment";

/// Refusal texts for `NotYet` returns.
pub const SET_REVIVE_PCT_DIALOG_NOT_READ: &str =
    "WillowPlayerPawn.SetRevivePct: upward-crossing revive dialog trigger (threshold field unread in #851 §3.2.2)";
pub const DISPLAY_SECOND_WIND_NOT_PORTED: &str =
    "WillowHUDGFxMovie.DisplaySecondWind: Flash HUD movie timeline and UI sound presentation";
pub const DISPLAY_GENERIC_REVIVE_NOT_PORTED: &str =
    "WillowHUDGFxMovie.DisplayGenericRevive: Flash HUD movie generic revive banner presentation";
pub const SET_INSTANCE_DATA_OWNER_VISIBILITY_NOT_PORTED: &str =
    "WillowPawn.SetInstanceDataOwnerVisibility: PrimitiveComponent.SetOwnerNoSee render virtual";
pub const UPDATE_INJURED_OVERRIDE_ANIM_NOT_PORTED: &str =
    "WillowPlayerPawn.UpdateInjuredOverrideAnimNode: InjuredOverride animation tree slot switch";
pub const INCREMENT_SECOND_WIND_STAT_NOT_PORTED: &str =
    "WillowPlayerStats.IncrementPlayerSecondWindStat: badass-rank / player stat increment";
pub const CLEAR_POST_PROCESS_OVERRIDE_NOT_READ: &str =
    "LocalPlayer.ClearPostProcessSettingsOverride: ULocalPlayer virtual body not read";

const ACTOR_CLASS: &str = "Engine.Actor";
const ENGINE_PROJECTILE_CLASS: &str = "Engine.Projectile";
const ENGINE_VEHICLE_CLASS: &str = "Engine.Vehicle";
const WILLOW_PAWN_CLASS: &str = "WillowGame.WillowPawn";
const WILLOW_PLAYER_PAWN_CLASS: &str = "WillowGame.WillowPlayerPawn";
const WILLOW_AI_PAWN_CLASS: &str = "WillowGame.WillowAIPawn";
const WILLOW_PRI_CLASS: &str = "WillowGame.WillowPlayerReplicationInfo";
const WILLOW_PC_CLASS: &str = "WillowGame.WillowPlayerController";
const PLAYER_SKILL_TREE_CLASS: &str = "WillowGame.PlayerSkillTree";
const HUD_GFX_MOVIE_CLASS: &str = "WillowGame.WillowHUDGFxMovie";
const PRIMITIVE_COMPONENT_CLASS: &str = "Engine.PrimitiveComponent";
const PLAYER_STATS_CLASS: &str = "WillowGame.WillowPlayerStats";
const LOCAL_PLAYER_CLASS: &str = "Engine.LocalPlayer";
const STATUS_EFFECT_SOURCE_CLASS: &str = "WillowGame.WillowDmgSource_StatusEffect";
const MELEE_SOURCE_CLASS: &str = "WillowGame.WillowDmgSource_Melee";
const WILLOW_DAMAGE_TYPE_DEF_CLASS: &str = "WillowGame.WillowDamageTypeDefinition";
const WILLOW_DAMAGE_AREA_CLASS: &str = "WillowGame.WillowDamageArea";
const WILLOW_WEAPON_CLASS: &str = "WillowGame.WillowWeapon";
const WILLOW_VEHICLE_WEAPON_CLASS: &str = "WillowGame.WillowVehicleWeapon";
const WILLOW_TURRET_WEAPON_CLASS: &str = "WillowGame.WillowTurretWeapon";
const WILLOW_PROJECTILE_CLASS: &str = "WillowGame.WillowProjectile";

// ---------------------------------------------------------------------------------------------------------------
// Explicit Off-only opt-in service (Hub rulings 1 and 2 of decision 2026-12-04-29)
// ---------------------------------------------------------------------------------------------------------------

/// Explicit Off-only VM service enabling the approved Second Wind headless presentation and telemetry stand-ins
/// (Hub rulings 1 and 2 in decision `2026-12-04-29`). Never applies to `LocalPlayer.ClearPostProcessSettingsOverride`.
#[derive(Debug, Clone, Copy, Default)]
pub struct HeadlessSecondWindPresentationNoOp;

/// Turns [`HeadlessSecondWindPresentationNoOp`] on in `ParityMode::Off`, logging [`HEADLESS_SECOND_WIND_INPUT`].
/// Refuses in `ParityMode::Reference` or if already enabled.
pub fn enable_headless_second_wind_presentation_no_op(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: "HeadlessSecondWindPresentationNoOp".to_string(),
            reason: "the Second Wind headless presentation/telemetry stand-in is an Off harness setting; Reference binds nothing",
        });
    }
    vm.add_service(HeadlessSecondWindPresentationNoOp)?;
    vm.log.push(HEADLESS_SECOND_WIND_INPUT.to_string());
    Ok(())
}

fn headless_enabled(vm: &Vm) -> bool {
    vm.service::<HeadlessSecondWindPresentationNoOp>().is_some()
}

// ---------------------------------------------------------------------------------------------------------------
// Registration (Off only; Reference unchanged; keep-existing / first-wins)
// ---------------------------------------------------------------------------------------------------------------

/// Binds the Second Wind exit, kill-skill activation, and presentation/telemetry stand-in natives in
/// `ParityMode::Off` only (`ParityMode::Reference` binds nothing). Keep-existing (`bind_fn`).
pub fn register(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    bind_fn(vm, ACTOR_SET_CAN_TARGET, actor_set_can_target_native)?;
    bind_fn(vm, PAWN_SET_REVIVE_PCT, pawn_set_revive_pct_native)?;
    bind_fn(vm, PAWN_GET_REVIVE_PCT, pawn_get_revive_pct_native)?;
    bind_fn(vm, PLAYER_PAWN_SET_REVIVE_PCT, player_pawn_set_revive_pct_native)?;
    bind_fn(vm, PLAYER_PAWN_GET_REVIVE_PCT, player_pawn_get_revive_pct_native)?;
    bind_fn(vm, AI_PAWN_SET_REVIVE_PCT, ai_pawn_set_revive_pct_native)?;
    bind_fn(vm, AI_PAWN_GET_REVIVE_PCT, ai_pawn_get_revive_pct_native)?;
    bind_fn(vm, NOTIFY_INSTINCT_SKILL_ACTION, notify_instinct_skill_action_native)?;
    bind_fn(vm, DISPLAY_SECOND_WIND, display_second_wind_native)?;
    bind_fn(vm, DISPLAY_GENERIC_REVIVE, display_generic_revive_native)?;
    bind_fn(vm, SET_INSTANCE_DATA_OWNER_VISIBILITY, set_instance_data_owner_visibility_native)?;
    bind_fn(vm, UPDATE_INJURED_OVERRIDE_ANIM_NODE, update_injured_override_anim_node_native)?;
    bind_fn(vm, INCREMENT_PLAYER_SECOND_WIND_STAT, increment_player_second_wind_stat_native)?;
    bind_fn(vm, CLEAR_POST_PROCESS_SETTINGS_OVERRIDE, clear_post_process_settings_override_native)?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------
// Shared strict preflight helpers (write-free, load-free)
// ---------------------------------------------------------------------------------------------------------------

fn bad(what: &str, message: impl Into<String>) -> VmError {
    VmError::Script {
        function: what.to_string(),
        message: format!("{what}: {}", message.into()),
    }
}

fn receiver(c: &NativeCall<'_>, what: &str) -> Result<ObjRef, VmError> {
    c.this.ok_or_else(|| bad(what, "called without a receiver"))
}

fn path_of(vm: &Vm, o: ObjRef) -> String {
    vm.space
        .heap
        .get(o)
        .ok()
        .and_then(|x| vm.space.classes.get_layout(x.class))
        .map_or_else(String::new, |l| l.path().to_string())
}

fn resident(vm: &Vm, o: ObjRef, what: &str) -> Result<(), VmError> {
    let x = vm.space.heap.get(o)?;
    let short = vm
        .space
        .classes
        .get_layout(x.class)
        .is_some_and(|l| x.slots.len() < l.slot_count() as usize);
    if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || short {
        let name = vm.defs.handle_path(o).unwrap_or_else(|| path_of(vm, o));
        return Err(NotYet::not_read(
            format!("{what}: {name} is not resident (a load is a write)"),
            RECORD,
        )
        .into());
    }
    Ok(())
}

fn class_is_loaded(vm: &Vm, class: ClassId, wanted: &str) -> bool {
    let mut cursor = Some(class);
    let mut steps = 0usize;
    while let Some(c) = cursor {
        if steps >= 256 {
            break;
        }
        steps += 1;
        let Some(layout) = vm.space.classes.get_layout(c) else {
            break;
        };
        if layout.path().as_str().eq_ignore_ascii_case(wanted) {
            return true;
        }
        cursor = layout.super_class();
    }
    false
}

fn is_a(vm: &Vm, o: ObjRef, wanted: &str) -> Result<bool, VmError> {
    let class = vm.space.heap.get(o)?.class;
    Ok(class_is_loaded(vm, class, wanted))
}

fn scalar_prop(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, PropKind), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let Some(prop) = vm.space.prop(class, name) else {
        return Err(bad(what, format!("declares no {name}")));
    };
    let Some(decl) = vm.space.classes.decl(prop) else {
        return Err(bad(what, format!("{name} has no declaration")));
    };
    if decl.array_dim != 1 {
        return Err(bad(
            what,
            format!("{name} must be scalar (array_dim == 1), found array_dim == {}", decl.array_dim),
        ));
    }
    Ok((prop, decl.kind.clone()))
}

fn read_bool(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, bool), VmError> {
    let (prop, kind) = scalar_prop(vm, o, name, what)?;
    if !matches!(kind, PropKind::Bool) {
        return Err(bad(what, format!("{name} is declared as {kind:?}, not a bool")));
    }
    match vm.space.read(o, PropAddr::scalar(prop))? {
        Value::Bool(b) => Ok((prop, *b)),
        other => Err(bad(what, format!("{name} holds {}, not a bool", other.kind_name()))),
    }
}

fn read_int(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, i32), VmError> {
    let (prop, kind) = scalar_prop(vm, o, name, what)?;
    if !matches!(kind, PropKind::Int) {
        return Err(bad(what, format!("{name} is declared as {kind:?}, not an int")));
    }
    match vm.space.read(o, PropAddr::scalar(prop))? {
        Value::Int(i) => Ok((prop, *i)),
        other => Err(bad(what, format!("{name} holds {}, not an int", other.kind_name()))),
    }
}

fn read_finite_float(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, f32), VmError> {
    let (prop, kind) = scalar_prop(vm, o, name, what)?;
    if !matches!(kind, PropKind::Float) {
        return Err(bad(what, format!("{name} is declared as {kind:?}, not a float")));
    }
    match vm.space.read(o, PropAddr::scalar(prop))? {
        Value::Float(f) if f.is_finite() => Ok((prop, *f)),
        Value::Float(f) => Err(bad(what, format!("{name} holds non-finite float ({f})"))),
        other => Err(bad(what, format!("{name} holds {}, not a float", other.kind_name()))),
    }
}

fn read_finite_float_or_attr(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, f32), VmError> {
    let (prop, kind) = scalar_prop(vm, o, name, what)?;
    if !matches!(kind, PropKind::Float | PropKind::FloatAttribute) {
        return Err(bad(
            what,
            format!("{name} is declared as {kind:?}, not a float or float attribute"),
        ));
    }
    match vm.space.read(o, PropAddr::scalar(prop))? {
        Value::Float(f) if f.is_finite() => Ok((prop, *f)),
        Value::Float(f) => Err(bad(what, format!("{name} holds non-finite float ({f})"))),
        other => Err(bad(what, format!("{name} holds {}, not a float", other.kind_name()))),
    }
}

fn read_object(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, Option<ObjRef>), VmError> {
    let (prop, kind) = scalar_prop(vm, o, name, what)?;
    if !matches!(kind, PropKind::Object { .. }) {
        return Err(bad(what, format!("{name} is declared as {kind:?}, not an object")));
    }
    match vm.space.read(o, PropAddr::scalar(prop))? {
        Value::Object(r) => Ok((prop, *r)),
        Value::None => Ok((prop, None)),
        other => Err(bad(what, format!("{name} holds {}, not an object", other.kind_name()))),
    }
}

fn is_authority_role(vm: &Vm, actor: ObjRef, what: &str) -> Result<bool, VmError> {
    let (prop, kind) = scalar_prop(vm, actor, "Role", what)?;
    let PropKind::Byte { enum_ } = kind else {
        return Err(bad(what, format!("Role is declared as {kind:?}, not a byte")));
    };
    let Value::Byte(role) = *vm.space.read(actor, PropAddr::scalar(prop))? else {
        return Err(bad(what, "Role does not hold a byte"));
    };
    match enum_ {
        Some(e) => {
            let at = vm
                .space
                .classes
                .enum_layout(e)
                .and_then(|l| l.values().iter().position(|n| vm.space.names.text(*n).eq_ignore_ascii_case("ROLE_Authority")));
            match at {
                Some(at) => Ok(usize::from(role) == at),
                None => Err(bad(what, "Role enum has no ROLE_Authority")),
            }
        }
        None => Ok(role == ROLE_AUTHORITY),
    }
}

fn check_write(vm: &Vm, o: ObjRef, prop: PropId, value: &Value, what: &str) -> Result<(), VmError> {
    vm.space
        .heap
        .check_write_in(&vm.space.classes, o, PropAddr::scalar(prop), &[], value)
        .map_err(|e| bad(what, e.to_string()))
}

fn world_globals(vm: &Vm) -> Result<Option<ObjRef>, VmError> {
    match vm.service::<WorldQuery>() {
        Some(q) => Ok(q.try_borrow().map_err(|_| VmError::ServiceBorrowed("WorldQuery"))?.globals()),
        None => Ok(None),
    }
}

fn world_info_from_actors(vm: &Vm) -> Result<Option<ObjRef>, VmError> {
    match vm.service::<Actors>() {
        Some(a) => Ok(a.try_borrow().map_err(|_| VmError::ServiceBorrowed("Actors"))?.world_info()),
        None => Ok(None),
    }
}

fn find_loaded_method(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<FuncId, VmError> {
    let entry = vm.space.heap.get(o)?;
    match vm.find_loaded_method(entry.class, name, entry.state) {
        Some(Some(f)) => Ok(f),
        Some(None) => Err(bad(what, format!("receiver declares no {name}"))),
        None => Err(NotYet::not_read(
            format!("{what}: {name} class code is not loaded (a load is a write)"),
            RECORD,
        )
        .into()),
    }
}

fn req_bool_arg(c: &NativeCall<'_>, i: usize, what: &str) -> Result<bool, VmError> {
    if !c.has(i) {
        return Err(bad(what, format!("missing required bool argument {i}")));
    }
    match c.arg(i)? {
        Value::Bool(b) => Ok(*b),
        other => Err(bad(what, format!("argument {i}: expected bool, found {}", other.kind_name()))),
    }
}

fn req_byte_arg(c: &NativeCall<'_>, i: usize, what: &str) -> Result<u8, VmError> {
    if !c.has(i) {
        return Err(bad(what, format!("missing required byte argument {i}")));
    }
    match c.arg(i)? {
        Value::Byte(b) => Ok(*b),
        other => Err(bad(what, format!("argument {i}: expected byte, found {}", other.kind_name()))),
    }
}

fn req_finite_float_arg(c: &NativeCall<'_>, i: usize, what: &str) -> Result<f32, VmError> {
    if !c.has(i) {
        return Err(bad(what, format!("missing required float argument {i}")));
    }
    match c.arg(i)? {
        Value::Float(f) if f.is_finite() => Ok(*f),
        Value::Float(f) => Err(bad(what, format!("argument {i}: non-finite float ({f})"))),
        other => Err(bad(what, format!("argument {i}: expected float, found {}", other.kind_name()))),
    }
}

fn opt_finite_float_arg(c: &NativeCall<'_>, i: usize, what: &str) -> Result<Option<f32>, VmError> {
    if !c.has(i) {
        return Ok(None);
    }
    match c.arg(i)? {
        Value::Float(f) if f.is_finite() => Ok(Some(*f)),
        Value::Float(f) => Err(bad(what, format!("argument {i}: non-finite float ({f})"))),
        other => Err(bad(what, format!("argument {i}: expected float, found {}", other.kind_name()))),
    }
}

fn opt_object_arg(c: &NativeCall<'_>, i: usize, what: &str) -> Result<Option<ObjRef>, VmError> {
    if !c.has(i) {
        return Ok(None);
    }
    match c.arg(i)? {
        Value::Object(o) => Ok(*o),
        Value::None => Ok(None),
        other => Err(bad(what, format!("argument {i}: expected object, found {}", other.kind_name()))),
    }
}

fn opt_object_or_iface_arg(c: &NativeCall<'_>, i: usize, what: &str) -> Result<Option<ObjRef>, VmError> {
    if !c.has(i) {
        return Ok(None);
    }
    match c.arg(i)? {
        Value::Object(o) | Value::Interface(o) => Ok(*o),
        Value::None => Ok(None),
        other => Err(bad(
            what,
            format!("argument {i}: expected object or interface, found {}", other.kind_name()),
        )),
    }
}

fn opt_class_arg(c: &NativeCall<'_>, i: usize, what: &str) -> Result<Option<ClassId>, VmError> {
    if !c.has(i) {
        return Ok(None);
    }
    match c.arg(i)? {
        Value::Class(cls) => Ok(*cls),
        Value::None => Ok(None),
        other => Err(bad(what, format!("argument {i}: expected class, found {}", other.kind_name()))),
    }
}

fn opt_bool_arg(c: &NativeCall<'_>, i: usize, what: &str) -> Result<bool, VmError> {
    if !c.has(i) {
        return Ok(false);
    }
    match c.arg(i)? {
        Value::Bool(b) => Ok(*b),
        other => Err(bad(what, format!("argument {i}: expected bool, found {}", other.kind_name()))),
    }
}

fn struct_field<'v>(vm: &Vm, v: &'v Value, name: &str, what: &str) -> Result<(&'v Value, PropKind), VmError> {
    let s = v
        .as_struct()
        .ok_or_else(|| bad(what, format!("expected struct for field {name}, found {}", v.kind_name())))?;
    let id = vm
        .space
        .names
        .find(name)
        .ok_or_else(|| bad(what, format!("struct declares no field {name}")))?;
    let layout = vm
        .space
        .classes
        .struct_layout(s.ty)
        .ok_or_else(|| bad(what, format!("struct layout missing for {name}")))?;
    let (idx, decl) = layout
        .field(id)
        .ok_or_else(|| bad(what, format!("struct declares no field {name}")))?;
    if decl.array_dim != 1 {
        return Err(bad(
            what,
            format!("{name} must be a scalar struct field (array_dim == 1), found {}", decl.array_dim),
        ));
    }
    let i = usize::try_from(idx).map_err(|_| bad(what, format!("bad struct field index for {name}")))?;
    let val = s
        .fields
        .get(i)
        .ok_or_else(|| bad(what, format!("struct missing slot for {name}")))?;
    Ok((val, decl.kind.clone()))
}

// ---------------------------------------------------------------------------------------------------------------
// 1. Actor.SetCanTarget(bool) (§3.2.1, §4.1 item 6)
// ---------------------------------------------------------------------------------------------------------------

/// `Actor.SetCanTarget(bool)` (UNVERIFIED in game): writes `Actor.bCanTarget` with no other side effects.
/// Strict mistyped-receiver and declaration preflight with zero writes on refusal.
pub fn set_can_target(vm: &mut Vm, actor: ObjRef, can_target: bool) -> Result<(), VmError> {
    const WHAT: &str = "Actor.SetCanTarget";
    resident(vm, actor, WHAT)?;
    if !is_a(vm, actor, ACTOR_CLASS)? {
        return Err(bad(WHAT, "receiver is not an Engine.Actor"));
    }
    let (p_can_target, _) = read_bool(vm, actor, "bCanTarget", WHAT)?;
    let val = Value::Bool(can_target);
    check_write(vm, actor, p_can_target, &val, WHAT)?;
    vm.space.write(actor, PropAddr::scalar(p_can_target), val)?;
    Ok(())
}

fn actor_set_can_target_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "Actor.SetCanTarget";
    let me = receiver(c, WHAT)?;
    let can_target = req_bool_arg(c, 0, WHAT)?;
    set_can_target(c.vm, me, can_target)?;
    Ok(Value::None)
}

// ---------------------------------------------------------------------------------------------------------------
// 2. WillowPawn / WillowPlayerPawn / WillowAIPawn SetRevivePct & GetRevivePct (§3.2.2, §4.1 item 7, Hub ruling 1)
// ---------------------------------------------------------------------------------------------------------------

/// `WillowPawn.GetRevivePct()` dispatched on the receiver's resident class (UNVERIFIED in game;
/// `WillowAIPawn.RevivePct` is `UNVERIFIED` (fitted)). Load-free, write-free.
pub fn get_revive_pct(vm: &Vm, pawn: ObjRef) -> Result<f32, VmError> {
    const WHAT: &str = "WillowPawn.GetRevivePct";
    resident(vm, pawn, WHAT)?;
    if !is_a(vm, pawn, WILLOW_PAWN_CLASS)? {
        return Err(bad(WHAT, "receiver is not a WillowGame.WillowPawn"));
    }
    if is_a(vm, pawn, WILLOW_PLAYER_PAWN_CLASS)? {
        let (_, pri) = read_object(vm, pawn, "PlayerReplicationInfo", WHAT)?;
        let Some(pri) = pri else {
            return Ok(0.0);
        };
        resident(vm, pri, WHAT)?;
        if !is_a(vm, pri, WILLOW_PRI_CLASS)? {
            return Ok(0.0);
        }
        let (_, pct) = read_finite_float(vm, pri, "RevivePct", WHAT)?;
        return Ok(pct);
    }
    if is_a(vm, pawn, WILLOW_AI_PAWN_CLASS)? {
        // UNVERIFIED (fitted): WillowAIPawn.RevivePct float field (§3.2.2).
        let (_, pct) = read_finite_float(vm, pawn, "RevivePct", WHAT)?;
        return Ok(pct);
    }
    Ok(0.0)
}

/// `WillowPawn.SetRevivePct(float)` dispatched on the receiver's resident class (UNVERIFIED in game;
/// `WillowAIPawn.RevivePct` is `UNVERIFIED` (fitted)).
///
/// On `WillowPlayerPawn`, non-increasing writes (including `-1.0` on Second Wind exit) and non-authority writes
/// commit `PRI.RevivePct` directly. On an authority upward crossing (`pct > old_pct`), the dialog/threshold fields
/// are unread in `#851` §3.2.2: when [`HeadlessSecondWindPresentationNoOp`] is off, refuses write-free with typed
/// `NotRead`; when enabled, logs the Hub ruling 1 presentation stand-in (`UNVERIFIED: threshold field unread in
/// #851 §3.2.2`) without reading unread fields and commits `PRI.RevivePct`.
pub fn set_revive_pct(vm: &mut Vm, pawn: ObjRef, pct: f32) -> Result<(), VmError> {
    const WHAT: &str = "WillowPawn.SetRevivePct";
    if !pct.is_finite() {
        return Err(bad(WHAT, format!("NewRevivePct is not finite ({pct})")));
    }
    resident(vm, pawn, WHAT)?;
    if !is_a(vm, pawn, WILLOW_PAWN_CLASS)? {
        return Err(bad(WHAT, "receiver is not a WillowGame.WillowPawn"));
    }
    if is_a(vm, pawn, WILLOW_PLAYER_PAWN_CLASS)? {
        let (_, pri) = read_object(vm, pawn, "PlayerReplicationInfo", WHAT)?;
        let Some(pri) = pri else {
            return Ok(());
        };
        resident(vm, pri, WHAT)?;
        if !is_a(vm, pri, WILLOW_PRI_CLASS)? {
            return Ok(());
        }
        let (p_revive, old_pct) = read_finite_float(vm, pri, "RevivePct", WHAT)?;
        let val = Value::Float(pct);
        check_write(vm, pri, p_revive, &val, WHAT)?;
        if pct > old_pct && is_authority_role(vm, pawn, WHAT)? {
            if !headless_enabled(vm) {
                return Err(NotYet::not_read(SET_REVIVE_PCT_DIALOG_NOT_READ, RECORD).into());
            }
            vm.log.push(SET_REVIVE_PCT_DIALOG_HEADLESS_LINE.to_string());
        }
        vm.space.write(pri, PropAddr::scalar(p_revive), val)?;
        return Ok(());
    }
    if is_a(vm, pawn, WILLOW_AI_PAWN_CLASS)? {
        // UNVERIFIED (fitted): WillowAIPawn.RevivePct float field (§3.2.2).
        let (p_revive, _) = read_finite_float(vm, pawn, "RevivePct", WHAT)?;
        let val = Value::Float(pct);
        check_write(vm, pawn, p_revive, &val, WHAT)?;
        vm.space.write(pawn, PropAddr::scalar(p_revive), val)?;
        return Ok(());
    }
    // Base WillowPawn: no-op.
    Ok(())
}

fn pawn_set_revive_pct_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPawn.SetRevivePct";
    let me = receiver(c, WHAT)?;
    let pct = req_finite_float_arg(c, 0, WHAT)?;
    set_revive_pct(c.vm, me, pct)?;
    Ok(Value::None)
}

fn pawn_get_revive_pct_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPawn.GetRevivePct";
    let me = receiver(c, WHAT)?;
    Ok(Value::Float(get_revive_pct(c.vm, me)?))
}

fn player_pawn_set_revive_pct_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPlayerPawn.SetRevivePct";
    let me = receiver(c, WHAT)?;
    let pct = req_finite_float_arg(c, 0, WHAT)?;
    resident(c.vm, me, WHAT)?;
    if !is_a(c.vm, me, WILLOW_PLAYER_PAWN_CLASS)? {
        return Err(bad(WHAT, "receiver is not a WillowGame.WillowPlayerPawn"));
    }
    set_revive_pct(c.vm, me, pct)?;
    Ok(Value::None)
}

fn player_pawn_get_revive_pct_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPlayerPawn.GetRevivePct";
    let me = receiver(c, WHAT)?;
    resident(c.vm, me, WHAT)?;
    if !is_a(c.vm, me, WILLOW_PLAYER_PAWN_CLASS)? {
        return Err(bad(WHAT, "receiver is not a WillowGame.WillowPlayerPawn"));
    }
    Ok(Value::Float(get_revive_pct(c.vm, me)?))
}

fn ai_pawn_set_revive_pct_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowAIPawn.SetRevivePct";
    let me = receiver(c, WHAT)?;
    let pct = req_finite_float_arg(c, 0, WHAT)?;
    resident(c.vm, me, WHAT)?;
    if !is_a(c.vm, me, WILLOW_AI_PAWN_CLASS)? {
        return Err(bad(WHAT, "receiver is not a WillowGame.WillowAIPawn"));
    }
    set_revive_pct(c.vm, me, pct)?;
    Ok(Value::None)
}

fn ai_pawn_get_revive_pct_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowAIPawn.GetRevivePct";
    let me = receiver(c, WHAT)?;
    resident(c.vm, me, WHAT)?;
    if !is_a(c.vm, me, WILLOW_AI_PAWN_CLASS)? {
        return Err(bad(WHAT, "receiver is not a WillowGame.WillowAIPawn"));
    }
    Ok(Value::Float(get_revive_pct(c.vm, me)?))
}

// ---------------------------------------------------------------------------------------------------------------
// 3. WillowPlayerController.NotifyInstinctSkillAction(EInstinctSkillActions) (§3.2.3, §4.1 item 8)
// ---------------------------------------------------------------------------------------------------------------

/// Resolves `WorldInfo.Game.EffectiveNumPlayers` (fallback `1` if world or game is absent). Load-free, read-only.
fn effective_num_players(vm: &Vm, controller: ObjRef, what: &str) -> Result<i32, VmError> {
    let class = vm.space.heap.get(controller)?.class;
    let from_actor = if vm.space.prop(class, "WorldInfo").is_some() {
        read_object(vm, controller, "WorldInfo", what)?.1
    } else {
        None
    };
    let world_info = match from_actor {
        Some(wi) => Some(wi),
        None => world_info_from_actors(vm)?,
    };
    let Some(wi) = world_info else {
        return Ok(1);
    };
    resident(vm, wi, what)?;
    let (_, game) = read_object(vm, wi, "Game", what)?;
    let Some(game) = game else {
        return Ok(1);
    };
    resident(vm, game, what)?;
    let (_, count) = read_int(vm, game, "EffectiveNumPlayers", what)?;
    Ok(count)
}

/// Reads `GlobalsDefinition.KillSkillDurationsPerPlayers[effective_players - 1].Duration` (cooked `WillowGame.upk`
/// declares `ArrayProperty<StructProperty(GlobalsDefinition.KillSkillDuration { Players: Int, Duration: Float })>`),
/// or `0.0` if globals/definition are absent or `effective_players - 1` is out of range. Load-free, read-only.
fn kill_skill_base_duration(vm: &Vm, effective_players: i32, what: &str) -> Result<f32, VmError> {
    let Some(globals) = world_globals(vm)? else {
        return Ok(0.0);
    };
    resident(vm, globals, what)?;
    let (_, gdef) = read_object(vm, globals, "TheGlobalsDefinition", what)?;
    let Some(gdef) = gdef else {
        return Ok(0.0);
    };
    resident(vm, gdef, what)?;
    let (prop, kind) = scalar_prop(vm, gdef, "KillSkillDurationsPerPlayers", what)?;
    let PropKind::Array(elem_kind) = kind else {
        return Err(bad(
            what,
            format!("KillSkillDurationsPerPlayers is declared as {kind:?}, not an array"),
        ));
    };
    let PropKind::Struct(elem_sid) = *elem_kind else {
        return Err(bad(
            what,
            format!("KillSkillDurationsPerPlayers element is {elem_kind:?}, not a KillSkillDuration struct"),
        ));
    };
    // Validate the cooked KillSkillDuration struct schema (Players: Int, Duration: Float) even when the array is empty.
    let layout = vm
        .space
        .classes
        .struct_layout(elem_sid)
        .ok_or_else(|| bad(what, "KillSkillDuration struct layout missing"))?;
    let dur_name = vm
        .space
        .names
        .find("Duration")
        .ok_or_else(|| bad(what, "KillSkillDuration declares no Duration field"))?;
    let (_, dur_decl) = layout
        .field(dur_name)
        .ok_or_else(|| bad(what, "KillSkillDuration declares no Duration field"))?;
    if dur_decl.array_dim != 1 || !matches!(dur_decl.kind, PropKind::Float) {
        return Err(bad(what, "KillSkillDuration.Duration is not a scalar float"));
    }
    let players_name = vm
        .space
        .names
        .find("Players")
        .ok_or_else(|| bad(what, "KillSkillDuration declares no Players field"))?;
    let (_, players_decl) = layout
        .field(players_name)
        .ok_or_else(|| bad(what, "KillSkillDuration declares no Players field"))?;
    if players_decl.array_dim != 1 || !matches!(players_decl.kind, PropKind::Int) {
        return Err(bad(what, "KillSkillDuration.Players is not a scalar int"));
    }

    let val = vm.space.read(gdef, PropAddr::scalar(prop))?;
    let elems = val
        .elements()
        .ok_or_else(|| bad(what, format!("KillSkillDurationsPerPlayers holds {}, not an array", val.kind_name())))?;
    let Some(idx) = effective_players.checked_sub(1).and_then(|i| usize::try_from(i).ok()) else {
        return Ok(0.0);
    };
    let Some(entry) = elems.get(idx) else {
        return Ok(0.0);
    };
    let (dur_val, _) = struct_field(vm, entry, "Duration", what)?;
    match dur_val {
        Value::Float(d) if d.is_finite() => Ok(*d),
        Value::Float(d) => Err(bad(
            what,
            format!("KillSkillDurationsPerPlayers[{idx}].Duration holds non-finite float ({d})"),
        )),
        other => Err(bad(
            what,
            format!("KillSkillDurationsPerPlayers[{idx}].Duration holds {}, not a float", other.kind_name()),
        )),
    }
}

/// `WillowPlayerController.NotifyInstinctSkillAction(Action)` (UNVERIFIED in game; `KillSkillTimeRemaining`,
/// `DurationOfLastKillSkillActivation`, `KillSkillDurationMultiplier`, and `PlayerSkillTree` are `UNVERIFIED`
/// (fitted)).
///
/// - Preflight validates residency, receiver class, and all five controller fields before checking `action != 2`.
/// - `action != ISA_KILLED_ENEMY (2)` returns immediately with zero writes.
/// - `action == 2`: queries `PlayerSkillTree.HasTrainedASkillOfType(3)` (load-free lookup), updates or clears
///   `KillSkillTimeRemaining` (and `DurationOfLastKillSkillActivation` on fresh activation), invokes script
///   `UpdateKillSkills(true/false)` (rolling back `KillSkillTimeRemaining` to `0.0` if `UpdateKillSkills(true)`
///   returns false), and marks `bNetDirty = true`.
pub fn notify_instinct_skill_action(vm: &mut Vm, controller: ObjRef, action: u8) -> Result<(), VmError> {
    const WHAT: &str = "WillowPlayerController.NotifyInstinctSkillAction";
    // Write-free, load-free preflight on receiver and controller fields.
    resident(vm, controller, WHAT)?;
    if !is_a(vm, controller, WILLOW_PC_CLASS)? {
        return Err(bad(WHAT, "receiver is not a WillowGame.WillowPlayerController"));
    }
    // UNVERIFIED (fitted) field identities (§3.2.3).
    let (p_remaining, old_remaining) = read_finite_float(vm, controller, "KillSkillTimeRemaining", WHAT)?;
    let (p_last_duration, _) = read_finite_float(vm, controller, "DurationOfLastKillSkillActivation", WHAT)?;
    let (_, multiplier) = read_finite_float_or_attr(vm, controller, "KillSkillDurationMultiplier", WHAT)?;
    let (_, skill_tree) = read_object(vm, controller, "PlayerSkillTree", WHAT)?;
    let (p_dirty, _) = read_bool(vm, controller, "bNetDirty", WHAT)?;

    if action != ISA_KILLED_ENEMY {
        return Ok(());
    }

    // Query PlayerSkillTree for any trained Kill skill (ESkillType::Kill == 3), strictly before any writes.
    let has_kill = match skill_tree {
        None => false,
        Some(tree) => {
            resident(vm, tree, WHAT)?;
            if !is_a(vm, tree, PLAYER_SKILL_TREE_CLASS)? {
                return Err(bad(WHAT, "PlayerSkillTree is not a WillowGame.PlayerSkillTree"));
            }
            // Note: `HasTrainedASkillOfType` runs before write dry-runs under the assumption its target native is read-only.
            let f_has_trained = find_loaded_method(vm, tree, "HasTrainedASkillOfType", WHAT)?;
            match vm.call(f_has_trained, Some(tree), vec![Value::Byte(SKILL_TYPE_KILL)])?.ret {
                Value::Bool(b) => b,
                other => {
                    return Err(bad(
                        WHAT,
                        format!("HasTrainedASkillOfType returned {}, expected bool", other.kind_name()),
                    ));
                }
            }
        }
    };

    // Resolve duration on the has-kill path (load-free, write-free).
    let new_duration = if has_kill {
        let players = effective_num_players(vm, controller, WHAT)?;
        let base_duration = kill_skill_base_duration(vm, players, WHAT)?;
        let product = base_duration * multiplier;
        if !product.is_finite() {
            return Err(bad(
                WHAT,
                format!("computed kill-skill duration ({base_duration} * {multiplier}) is not finite"),
            ));
        }
        product
    } else {
        0.0
    };

    // Resolve UpdateKillSkills before any writes whenever this path will invoke it.
    let need_update_call = (!has_kill && old_remaining > 0.0) || (has_kill && old_remaining <= 0.0);
    let f_update = if need_update_call {
        Some(find_loaded_method(vm, controller, "UpdateKillSkills", WHAT)?)
    } else {
        None
    };

    // Dry-run all planned writes before committing anything.
    check_write(vm, controller, p_remaining, &Value::Float(new_duration), WHAT)?;
    if has_kill && old_remaining <= 0.0 {
        check_write(vm, controller, p_last_duration, &Value::Float(new_duration), WHAT)?;
        check_write(vm, controller, p_remaining, &Value::Float(0.0), WHAT)?;
    }
    check_write(vm, controller, p_dirty, &Value::Bool(true), WHAT)?;

    // Commit writes and invoke UpdateKillSkills in §3.2.3 order.
    let before = Counters::read(vm);
    if !has_kill {
        vm.space
            .write(controller, PropAddr::scalar(p_remaining), Value::Float(0.0))?;
        if let Some(f) = f_update {
            vm.call(f, Some(controller), vec![Value::Bool(false)])
                .map_err(|e| crate::links5_13_14::counted_prefix(vm, before, e))?;
        }
        vm.space
            .write(controller, PropAddr::scalar(p_dirty), Value::Bool(true))?;
        return Ok(());
    }

    vm.space
        .write(controller, PropAddr::scalar(p_remaining), Value::Float(new_duration))?;
    if let Some(f) = f_update {
        vm.space
            .write(controller, PropAddr::scalar(p_last_duration), Value::Float(new_duration))?;
        let ret = vm
            .call(f, Some(controller), vec![Value::Bool(true)])
            .map_err(|e| crate::links5_13_14::counted_prefix(vm, before, e))?
            .ret;
        let activated = match ret {
            Value::Bool(b) => b,
            other => {
                return Err(bad(
                    WHAT,
                    format!("UpdateKillSkills(true) returned {}, expected bool", other.kind_name()),
                ));
            }
        };
        if !activated {
            vm.space
                .write(controller, PropAddr::scalar(p_dirty), Value::Bool(true))?;
            vm.space
                .write(controller, PropAddr::scalar(p_remaining), Value::Float(0.0))?;
            return Ok(());
        }
    }
    vm.space
        .write(controller, PropAddr::scalar(p_dirty), Value::Bool(true))?;
    Ok(())
}

fn notify_instinct_skill_action_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPlayerController.NotifyInstinctSkillAction";
    let me = receiver(c, WHAT)?;
    let action = req_byte_arg(c, 0, WHAT)?;
    notify_instinct_skill_action(c.vm, me, action)?;
    Ok(Value::None)
}

// ---------------------------------------------------------------------------------------------------------------
// 4. Presentation & telemetry stand-ins (Hub rulings 1 and 2 of 2026-12-04-29) + LocalPlayer NotRead
// ---------------------------------------------------------------------------------------------------------------

/// `WillowHUDGFxMovie.DisplaySecondWind()` (§3.2.5, Hub ruling 1, UNVERIFIED).
pub fn display_second_wind(vm: &mut Vm, movie: ObjRef) -> Result<(), VmError> {
    const WHAT: &str = "WillowHUDGFxMovie.DisplaySecondWind";
    resident(vm, movie, WHAT)?;
    if !is_a(vm, movie, HUD_GFX_MOVIE_CLASS)? {
        return Err(bad(WHAT, "receiver is not a WillowGame.WillowHUDGFxMovie"));
    }
    if !headless_enabled(vm) {
        return Err(NotYet::not_ported(DISPLAY_SECOND_WIND_NOT_PORTED, RECORD).into());
    }
    vm.log.push(DISPLAY_SECOND_WIND_HEADLESS_LINE.to_string());
    Ok(())
}

fn display_second_wind_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowHUDGFxMovie.DisplaySecondWind";
    let me = receiver(c, WHAT)?;
    display_second_wind(c.vm, me)?;
    Ok(Value::None)
}

/// `WillowHUDGFxMovie.DisplayGenericRevive(ReviveDef, OtherPRI, bIsOtherEventParticipant)` (§3.2.5, Hub ruling 1,
/// UNVERIFIED).
pub fn display_generic_revive(
    vm: &mut Vm,
    movie: ObjRef,
    revive_def: Option<ObjRef>,
    other_pri: Option<ObjRef>,
    _is_other_participant: bool,
) -> Result<(), VmError> {
    const WHAT: &str = "WillowHUDGFxMovie.DisplayGenericRevive";
    resident(vm, movie, WHAT)?;
    if !is_a(vm, movie, HUD_GFX_MOVIE_CLASS)? {
        return Err(bad(WHAT, "receiver is not a WillowGame.WillowHUDGFxMovie"));
    }
    if let Some(def) = revive_def {
        resident(vm, def, WHAT)?;
    }
    if let Some(pri) = other_pri {
        resident(vm, pri, WHAT)?;
    }
    if !headless_enabled(vm) {
        return Err(NotYet::not_ported(DISPLAY_GENERIC_REVIVE_NOT_PORTED, RECORD).into());
    }
    vm.log.push(DISPLAY_GENERIC_REVIVE_HEADLESS_LINE.to_string());
    Ok(())
}

fn display_generic_revive_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowHUDGFxMovie.DisplayGenericRevive";
    let me = receiver(c, WHAT)?;
    let revive_def = opt_object_arg(c, 0, WHAT)?;
    let other_pri = opt_object_arg(c, 1, WHAT)?;
    let is_other = opt_bool_arg(c, 2, WHAT)?;
    display_generic_revive(c.vm, me, revive_def, other_pri, is_other)?;
    Ok(Value::None)
}

/// Counts resident `Engine.PrimitiveComponent` entries in `pawn.InstanceDataState.Data` with `Type == 5`.
/// Strictly validates the `InstanceDataState` -> `Data` -> `Type` / `ComponentData.Component` schema.
fn count_instance_data_primitive_components(vm: &Vm, pawn: ObjRef, what: &str) -> Result<usize, VmError> {
    let (prop, kind) = scalar_prop(vm, pawn, "InstanceDataState", what)?;
    if !matches!(kind, PropKind::Struct(_)) {
        return Err(bad(what, format!("InstanceDataState is declared as {kind:?}, not a struct")));
    }
    let state = vm.space.read(pawn, PropAddr::scalar(prop))?;
    let (data_val, data_kind) = struct_field(vm, state, "Data", what)?;
    let PropKind::Array(elem_kind) = data_kind else {
        return Err(bad(
            what,
            format!("InstanceDataState.Data is declared as {data_kind:?}, not an array"),
        ));
    };
    let PropKind::Struct(union_ty) = *elem_kind else {
        return Err(bad(
            what,
            format!("InstanceDataState.Data element is {elem_kind:?}, not a struct"),
        ));
    };
    // Validate union and ComponentData declarations even when Data is empty.
    let union_layout = vm
        .space
        .classes
        .struct_layout(union_ty)
        .ok_or_else(|| bad(what, "InstanceDataState.Data struct layout missing"))?;
    let type_id = vm
        .space
        .names
        .find("Type")
        .ok_or_else(|| bad(what, "InstanceDataState.Data declares no Type field"))?;
    let (_, type_decl) = union_layout
        .field(type_id)
        .ok_or_else(|| bad(what, "InstanceDataState.Data declares no Type field"))?;
    if type_decl.array_dim != 1 || !matches!(type_decl.kind, PropKind::Byte { .. }) {
        return Err(bad(what, "InstanceDataState.Data.Type is not a scalar byte"));
    }
    let comp_data_id = vm
        .space
        .names
        .find("ComponentData")
        .ok_or_else(|| bad(what, "InstanceDataState.Data declares no ComponentData field"))?;
    let (_, comp_data_decl) = union_layout
        .field(comp_data_id)
        .ok_or_else(|| bad(what, "InstanceDataState.Data declares no ComponentData field"))?;
    let PropKind::Struct(comp_ty) = comp_data_decl.kind else {
        return Err(bad(what, "InstanceDataState.Data.ComponentData is not a struct"));
    };
    if comp_data_decl.array_dim != 1 {
        return Err(bad(what, "InstanceDataState.Data.ComponentData is not scalar"));
    }
    let comp_layout = vm
        .space
        .classes
        .struct_layout(comp_ty)
        .ok_or_else(|| bad(what, "ComponentData struct layout missing"))?;
    let comp_id = vm
        .space
        .names
        .find("Component")
        .ok_or_else(|| bad(what, "ComponentData declares no Component field"))?;
    let (_, comp_decl) = comp_layout
        .field(comp_id)
        .ok_or_else(|| bad(what, "ComponentData declares no Component field"))?;
    if comp_decl.array_dim != 1 || !matches!(comp_decl.kind, PropKind::Object { .. }) {
        return Err(bad(what, "ComponentData.Component is not a scalar object"));
    }

    let entries = data_val
        .elements()
        .ok_or_else(|| bad(what, format!("InstanceDataState.Data holds {}, not an array", data_val.kind_name())))?;
    let mut primitive_count = 0usize;
    for entry in entries {
        let (ty_val, _) = struct_field(vm, entry, "Type", what)?;
        let Value::Byte(ty) = *ty_val else {
            return Err(bad(what, format!("InstanceDataState.Data.Type holds {}, not a byte", ty_val.kind_name())));
        };
        if ty != INSTANCE_DATA_TYPE_COMPONENT {
            continue;
        }
        let (comp_data, _) = struct_field(vm, entry, "ComponentData", what)?;
        let (comp_val, _) = struct_field(vm, comp_data, "Component", what)?;
        let comp = match comp_val {
            Value::Object(o) => *o,
            Value::None => None,
            other => return Err(bad(what, format!("ComponentData.Component holds {}, not an object", other.kind_name()))),
        };
        let Some(comp) = comp else {
            continue;
        };
        resident(vm, comp, what)?;
        // UNVERIFIED: `#851` §3.2.5 notes an owner-visibility ignore flag per ComponentData entry, but its property
        // name is unread in tracked records; conservatively count every resident PrimitiveComponent entry rather than
        // inventing a field name.
        if is_a(vm, comp, PRIMITIVE_COMPONENT_CLASS)? {
            primitive_count += 1;
        }
    }
    Ok(primitive_count)
}

/// `WillowPawn.SetInstanceDataOwnerVisibility(bool)` (§3.2.5, §4.2, Hub ruling 1, UNVERIFIED):
/// clean no-op when no `PrimitiveComponent` entries exist; when present, refuses with typed `NotPorted` unless
/// [`HeadlessSecondWindPresentationNoOp`] is enabled (in which case it logs and no-ops). The per-entry
/// owner-visibility ignore flag from `#851` §3.2.5 has no recorded field name (unread), so all resident
/// `PrimitiveComponent` entries conservatively count.
pub fn set_instance_data_owner_visibility(vm: &mut Vm, pawn: ObjRef, visible: bool) -> Result<(), VmError> {
    const WHAT: &str = "WillowPawn.SetInstanceDataOwnerVisibility";
    resident(vm, pawn, WHAT)?;
    if !is_a(vm, pawn, WILLOW_PAWN_CLASS)? {
        return Err(bad(WHAT, "receiver is not a WillowGame.WillowPawn"));
    }
    let count = count_instance_data_primitive_components(vm, pawn, WHAT)?;
    if count == 0 {
        return Ok(());
    }
    if !headless_enabled(vm) {
        return Err(NotYet::not_ported(SET_INSTANCE_DATA_OWNER_VISIBILITY_NOT_PORTED, RECORD).into());
    }
    vm.log.push(format!(
        "{SET_INSTANCE_DATA_OWNER_VISIBILITY_HEADLESS_PREFIX} for {count} PrimitiveComponent(s) \
         (bVisible={visible}; headless presentation stand-in, hub ruling 1 of 2026-12-04-29; UNVERIFIED)"
    ));
    Ok(())
}

fn set_instance_data_owner_visibility_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPawn.SetInstanceDataOwnerVisibility";
    let me = receiver(c, WHAT)?;
    let visible = req_bool_arg(c, 0, WHAT)?;
    set_instance_data_owner_visibility(c.vm, me, visible)?;
    Ok(Value::None)
}

/// `WillowPlayerPawn.UpdateInjuredOverrideAnimNode()` (§3.2.5, §4.2, Hub ruling 1, UNVERIFIED):
/// clean no-op when `Mesh` is `None`; when non-`None`, refuses with typed `NotPorted` unless
/// [`HeadlessSecondWindPresentationNoOp`] is enabled (in which case it logs and no-ops).
pub fn update_injured_override_anim_node(vm: &mut Vm, pawn: ObjRef) -> Result<(), VmError> {
    const WHAT: &str = "WillowPlayerPawn.UpdateInjuredOverrideAnimNode";
    resident(vm, pawn, WHAT)?;
    if !is_a(vm, pawn, WILLOW_PLAYER_PAWN_CLASS)? {
        return Err(bad(WHAT, "receiver is not a WillowGame.WillowPlayerPawn"));
    }
    let (_, mesh) = read_object(vm, pawn, "Mesh", WHAT)?;
    let Some(mesh) = mesh else {
        return Ok(());
    };
    resident(vm, mesh, WHAT)?;
    let (_, override_count) = read_int(vm, pawn, "UseInjuredDefinitionOverride", WHAT)?;
    if !headless_enabled(vm) {
        return Err(NotYet::not_ported(UPDATE_INJURED_OVERRIDE_ANIM_NOT_PORTED, RECORD).into());
    }
    let slot = if override_count > 0 { 0 } else { 1 };
    vm.log.push(format!(
        "{UPDATE_INJURED_OVERRIDE_ANIM_HEADLESS_PREFIX} (active child slot {slot}; \
         headless presentation stand-in, hub ruling 1 of 2026-12-04-29; UNVERIFIED)"
    ));
    Ok(())
}

fn update_injured_override_anim_node_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPlayerPawn.UpdateInjuredOverrideAnimNode";
    let me = receiver(c, WHAT)?;
    update_injured_override_anim_node(c.vm, me)?;
    Ok(Value::None)
}

fn read_byte(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<u8, VmError> {
    let (prop, kind) = scalar_prop(vm, o, name, what)?;
    if !matches!(kind, PropKind::Byte { .. }) {
        return Err(bad(what, format!("{name} is declared as {kind:?}, not a byte")));
    }
    match vm.space.read(o, PropAddr::scalar(prop))? {
        Value::Byte(b) => Ok(*b),
        other => Err(bad(what, format!("{name} holds {}, not a byte", other.kind_name()))),
    }
}

/// Maps `WillowWeapon.DefinitionData.WeaponTypeDefinition.WeaponType` (`EWeaponType`) to `EDamageCauserType`
/// (`#851` §2.3, UNVERIFIED). Notice `WT_SMG (2) -> 5` and `WT_AssaultRifle (4) -> 3`.
fn weapon_causer_type(vm: &Vm, weapon: ObjRef, what: &str) -> Result<u8, VmError> {
    let (p_def, kind) = scalar_prop(vm, weapon, "DefinitionData", what)?;
    if !matches!(kind, PropKind::Struct(_)) {
        return Err(bad(what, format!("DefinitionData is declared as {kind:?}, not a struct")));
    }
    let def_data = vm.space.read(weapon, PropAddr::scalar(p_def))?;
    let (wt_val, wt_kind) = struct_field(vm, def_data, "WeaponTypeDefinition", what)?;
    if !matches!(wt_kind, PropKind::Object { .. }) {
        return Err(bad(
            what,
            format!("DefinitionData.WeaponTypeDefinition is declared as {wt_kind:?}, not an object"),
        ));
    }
    let wt_def = match wt_val {
        Value::Object(o) => *o,
        Value::None => None,
        other => {
            return Err(bad(
                what,
                format!("DefinitionData.WeaponTypeDefinition holds {}, not an object", other.kind_name()),
            ));
        }
    };
    let Some(wt_def) = wt_def else {
        return Ok(0);
    };
    resident(vm, wt_def, what)?;
    let wt = read_byte(vm, wt_def, "WeaponType", what)?;
    Ok(match wt {
        0 => 1,  // WT_Pistol -> DAMAGE_CAUSER_TYPE_Pistol
        1 => 2,  // WT_Shotgun -> DAMAGE_CAUSER_TYPE_Shotgun
        2 => 5,  // WT_SMG -> DAMAGE_CAUSER_TYPE_SMG
        3 => 4,  // WT_SniperRifle -> DAMAGE_CAUSER_TYPE_SniperRifle
        4 => 3,  // WT_AssaultRifle -> DAMAGE_CAUSER_TYPE_AssaultRifle
        5 => 12, // WT_RocketLauncher -> DAMAGE_CAUSER_TYPE_Launcher
        _ => 0,  // DAMAGE_CAUSER_TYPE_Unknown
    })
}

/// Shared `DamageCauserType` (`EDamageCauserType`) classifier from `#851` §2.3 (read-only, load-free, UNVERIFIED).
fn classify_damage_causer_type(
    vm: &Vm,
    damage_type_class: Option<ClassId>,
    damage_causer: Option<ObjRef>,
    what: &str,
) -> Result<u8, VmError> {
    let mut causer_type: u8 = 0;
    let mut cand = damage_causer;

    if let Some(actor) = cand
        && !is_a(vm, actor, ENGINE_PROJECTILE_CLASS)?
        && is_a(vm, actor, WILLOW_DAMAGE_AREA_CLASS)?
    {
        if let (_, Some(owner)) = read_object(vm, actor, "Owner", what)? {
            resident(vm, owner, what)?;
            if is_a(vm, owner, ENGINE_PROJECTILE_CLASS)? {
                cand = Some(owner);
            } else if is_a(vm, owner, ENGINE_VEHICLE_CLASS)? {
                causer_type = 9; // DAMAGE_CAUSER_TYPE_VehicleWeapon
            }
        }
    }

    if causer_type == 0
        && let Some(actor) = cand
    {
        if is_a(vm, actor, ENGINE_PROJECTILE_CLASS)? {
            if let (_, Some(inst)) = read_object(vm, actor, "Instigator", what)? {
                resident(vm, inst, what)?;
                if is_a(vm, inst, ENGINE_VEHICLE_CLASS)? {
                    causer_type = 9; // DAMAGE_CAUSER_TYPE_VehicleWeapon
                } else if is_a(vm, actor, WILLOW_PROJECTILE_CLASS)? {
                    if let (_, Some(pdef)) = read_object(vm, actor, "Definition", what)? {
                        resident(vm, pdef, what)?;
                        let ptype = read_byte(vm, pdef, "ProjectileType", what)?;
                        causer_type = match ptype {
                            0 => {
                                let likeness = read_object(vm, actor, "GearLikenessActor", what)?.1;
                                let src = match likeness {
                                    Some(a) => Some(a),
                                    None => read_object(vm, actor, "Owner", what)?.1,
                                };
                                if let Some(w) = src {
                                    resident(vm, w, what)?;
                                    if is_a(vm, w, WILLOW_WEAPON_CLASS)? {
                                        weapon_causer_type(vm, w, what)?
                                    } else {
                                        0
                                    }
                                } else {
                                    0
                                }
                            }
                            1 => 6,  // PROJECTILE_TYPE_Frag_Grenade
                            2 => 7,  // PROJECTILE_TYPE_Protean_Grenade
                            3 => 12, // PROJECTILE_TYPE_Rocket -> Launcher
                            _ => 0,
                        };
                    }
                }
            }
        } else if is_a(vm, actor, WILLOW_WEAPON_CLASS)? {
            if is_a(vm, actor, WILLOW_VEHICLE_WEAPON_CLASS)? {
                causer_type = 9; // DAMAGE_CAUSER_TYPE_VehicleWeapon
            } else if is_a(vm, actor, WILLOW_TURRET_WEAPON_CLASS)? {
                causer_type = 11; // DAMAGE_CAUSER_TYPE_Turret
            } else {
                causer_type = weapon_causer_type(vm, actor, what)?;
            }
        } else if is_a(vm, actor, ENGINE_VEHICLE_CLASS)? {
            causer_type = 8; // DAMAGE_CAUSER_TYPE_Vehicle
        }
    }

    // Overrides applied after actor classification (#851 §2.3).
    if let Some(cls) = damage_type_class
        && class_is_loaded(vm, cls, MELEE_SOURCE_CLASS)
    {
        causer_type = 10; // DAMAGE_CAUSER_TYPE_Melee
    }
    if let Some(actor) = cand
        && is_a(vm, actor, WILLOW_AI_PAWN_CLASS)?
        && read_object(vm, actor, "PlayerMaster", what)?.1.is_some()
    {
        causer_type = 11; // DAMAGE_CAUSER_TYPE_Turret (minion)
    }

    Ok(causer_type)
}

/// Classifies the resolved Second Wind stat category (`#851` §2.3 & §3.2.4, read-only, load-free, UNVERIFIED).
/// Returns `Ok(None)` when the kill produces no Second Wind stat increment (status elements other than 1/2/4 or
/// missing definition; `DamageCauserType` 0 or 8-11), which is a silent no-op.
fn second_wind_stat_category(
    vm: &Vm,
    damage_type_class: Option<ClassId>,
    damage_type_def: Option<ObjRef>,
    damage_causer: Option<ObjRef>,
    what: &str,
) -> Result<Option<&'static str>, VmError> {
    if let Some(cls) = damage_type_class
        && class_is_loaded(vm, cls, STATUS_EFFECT_SOURCE_CLASS)
    {
        let Some(def) = damage_type_def else {
            return Ok(None);
        };
        if !is_a(vm, def, WILLOW_DAMAGE_TYPE_DEF_CLASS)? {
            return Ok(None);
        }
        let elem = read_byte(vm, def, "DamageType", what)?;
        return Ok(match elem {
            1 => Some("status_effect:incendiary"),
            2 => Some("status_effect:shock"),
            4 => Some("status_effect:corrosive"),
            _ => None,
        });
    }
    let causer_type = classify_damage_causer_type(vm, damage_type_class, damage_causer, what)?;
    Ok(match causer_type {
        1 => Some("causer:pistol"),
        2 => Some("causer:shotgun"),
        3 => Some("causer:assault_rifle"),
        4 => Some("causer:sniper_rifle"),
        5 => Some("causer:smg"),
        6 => Some("causer:frag_grenade"),
        7 => Some("causer:protean_grenade"),
        12 => Some("causer:launcher"),
        13..=16 => Some("causer:special"),
        // Values 0 (Unknown) and 8-11 (Vehicle, VehicleWeapon, Melee, Turret/minion) do nothing (§3.2.4).
        _ => None,
    })
}

/// `WillowPlayerStats.IncrementPlayerSecondWindStat(DamageTypeClass, DamageTypeDef, DamageCauser)` (§2.3, §3.2.4,
/// §4.2, Hub ruling 2, UNVERIFIED): non-incrementing classifications (non-1/2/4 status elements, missing status
/// definition, `DamageCauserType` 0 and 8-11) are silent no-ops even when opt-in is off; incrementing
/// classifications (status elements 1/2/4, `DamageCauserType` 1-7 and 12-16) refuse with typed `NotPorted` when
/// [`HeadlessSecondWindPresentationNoOp`] is off, or log the resolved stat category and no-op when enabled.
pub fn increment_player_second_wind_stat(
    vm: &mut Vm,
    stats: ObjRef,
    damage_type_class: Option<ClassId>,
    damage_type_def: Option<ObjRef>,
    damage_causer: Option<ObjRef>,
) -> Result<(), VmError> {
    const WHAT: &str = "WillowPlayerStats.IncrementPlayerSecondWindStat";
    resident(vm, stats, WHAT)?;
    if !is_a(vm, stats, PLAYER_STATS_CLASS)? {
        return Err(bad(WHAT, "receiver is not a WillowGame.WillowPlayerStats"));
    }
    if let Some(def) = damage_type_def {
        resident(vm, def, WHAT)?;
    }
    if let Some(causer) = damage_causer {
        resident(vm, causer, WHAT)?;
    }
    let Some(category) = second_wind_stat_category(vm, damage_type_class, damage_type_def, damage_causer, WHAT)? else {
        return Ok(());
    };
    if !headless_enabled(vm) {
        return Err(NotYet::not_ported(INCREMENT_SECOND_WIND_STAT_NOT_PORTED, RECORD).into());
    }
    vm.log.push(format!(
        "{INCREMENT_SECOND_WIND_STAT_HEADLESS_PREFIX} (category={category}; \
         headless telemetry stand-in, hub ruling 2 of 2026-12-04-29; UNVERIFIED)"
    ));
    Ok(())
}

fn increment_player_second_wind_stat_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPlayerStats.IncrementPlayerSecondWindStat";
    let me = receiver(c, WHAT)?;
    let damage_type_class = opt_class_arg(c, 0, WHAT)?;
    let damage_type_def = opt_object_arg(c, 1, WHAT)?;
    let damage_causer = opt_object_or_iface_arg(c, 2, WHAT)?;
    increment_player_second_wind_stat(c.vm, me, damage_type_class, damage_type_def, damage_causer)?;
    Ok(Value::None)
}

/// `LocalPlayer.ClearPostProcessSettingsOverride(optional float BlendOutTime)` (§3.2.5, §4.2, Hub ruling 1):
/// stays typed `NotYet { NotRead }` whenever a resident `LocalPlayer` is present, regardless of
/// [`HeadlessSecondWindPresentationNoOp`].
pub fn clear_post_process_settings_override(
    vm: &Vm,
    local_player: ObjRef,
    blend_out_time: Option<f32>,
) -> Result<(), VmError> {
    const WHAT: &str = "LocalPlayer.ClearPostProcessSettingsOverride";
    if let Some(t) = blend_out_time
        && !t.is_finite()
    {
        return Err(bad(WHAT, format!("BlendOutTime is not finite ({t})")));
    }
    resident(vm, local_player, WHAT)?;
    if !is_a(vm, local_player, LOCAL_PLAYER_CLASS)? {
        return Err(bad(WHAT, "receiver is not an Engine.LocalPlayer"));
    }
    Err(NotYet::not_read(CLEAR_POST_PROCESS_OVERRIDE_NOT_READ, RECORD).into())
}

fn clear_post_process_settings_override_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "LocalPlayer.ClearPostProcessSettingsOverride";
    let me = receiver(c, WHAT)?;
    let blend_out = opt_finite_float_arg(c, 0, WHAT)?;
    clear_post_process_settings_override(c.vm, me, blend_out)?;
    Ok(Value::None)
}

#[cfg(test)]
#[path = "second_wind_tests.rs"]
mod tests;
