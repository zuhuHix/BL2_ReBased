//! Owner: lane IMPL-L3-L5-TAIL-AND-UNINIT-SKILL-TREE. Clean-room `ParityMode::Off` bindings for
//! `docs/verification/NATIVE_L3_L5_TAIL.md` §§2 and 4 (PR #886, decision 2026-12-05-13). AI-assisted (Antigravity /
//! Claude Opus 5.5).
//!
//! **Every rule here is UNVERIFIED in the running game.** `ParityMode::Reference` binds nothing and stays unchanged.
//! All preflight checks are write-free, load-free, and RNG-free; every write is dry-run with `Heap::check_write_in`
//! before committing, and any refusal after a write carries `"stopped after partial writes: "`.
//!
//! Bound in `ParityMode::Off` only:
//! - §2 `WillowGame.CombatMusicManager.EnemyTargetChanged` (pure reflected `TargetedPlayerStates` + `ModifyThreat`
//!   bookkeeping; zero Wwise/audio calls);
//! - §4.1 `WillowGame.WillowRadarManager.RemoveDynamicIcon` (`ROLE_Authority` fixed-array icon clear + `bNetDirty`);
//! - §4.2 `WillowGame.HitRegionHelper.GetHitRegionFromBoneName` (read-only `RegionBoneNames` scan);
//! - §4.3 `WillowGame.WillowObstacleUtility.UnRegisterObstacle` (`IDynamicObstacle` filter over `Obstacles`);
//! - §4.4 `WillowGame.WillowDamageTypeDefinition.{ApplyUpwardMomentum, GetUpwardMomentumScale,
//!   GetRigidBodyMomentumScale}`;
//! - §4.5 `WillowGame.WillowAIPawn.SetVehicleRBActorEnabled` (replaces `death::PRESENTATION_NO_OPS` in Off only:
//!   exact native no-op when `false` with `PhysicsVehicleCollisionBody == None` or `true` when already set, else
//!   typed `LayerAbsent` for PhysX rigid-body scene);
//! - §4.6 `Engine.PrimitiveComponent.AddImpulse` and `Engine.SkeletalMeshComponent.AddImpulse` (argument validation +
//!   exact native no-op with no live PhysX actor or cloth);
//! - §4.7 `WillowGame.WillowPawn.Uncharm` (no-op when `CharmedParent == None`, else typed `NotRead`);
//! - §4.8 `WillowGame.WillowAIDefinition.OnRevivedPlayerMaster` and `GearboxFramework.AIDefinition.OnKilledPawn`
//!   (`BehaviorKernel` / combat provider-event dispatch);
//! - §4.9 `Engine.GearboxEngineGlobals.NotifyActorDied`, `GearboxFramework.GearboxGlobals.NotifyActorDied`, and
//!   `WillowGame.WillowGlobals.NotifyActorDied` (`ThePopulationMaster != None` -> `NotRead`; `ITargetable`
//!   unregistration from `TheTargetableList`);
//! - §4.10 `Engine.SeqAct_Latent.AbortFor` and `Engine.Actor.SetNetUpdateTime`;
//! - §4.11 `WillowGame.WillowPlayerController.GetWillowPlayerPawn` (`None` or resident `WillowPlayerPawn`, else
//!   `NotRead` for vehicle/proxy unwrapping).

use std::rc::Rc;

use ow_behavior::kernel::{PayloadElement, natives as kernel_natives};
use ow_behavior::provider::{self, BehaviorError};
use ow_core::{DetMap, NotYet, ParityMode};
use ow_object::ids::{NameId, ObjRef, PropAddr, PropId};
use ow_object::layout::{PropKind, StructLayout};
use ow_object::value::Value;
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;
use ow_world::pools::after_partial_writes;

use crate::death::{BehaviorEvent, BehaviorTarget};
use crate::hit::{bind_fn, this, with_state};

/// Where these rules are recorded.
pub const RECORD: &str = "docs/verification/NATIVE_L3_L5_TAIL.md";

/// Native paths bound by this module in `ParityMode::Off` (keep-existing).
pub const ENEMY_TARGET_CHANGED: &str = "WillowGame.CombatMusicManager.EnemyTargetChanged";
pub const REMOVE_DYNAMIC_ICON: &str = "WillowGame.WillowRadarManager.RemoveDynamicIcon";
pub const GET_HIT_REGION_FROM_BONE_NAME: &str = "WillowGame.HitRegionHelper.GetHitRegionFromBoneName";
pub const UNREGISTER_OBSTACLE: &str = "WillowGame.WillowObstacleUtility.UnRegisterObstacle";
pub const APPLY_UPWARD_MOMENTUM: &str = "WillowGame.WillowDamageTypeDefinition.ApplyUpwardMomentum";
pub const GET_UPWARD_MOMENTUM_SCALE: &str = "WillowGame.WillowDamageTypeDefinition.GetUpwardMomentumScale";
pub const GET_RIGID_BODY_MOMENTUM_SCALE: &str = "WillowGame.WillowDamageTypeDefinition.GetRigidBodyMomentumScale";
pub const SET_VEHICLE_RB_ACTOR_ENABLED: &str = "WillowGame.WillowAIPawn.SetVehicleRBActorEnabled";
pub const PRIMITIVE_ADD_IMPULSE: &str = "Engine.PrimitiveComponent.AddImpulse";
pub const SKELETAL_ADD_IMPULSE: &str = "Engine.SkeletalMeshComponent.AddImpulse";
pub const UNCHARM: &str = "WillowGame.WillowPawn.Uncharm";
pub const ON_REVIVED_PLAYER_MASTER: &str = "WillowGame.WillowAIDefinition.OnRevivedPlayerMaster";
pub const ON_KILLED_PAWN: &str = "GearboxFramework.AIDefinition.OnKilledPawn";
pub const ENGINE_GLOBALS_NOTIFY_ACTOR_DIED: &str = "Engine.GearboxEngineGlobals.NotifyActorDied";
pub const GEARBOX_GLOBALS_NOTIFY_ACTOR_DIED: &str = "GearboxFramework.GearboxGlobals.NotifyActorDied";
pub const WILLOW_GLOBALS_NOTIFY_ACTOR_DIED: &str = "WillowGame.WillowGlobals.NotifyActorDied";
pub const SEQ_ACT_LATENT_ABORT_FOR: &str = "Engine.SeqAct_Latent.AbortFor";
pub const ACTOR_SET_NET_UPDATE_TIME: &str = "Engine.Actor.SetNetUpdateTime";
pub const GET_WILLOW_PLAYER_PAWN: &str = "WillowGame.WillowPlayerController.GetWillowPlayerPawn";

const IDYNAMIC_OBSTACLE_CLASS: &str = "WillowGame.IDynamicObstacle";
const ITARGETABLE_CLASS: &str = "Engine.ITargetable";
const WILLOW_PLAYER_PAWN_CLASS: &str = "WillowGame.WillowPlayerPawn";
const ROLE_AUTHORITY_FALLBACK: u8 = 3;

/// Binds the L3/L5 tail natives in `ParityMode::Off` only (`ParityMode::Reference` binds nothing).
pub fn register(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    bind_fn(vm, ENEMY_TARGET_CHANGED, enemy_target_changed)?;
    bind_fn(vm, REMOVE_DYNAMIC_ICON, remove_dynamic_icon)?;
    bind_fn(vm, GET_HIT_REGION_FROM_BONE_NAME, get_hit_region_from_bone_name)?;
    bind_fn(vm, UNREGISTER_OBSTACLE, unregister_obstacle)?;
    bind_fn(vm, APPLY_UPWARD_MOMENTUM, apply_upward_momentum)?;
    bind_fn(vm, GET_UPWARD_MOMENTUM_SCALE, get_upward_momentum_scale)?;
    bind_fn(vm, GET_RIGID_BODY_MOMENTUM_SCALE, get_rigid_body_momentum_scale)?;
    bind_fn(vm, SET_VEHICLE_RB_ACTOR_ENABLED, set_vehicle_rb_actor_enabled)?;
    bind_fn(vm, PRIMITIVE_ADD_IMPULSE, add_impulse)?;
    bind_fn(vm, SKELETAL_ADD_IMPULSE, add_impulse)?;
    bind_fn(vm, UNCHARM, uncharm)?;
    bind_fn(vm, ON_REVIVED_PLAYER_MASTER, on_revived_player_master)?;
    bind_fn(vm, ON_KILLED_PAWN, on_killed_pawn)?;
    bind_fn(vm, ENGINE_GLOBALS_NOTIFY_ACTOR_DIED, notify_actor_died_engine_base)?;
    bind_fn(vm, GEARBOX_GLOBALS_NOTIFY_ACTOR_DIED, notify_actor_died_subclass)?;
    bind_fn(vm, WILLOW_GLOBALS_NOTIFY_ACTOR_DIED, notify_actor_died_subclass)?;
    bind_fn(vm, SEQ_ACT_LATENT_ABORT_FOR, seq_act_latent_abort_for)?;
    bind_fn(vm, ACTOR_SET_NET_UPDATE_TIME, actor_set_net_update_time)?;
    bind_fn(vm, GET_WILLOW_PLAYER_PAWN, get_willow_player_pawn)?;
    // Warm interface classes at setup time in cooked-package worlds so runtime interface queries stay strictly load-free.
    if vm.defs.code().classes().next().is_some() {
        let _ = vm.find_class_if_present(IDYNAMIC_OBSTACLE_CLASS);
        let _ = vm.find_class_if_present(ITARGETABLE_CLASS);
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------
// Shared strict read-only preflight helpers (write-free, load-free)
// ---------------------------------------------------------------------------------------------------------------

fn bad(what: &str, message: impl Into<String>) -> VmError {
    VmError::Script {
        function: what.to_string(),
        message: format!("{what}: {}", message.into()),
    }
}

fn require_resident(vm: &Vm, obj: ObjRef, label: &str, what: &str) -> Result<(), VmError> {
    let entry = vm.space.heap.get(obj)?;
    let short_slots = vm
        .space
        .classes
        .get_layout(entry.class)
        .is_some_and(|l| entry.slots.len() < l.slot_count() as usize);
    if short_slots || vm.defs.is_unloaded(&vm.space, obj) || vm.defs.is_failed(&vm.space, obj) {
        return Err(
            NotYet::not_read(format!("{what}: {label} is not resident (a load is a write)"), RECORD).into(),
        );
    }
    Ok(())
}

fn is_a_loaded(vm: &Vm, obj: ObjRef, class_path: &str) -> Result<bool, VmError> {
    let mut cursor = Some(vm.space.heap.get(obj)?.class);
    let mut steps = 0usize;
    while let Some(c) = cursor {
        if steps >= 256 {
            break;
        }
        steps += 1;
        let Some(layout) = vm.space.classes.get_layout(c) else {
            break;
        };
        if layout.path().as_str().eq_ignore_ascii_case(class_path) {
            return Ok(true);
        }
        cursor = layout.super_class();
    }
    Ok(false)
}

/// Strictly load-free interface check: `Ok(Some(true/false))` when determinable from loaded layouts/tables, or
/// `Ok(None)` when the class's interface table is still cold in a cooked-package world.
fn implements_read_only_by_path(vm: &Vm, obj: ObjRef, iface_path: &str) -> Result<Option<bool>, VmError> {
    let class = vm.space.heap.get(obj)?.class;
    let Some(iface) = vm.space.classes.by_path(iface_path) else {
        if vm.defs.code().classes().next().is_some() {
            return Ok(None);
        }
        return Ok(Some(false));
    };
    vm.implements_read_only(class, iface)
}

fn scalar_prop(vm: &Vm, obj: ObjRef, name: &str, what: &str) -> Result<(PropId, PropKind), VmError> {
    let class = vm.space.heap.get(obj)?.class;
    let Some(prop) = vm.space.prop(class, name) else {
        return Err(bad(what, format!("missing property {name}")));
    };
    let Some(decl) = vm.space.classes.decl(prop) else {
        return Err(bad(what, format!("{name} has no declaration")));
    };
    if decl.array_dim != 1 {
        return Err(bad(
            what,
            format!("{name}: expected scalar (array_dim == 1), found {}", decl.array_dim),
        ));
    }
    Ok((prop, decl.kind.clone()))
}

fn read_bool(vm: &Vm, obj: ObjRef, name: &str, what: &str) -> Result<(PropId, bool), VmError> {
    let (p, kind) = scalar_prop(vm, obj, name, what)?;
    if !matches!(kind, PropKind::Bool) {
        return Err(bad(what, format!("{name} is not declared as a bool")));
    }
    match vm.space.read(obj, PropAddr::scalar(p))? {
        Value::Bool(b) => Ok((p, *b)),
        other => Err(bad(what, format!("{name} holds {}, not a bool", other.kind_name()))),
    }
}

fn read_float(vm: &Vm, obj: ObjRef, name: &str, what: &str) -> Result<(PropId, f32), VmError> {
    let (p, kind) = scalar_prop(vm, obj, name, what)?;
    if !matches!(kind, PropKind::Float) {
        return Err(bad(what, format!("{name} is not declared as a float")));
    }
    match vm.space.read(obj, PropAddr::scalar(p))? {
        Value::Float(f) if f.is_finite() => Ok((p, *f)),
        Value::Float(f) => Err(bad(what, format!("{name} is non-finite ({f})"))),
        other => Err(bad(what, format!("{name} holds {}, not a float", other.kind_name()))),
    }
}

fn read_obj(vm: &Vm, obj: ObjRef, name: &str, what: &str) -> Result<(PropId, Option<ObjRef>), VmError> {
    let (p, kind) = scalar_prop(vm, obj, name, what)?;
    if !matches!(kind, PropKind::Object { .. }) {
        return Err(bad(what, format!("{name} is not declared as an object")));
    }
    match vm.space.read(obj, PropAddr::scalar(p))? {
        Value::Object(o) => Ok((p, *o)),
        Value::None => Ok((p, None)),
        other => Err(bad(what, format!("{name} holds {}, not an object", other.kind_name()))),
    }
}

fn read_byte(vm: &Vm, obj: ObjRef, name: &str, what: &str) -> Result<(PropId, u8, Option<ow_object::ids::EnumId>), VmError> {
    let (p, kind) = scalar_prop(vm, obj, name, what)?;
    let PropKind::Byte { enum_ } = kind else {
        return Err(bad(what, format!("{name} is not declared as a byte")));
    };
    match vm.space.read(obj, PropAddr::scalar(p))? {
        Value::Byte(b) => Ok((p, *b, enum_)),
        other => Err(bad(what, format!("{name} holds {}, not a byte", other.kind_name()))),
    }
}

fn opt_obj_arg(c: &NativeCall<'_>, idx: usize, name: &str, what: &str) -> Result<Option<ObjRef>, VmError> {
    match c.arg(idx)? {
        Value::Object(o) => Ok(*o),
        Value::None => Ok(None),
        other => Err(bad(what, format!("{name}: expected object, found {}", other.kind_name()))),
    }
}

fn bool_arg(c: &NativeCall<'_>, idx: usize, name: &str, what: &str) -> Result<bool, VmError> {
    match c.arg(idx)? {
        Value::Bool(b) => Ok(*b),
        other => Err(bad(what, format!("{name}: expected bool, found {}", other.kind_name()))),
    }
}

fn struct_field<'a>(
    vm: &'a Vm,
    layout: &'a StructLayout,
    name: &str,
    what: &str,
) -> Result<(usize, &'a PropKind), VmError> {
    let Some(nid) = vm.space.names.find(name) else {
        return Err(bad(what, format!("struct {} declares no {name}", layout.path().as_str())));
    };
    let Some((idx, decl)) = layout.field(nid) else {
        return Err(bad(what, format!("struct {} declares no {name}", layout.path().as_str())));
    };
    if decl.array_dim != 1 {
        return Err(bad(
            what,
            format!("{}.{name}: expected scalar (array_dim == 1), found {}", layout.path().as_str(), decl.array_dim),
        ));
    }
    Ok((idx as usize, &decl.kind))
}

fn check_write(vm: &Vm, obj: ObjRef, addr: PropAddr, val: &Value) -> Result<(), VmError> {
    vm.space.heap.check_write_in(&vm.space.classes, obj, addr, &[], val)?;
    Ok(())
}

fn actor_world_read_only(vm: &Vm, me: ObjRef, what: &str) -> Result<ObjRef, VmError> {
    let class = vm.space.heap.get(me)?.class;
    if vm.space.prop(class, "WorldInfo").is_some()
        && let (_, Some(w)) = read_obj(vm, me, "WorldInfo", what)?
    {
        return Ok(w);
    }
    with_state(vm, |s| s.world)?
        .ok_or_else(|| NotYet::layer_absent("the world's WorldInfo", "ow-world (World::new)", RECORD).into())
}

fn is_role_authority(vm: &Vm, role: u8, enum_id: Option<ow_object::ids::EnumId>) -> bool {
    if let Some(eid) = enum_id
        && let Some(layout) = vm.space.classes.enum_layout(eid)
        && let Some(idx) = layout
            .values()
            .iter()
            .position(|n| vm.space.names.text(*n).eq_ignore_ascii_case("ROLE_Authority"))
    {
        return usize::from(role) == idx;
    }
    role == ROLE_AUTHORITY_FALLBACK
}

// ---------------------------------------------------------------------------------------------------------------
// §2 CombatMusicManager.EnemyTargetChanged(WillowMind Enemy, optional bool bForceRemove)
// ---------------------------------------------------------------------------------------------------------------

struct ThreatUpdate {
    p_current: PropId,
    new_current: f32,
    p_time_new: PropId,
    new_time_new: f32,
    p_update_delta: PropId,
    new_update_delta: f32,
}

fn enemy_target_changed(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "CombatMusicManager.EnemyTargetChanged";
    let me = this(c, WHAT)?;
    require_resident(c.vm, me, "receiver", WHAT)?;

    // Validate arguments before inspecting state.
    let enemy_opt = opt_obj_arg(c, 0, "Enemy", WHAT)?;
    let force_remove = if c.has(1) {
        match c.arg(1)? {
            Value::Bool(b) => *b,
            Value::None => false,
            other => return Err(bad(WHAT, format!("bForceRemove: expected bool, found {}", other.kind_name()))),
        }
    } else {
        false
    };

    // Validate receiver's CombatMusicParams and TargetedPlayerStates schema up front.
    let (_, params_opt) = read_obj(c.vm, me, "CombatMusicParams", WHAT)?;
    let (p_states, states_kind) = scalar_prop(c.vm, me, "TargetedPlayerStates", WHAT)?;
    let PropKind::Array(elem_kind) = states_kind else {
        return Err(bad(WHAT, "TargetedPlayerStates is not declared as an array"));
    };
    let PropKind::Struct(state_sid) = *elem_kind else {
        return Err(bad(WHAT, "TargetedPlayerStates is not declared as an array of structs"));
    };
    let state_layout = c
        .vm
        .space
        .classes
        .struct_layout(state_sid)
        .ok_or_else(|| bad(WHAT, "TargetedPlayerState struct has no layout"))?
        .clone();
    let (f_enemy, k_enemy) = struct_field(c.vm, &state_layout, "Enemy", WHAT)?;
    if !matches!(k_enemy, PropKind::Object { .. }) {
        return Err(bad(WHAT, "TargetedPlayerState.Enemy is not declared as an object"));
    }
    let (f_player, k_player) = struct_field(c.vm, &state_layout, "Player", WHAT)?;
    if !matches!(k_player, PropKind::Object { .. }) {
        return Err(bad(WHAT, "TargetedPlayerState.Player is not declared as an object"));
    }
    let (f_init_threat, k_init_threat) = struct_field(c.vm, &state_layout, "InitialThreat", WHAT)?;
    if !matches!(k_init_threat, PropKind::Float) {
        return Err(bad(WHAT, "TargetedPlayerState.InitialThreat is not declared as a float"));
    }
    let (f_stopped_time, k_stopped_time) = struct_field(c.vm, &state_layout, "StoppedTargetingPlayerTime", WHAT)?;
    if !matches!(k_stopped_time, PropKind::Float) {
        return Err(bad(WHAT, "TargetedPlayerState.StoppedTargetingPlayerTime is not declared as a float"));
    }

    // Steps 1 & 2: None CombatMusicParams or None Enemy -> immediate no-op with zero writes.
    let (Some(params), Some(enemy)) = (params_opt, enemy_opt) else {
        return Ok(Value::None);
    };

    let entries: Vec<Value> = match c.vm.space.read(me, PropAddr::scalar(p_states))? {
        Value::Array(items) => (**items).clone(),
        other => {
            return Err(bad(
                WHAT,
                format!("TargetedPlayerStates holds {}, not an array", other.kind_name()),
            ));
        }
    };
    if entries.is_empty() {
        return Ok(Value::None);
    }

    // Step 3: walk TargetedPlayerStates, pruning Enemy == None entries up to the first matching entry.
    let mut new_entries: Vec<Value> = Vec::with_capacity(entries.len());
    let mut states_changed = false;
    let mut threat_update: Option<ThreatUpdate> = None;
    let mut idx = 0usize;
    while idx < entries.len() {
        let Value::Struct(entry_s) = &entries[idx] else {
            return Err(bad(WHAT, format!("TargetedPlayerStates[{idx}] is not a struct")));
        };
        if entry_s.ty != state_sid {
            return Err(bad(WHAT, format!("TargetedPlayerStates[{idx}] has wrong struct type")));
        }
        let entry_enemy = match entry_s.fields.get(f_enemy) {
            Some(Value::Object(o)) => *o,
            Some(Value::None) => None,
            Some(other) => {
                return Err(bad(
                    WHAT,
                    format!("TargetedPlayerStates[{idx}].Enemy holds {}, not an object", other.kind_name()),
                ));
            }
            None => return Err(bad(WHAT, format!("TargetedPlayerStates[{idx}] missing Enemy field"))),
        };
        if entry_enemy.is_none() {
            states_changed = true;
            idx += 1;
            continue;
        }
        if entry_enemy != Some(enemy) {
            new_entries.push(entries[idx].clone());
            idx += 1;
            continue;
        }

        // Found matching entry at `idx` — validate initial threat, WorldInfo, and retention state.
        let init_threat = match entry_s.fields.get(f_init_threat) {
            Some(Value::Float(f)) if f.is_finite() => *f,
            Some(Value::Float(f)) => return Err(bad(WHAT, format!("InitialThreat is non-finite ({f})"))),
            Some(other) => {
                return Err(bad(
                    WHAT,
                    format!("InitialThreat holds {}, not a float", other.kind_name()),
                ));
            }
            None => return Err(bad(WHAT, "TargetedPlayerState missing InitialThreat field")),
        };
        let world = actor_world_read_only(c.vm, me, WHAT)?;
        require_resident(c.vm, world, "WorldInfo", WHAT)?;
        let (_, time_seconds) = read_float(c.vm, world, "TimeSeconds", WHAT)?;

        let retain = if force_remove {
            false
        } else {
            require_resident(c.vm, enemy, "Enemy", WHAT)?;
            let enemy_dead = match ow_vm::states::is_in_state_load_free(c.vm, enemy, "Dead")? {
                Some(dead) => dead,
                None => {
                    return Err(NotYet::not_read(
                        format!("{WHAT}: Enemy state chain for IsInState('Dead') is not loaded"),
                        RECORD,
                    )
                    .into());
                }
            };
            if enemy_dead {
                false
            } else {
                let (_, ai_comp_opt) = read_obj(c.vm, enemy, "AIComponent", WHAT)?;
                match ai_comp_opt {
                    None => true,
                    Some(ai_comp) => {
                        require_resident(c.vm, ai_comp, "Enemy.AIComponent", WHAT)?;
                        let (_, cur_target) = read_obj(c.vm, ai_comp, "CurrentTarget", WHAT)?;
                        cur_target.is_some()
                    }
                }
            }
        };

        states_changed = true;
        if retain {
            let mut updated = (**entry_s).clone();
            if f_player >= updated.fields.len() || f_stopped_time >= updated.fields.len() {
                return Err(bad(WHAT, "TargetedPlayerState value is truncated"));
            }
            updated.fields[f_player] = Value::Object(None);
            updated.fields[f_stopped_time] = Value::Float(time_seconds);
            new_entries.push(Value::Struct(Rc::new(updated)));
        } else {
            // ModifyThreat(-entry.InitialThreat); entry is removed AFTER ModifyThreat, so TargetedPlayerStates is
            // non-empty during ModifyThreat (RequiredThreatValueIfTargeted clamp applies). CombatMusicParams is only
            // dereferenced when the moratorium/enable gate is open; independent zero-floor cleanup runs either way.
            let (p_current, old_threat) = read_float(c.vm, me, "CurrentThreatValue", WHAT)?;
            let (p_time_new, mut time_of_new) = read_float(c.vm, me, "TimeOfNewCombatAction", WHAT)?;
            let (p_update_delta, mut update_delta) = read_float(c.vm, me, "UpdateThreatDelta", WHAT)?;
            let (_, enabled) = read_bool(c.vm, me, "bCombatMusicManagerEnabled", WHAT)?;
            let (_, last_timed_out) = read_float(c.vm, me, "LastTimeMusicTimedOut", WHAT)?;
            let (_, max_moratorium) = read_float(c.vm, me, "MaxDurationOfThisMoratorium", WHAT)?;

            let delta = -init_threat;
            let mut threat = old_threat;
            if threat == 0.0 && delta > 0.0 {
                time_of_new = time_seconds;
            }
            let elapsed = time_seconds - last_timed_out;
            if !elapsed.is_finite() {
                return Err(bad(WHAT, "TimeSeconds - LastTimeMusicTimedOut is non-finite"));
            }
            if (delta < 0.0 || enabled) && elapsed > max_moratorium {
                require_resident(c.vm, params, "CombatMusicParams", WHAT)?;
                let (_, highest_allowed) = read_float(c.vm, params, "HighestThreatAllowed", WHAT)?;
                let (_, required_if_targeted) = read_float(c.vm, params, "RequiredThreatValueIfTargeted", WHAT)?;
                let sum = threat + delta;
                if !sum.is_finite() {
                    return Err(bad(WHAT, "CurrentThreatValue + delta is non-finite"));
                }
                let mut cand = sum.min(highest_allowed);
                // TargetedPlayerStates is still non-empty here because the entry is removed after ModifyThreat.
                cand = cand.max(required_if_targeted);
                if !cand.is_finite() {
                    return Err(bad(WHAT, "computed threat value is non-finite"));
                }
                threat = cand;
            }
            if threat <= 0.0 {
                threat = 0.0;
                time_of_new = 0.0;
            }
            if threat > old_threat {
                update_delta += threat - old_threat;
                if !update_delta.is_finite() {
                    return Err(bad(WHAT, "computed UpdateThreatDelta is non-finite"));
                }
            }
            threat_update = Some(ThreatUpdate {
                p_current,
                new_current: threat,
                p_time_new,
                new_time_new: time_of_new,
                p_update_delta,
                new_update_delta: update_delta,
            });
        }

        // Native returns immediately after handling the matching entry: entries after `idx` stay untouched.
        new_entries.extend_from_slice(&entries[idx + 1..]);
        break;
    }

    if !states_changed {
        return Ok(Value::None);
    }

    // Dry-run every planned write before committing anything.
    let new_array = Value::Array(Rc::new(new_entries));
    check_write(c.vm, me, PropAddr::scalar(p_states), &new_array)?;
    if let Some(ref tu) = threat_update {
        check_write(c.vm, me, PropAddr::scalar(tu.p_current), &Value::Float(tu.new_current))?;
        check_write(c.vm, me, PropAddr::scalar(tu.p_time_new), &Value::Float(tu.new_time_new))?;
        check_write(
            c.vm,
            me,
            PropAddr::scalar(tu.p_update_delta),
            &Value::Float(tu.new_update_delta),
        )?;
    }

    // Commit writes: first write sets the partial-writes boundary.
    if let Some(tu) = threat_update {
        c.vm.space
            .write(me, PropAddr::scalar(tu.p_current), Value::Float(tu.new_current))?;
        let commit_rest = || -> Result<(), VmError> {
            c.vm.space
                .write(me, PropAddr::scalar(tu.p_time_new), Value::Float(tu.new_time_new))?;
            c.vm.space
                .write(me, PropAddr::scalar(tu.p_update_delta), Value::Float(tu.new_update_delta))?;
            c.vm.space.write(me, PropAddr::scalar(p_states), new_array)?;
            Ok(())
        };
        commit_rest().map_err(after_partial_writes)?;
    } else {
        c.vm.space.write(me, PropAddr::scalar(p_states), new_array)?;
    }
    Ok(Value::None)
}

// ---------------------------------------------------------------------------------------------------------------
// §4.1 WillowRadarManager.RemoveDynamicIcon(Object Source)
// ---------------------------------------------------------------------------------------------------------------

fn remove_dynamic_icon(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowRadarManager.RemoveDynamicIcon";
    let me = this(c, WHAT)?;
    require_resident(c.vm, me, "receiver", WHAT)?;
    let source_opt = opt_obj_arg(c, 0, "Source", WHAT)?;

    let (_, role, role_enum) = read_byte(c.vm, me, "Role", WHAT)?;
    let (p_net_dirty, _) = read_bool(c.vm, me, "bNetDirty", WHAT)?;

    let class = c.vm.space.heap.get(me)?.class;
    let p_srv = c
        .vm
        .space
        .prop(class, "ServerDynamicIcons")
        .ok_or_else(|| bad(WHAT, "missing property ServerDynamicIcons"))?;
    let p_rem = c
        .vm
        .space
        .prop(class, "RemoteDynamicIcons")
        .ok_or_else(|| bad(WHAT, "missing property RemoteDynamicIcons"))?;
    let srv_decl = c
        .vm
        .space
        .classes
        .decl(p_srv)
        .ok_or_else(|| bad(WHAT, "ServerDynamicIcons has no declaration"))?
        .clone();
    let rem_decl = c
        .vm
        .space
        .classes
        .decl(p_rem)
        .ok_or_else(|| bad(WHAT, "RemoteDynamicIcons has no declaration"))?
        .clone();
    let PropKind::Struct(srv_sid) = srv_decl.kind else {
        return Err(bad(WHAT, "ServerDynamicIcons is not declared as a struct array"));
    };
    let PropKind::Struct(rem_sid) = rem_decl.kind else {
        return Err(bad(WHAT, "RemoteDynamicIcons is not declared as a struct array"));
    };
    if srv_decl.array_dim <= 0 || srv_decl.array_dim != rem_decl.array_dim {
        return Err(bad(
            WHAT,
            format!(
                "ServerDynamicIcons[{}] and RemoteDynamicIcons[{}] array_dim mismatch",
                srv_decl.array_dim, rem_decl.array_dim
            ),
        ));
    }
    let dim = u32::try_from(srv_decl.array_dim).map_err(|_| bad(WHAT, "array_dim out of range"))?;
    let srv_layout = c
        .vm
        .space
        .classes
        .struct_layout(srv_sid)
        .ok_or_else(|| bad(WHAT, "ServerDynamicRadarIconData struct has no layout"))?
        .clone();
    let rem_layout = c
        .vm
        .space
        .classes
        .struct_layout(rem_sid)
        .ok_or_else(|| bad(WHAT, "RemoteDynamicRadarIconData struct has no layout"))?
        .clone();
    let (f_source, k_source) = struct_field(c.vm, &srv_layout, "SourceObject", WHAT)?;
    if !matches!(k_source, PropKind::Object { .. }) {
        return Err(bad(WHAT, "ServerDynamicRadarIconData.SourceObject is not declared as an object"));
    }
    let (f_active, k_active) = struct_field(c.vm, &rem_layout, "bActive", WHAT)?;
    if !matches!(k_active, PropKind::Bool) {
        return Err(bad(WHAT, "RemoteDynamicRadarIconData.bActive is not declared as a bool"));
    }

    if !is_role_authority(c.vm, role, role_enum) {
        return Ok(Value::None);
    }
    let Some(source) = source_opt else {
        return Ok(Value::None);
    };

    let mut updates: Vec<(u32, Value, Value)> = Vec::new();
    for slot in 0..dim {
        let srv_val = c.vm.space.read(me, PropAddr::element(p_srv, slot))?;
        let Value::Struct(srv_s) = srv_val else {
            return Err(bad(WHAT, format!("ServerDynamicIcons[{slot}] is not a struct")));
        };
        if srv_s.ty != srv_sid {
            return Err(bad(WHAT, format!("ServerDynamicIcons[{slot}] has wrong struct type")));
        }
        let slot_source = match srv_s.fields.get(f_source) {
            Some(Value::Object(o)) => *o,
            Some(Value::None) => None,
            Some(other) => {
                return Err(bad(
                    WHAT,
                    format!("ServerDynamicIcons[{slot}].SourceObject holds {}, not an object", other.kind_name()),
                ));
            }
            None => return Err(bad(WHAT, format!("ServerDynamicIcons[{slot}] missing SourceObject"))),
        };
        if slot_source != Some(source) {
            continue;
        }
        let rem_val = c.vm.space.read(me, PropAddr::element(p_rem, slot))?;
        let Value::Struct(rem_s) = rem_val else {
            return Err(bad(WHAT, format!("RemoteDynamicIcons[{slot}] is not a struct")));
        };
        if rem_s.ty != rem_sid {
            return Err(bad(WHAT, format!("RemoteDynamicIcons[{slot}] has wrong struct type")));
        }
        if f_active >= rem_s.fields.len() {
            return Err(bad(WHAT, format!("RemoteDynamicIcons[{slot}] missing bActive")));
        }
        let mut next_srv = (**srv_s).clone();
        next_srv.fields[f_source] = Value::Object(None);
        let mut next_rem = (**rem_s).clone();
        next_rem.fields[f_active] = Value::Bool(false);
        updates.push((slot, Value::Struct(Rc::new(next_srv)), Value::Struct(Rc::new(next_rem))));
    }

    if updates.is_empty() {
        return Ok(Value::None);
    }

    // Dry-run all writes before committing.
    for (slot, srv_v, rem_v) in &updates {
        check_write(c.vm, me, PropAddr::element(p_srv, *slot), srv_v)?;
        check_write(c.vm, me, PropAddr::element(p_rem, *slot), rem_v)?;
    }
    check_write(c.vm, me, PropAddr::scalar(p_net_dirty), &Value::Bool(true))?;

    // Commit atomically (partial-writes prefix after first write).
    let mut wrote = false;
    for (slot, srv_v, rem_v) in updates {
        let r1 = c.vm.space.write(me, PropAddr::element(p_srv, slot), srv_v);
        if let Err(e) = r1 {
            return Err(if wrote { after_partial_writes(e.into()) } else { e.into() });
        }
        wrote = true;
        c.vm.space
            .write(me, PropAddr::element(p_rem, slot), rem_v)
            .map_err(|e| after_partial_writes(e.into()))?;
    }
    c.vm.space
        .write(me, PropAddr::scalar(p_net_dirty), Value::Bool(true))
        .map_err(|e| after_partial_writes(e.into()))?;
    Ok(Value::None)
}

// ---------------------------------------------------------------------------------------------------------------
// §4.2 HitRegionHelper.GetHitRegionFromBoneName(name BoneName, BodyHitRegionDefinition DefaultRegion,
//      out array<BodyHitRegionDefinition> HitRegionList) -> BodyHitRegionDefinition
// ---------------------------------------------------------------------------------------------------------------

fn get_hit_region_from_bone_name(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "HitRegionHelper.GetHitRegionFromBoneName";
    let me = this(c, WHAT)?;
    require_resident(c.vm, me, "receiver", WHAT)?;

    let bone_name: NameId = match c.arg(0)? {
        Value::Name(n) => *n,
        other => return Err(bad(WHAT, format!("BoneName: expected name, found {}", other.kind_name()))),
    };
    let default_region = opt_obj_arg(c, 1, "DefaultRegion", WHAT)?;
    let region_list: Vec<Option<ObjRef>> = match c.arg(2)? {
        Value::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for (i, item) in items.iter().enumerate() {
                match item {
                    Value::Object(o) => out.push(*o),
                    Value::None => out.push(None),
                    other => {
                        return Err(bad(
                            WHAT,
                            format!("HitRegionList[{i}]: expected object, found {}", other.kind_name()),
                        ));
                    }
                }
            }
            out
        }
        other => {
            return Err(bad(
                WHAT,
                format!("HitRegionList: expected array, found {}", other.kind_name()),
            ));
        }
    };

    if c.vm.space.names.get(bone_name).is_none() {
        return Err(bad(WHAT, format!("BoneName: unknown NameId {bone_name:?}")));
    }
    for region in region_list.into_iter().flatten() {
        require_resident(c.vm, region, "HitRegionList element", WHAT)?;
        let (p_bones, kind) = scalar_prop(c.vm, region, "RegionBoneNames", WHAT)?;
        let PropKind::Array(inner) = kind else {
            return Err(bad(WHAT, "BodyHitRegionDefinition.RegionBoneNames is not declared as an array"));
        };
        if !matches!(*inner, PropKind::Name) {
            return Err(bad(
                WHAT,
                "BodyHitRegionDefinition.RegionBoneNames is not declared as an array of names",
            ));
        }
        let Value::Array(bones) = c.vm.space.read(region, PropAddr::scalar(p_bones))? else {
            return Err(bad(WHAT, "RegionBoneNames does not hold an array"));
        };
        for (bi, b) in bones.iter().enumerate() {
            let Value::Name(bn) = b else {
                return Err(bad(
                    WHAT,
                    format!("RegionBoneNames[{bi}] holds {}, not a name", b.kind_name()),
                ));
            };
            if c.vm.space.names.get(*bn).is_none() {
                return Err(bad(WHAT, format!("RegionBoneNames[{bi}]: unknown NameId {bn:?}")));
            }
            if *bn == bone_name {
                return Ok(Value::Object(Some(region)));
            }
        }
    }

    Ok(Value::Object(default_region))
}

// ---------------------------------------------------------------------------------------------------------------
// §4.3 WillowObstacleUtility.UnRegisterObstacle(Object Obstacle)
// ---------------------------------------------------------------------------------------------------------------

fn unregister_obstacle(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowObstacleUtility.UnRegisterObstacle";
    let me = this(c, WHAT)?;
    require_resident(c.vm, me, "receiver", WHAT)?;
    let obstacle_opt = opt_obj_arg(c, 0, "Obstacle", WHAT)?;

    // Validate Obstacles array and ObstacleData.{IDO, Actor} declarations up front.
    let (p_obstacles, kind) = scalar_prop(c.vm, me, "Obstacles", WHAT)?;
    let PropKind::Array(elem_kind) = kind else {
        return Err(bad(WHAT, "Obstacles is not declared as an array"));
    };
    let PropKind::Struct(obs_sid) = *elem_kind else {
        return Err(bad(WHAT, "Obstacles is not declared as an array of structs"));
    };
    let obs_layout = c
        .vm
        .space
        .classes
        .struct_layout(obs_sid)
        .ok_or_else(|| bad(WHAT, "ObstacleData struct has no layout"))?
        .clone();
    let (f_ido, k_ido) = struct_field(c.vm, &obs_layout, "IDO", WHAT)?;
    if !matches!(k_ido, PropKind::Interface { .. } | PropKind::Object { .. }) {
        return Err(bad(WHAT, "ObstacleData.IDO is not declared as an interface or object"));
    }
    let (f_actor, k_actor) = struct_field(c.vm, &obs_layout, "Actor", WHAT)?;
    if !matches!(k_actor, PropKind::Object { .. }) {
        return Err(bad(WHAT, "ObstacleData.Actor is not declared as an object"));
    }

    let Some(obstacle) = obstacle_opt else {
        return Ok(Value::None);
    };
    require_resident(c.vm, obstacle, "Obstacle", WHAT)?;

    let entries: Vec<Value> = match c.vm.space.read(me, PropAddr::scalar(p_obstacles))? {
        Value::Array(items) => (**items).clone(),
        other => return Err(bad(WHAT, format!("Obstacles holds {}, not an array", other.kind_name()))),
    };

    match implements_read_only_by_path(c.vm, obstacle, IDYNAMIC_OBSTACLE_CLASS)? {
        Some(false) => return Ok(Value::None),
        None if entries.is_empty() => return Ok(Value::None),
        None => {
            return Err(NotYet::not_read(
                format!("{WHAT}: Obstacle class interface table for {IDYNAMIC_OBSTACLE_CLASS} is not loaded"),
                RECORD,
            )
            .into());
        }
        Some(true) => {}
    }

    if entries.is_empty() {
        return Ok(Value::None);
    }

    // Validate all entries and remove every matching entry (reverse removal preserves relative order of kept items).
    let mut kept: Vec<Value> = Vec::with_capacity(entries.len());
    for (i, item) in entries.iter().enumerate() {
        let Value::Struct(s) = item else {
            return Err(bad(WHAT, format!("Obstacles[{i}] is not a struct")));
        };
        if s.ty != obs_sid {
            return Err(bad(WHAT, format!("Obstacles[{i}] has wrong struct type")));
        }
        let ido_obj = match s.fields.get(f_ido) {
            Some(Value::Interface(o)) | Some(Value::Object(o)) => *o,
            Some(Value::None) => None,
            Some(other) => {
                return Err(bad(
                    WHAT,
                    format!("Obstacles[{i}].IDO holds {}, not an interface or object", other.kind_name()),
                ));
            }
            None => return Err(bad(WHAT, format!("Obstacles[{i}] missing IDO field"))),
        };
        let actor_obj = match s.fields.get(f_actor) {
            Some(Value::Object(o)) => *o,
            Some(Value::None) => None,
            Some(other) => {
                return Err(bad(
                    WHAT,
                    format!("Obstacles[{i}].Actor holds {}, not an object", other.kind_name()),
                ));
            }
            None => return Err(bad(WHAT, format!("Obstacles[{i}] missing Actor field"))),
        };
        if ido_obj == Some(obstacle) || actor_obj == Some(obstacle) {
            continue;
        }
        kept.push(item.clone());
    }

    if kept.len() == entries.len() {
        return Ok(Value::None);
    }

    let next = Value::Array(Rc::new(kept));
    check_write(c.vm, me, PropAddr::scalar(p_obstacles), &next)?;
    c.vm.space.write(me, PropAddr::scalar(p_obstacles), next)?;
    Ok(Value::None)
}

// ---------------------------------------------------------------------------------------------------------------
// §4.4 WillowDamageTypeDefinition momentum getters
// ---------------------------------------------------------------------------------------------------------------

fn apply_upward_momentum(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowDamageTypeDefinition.ApplyUpwardMomentum";
    let me = this(c, WHAT)?;
    require_resident(c.vm, me, "receiver", WHAT)?;
    let (_, b) = read_bool(c.vm, me, "bApplyUpwardMomentum", WHAT)?;
    Ok(Value::Bool(b))
}

fn get_upward_momentum_scale(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowDamageTypeDefinition.GetUpwardMomentumScale";
    let me = this(c, WHAT)?;
    require_resident(c.vm, me, "receiver", WHAT)?;
    let (_, f) = read_float(c.vm, me, "UpwardMomentumScale", WHAT)?;
    Ok(Value::Float(f))
}

fn get_rigid_body_momentum_scale(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowDamageTypeDefinition.GetRigidBodyMomentumScale";
    let me = this(c, WHAT)?;
    require_resident(c.vm, me, "receiver", WHAT)?;
    let (_, f) = read_float(c.vm, me, "RigidBodyMomentumScale", WHAT)?;
    Ok(Value::Float(f))
}

// ---------------------------------------------------------------------------------------------------------------
// §4.5 WillowAIPawn.SetVehicleRBActorEnabled(bool NewValue)
// ---------------------------------------------------------------------------------------------------------------

fn set_vehicle_rb_actor_enabled(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowAIPawn.SetVehicleRBActorEnabled";
    let me = this(c, WHAT)?;
    require_resident(c.vm, me, "receiver", WHAT)?;
    let new_value = bool_arg(c, 0, "NewValue", WHAT)?;
    let (_, body) = read_obj(c.vm, me, "PhysicsVehicleCollisionBody", WHAT)?;
    match (new_value, body) {
        (false, None) | (true, Some(_)) => Ok(Value::None),
        _ => Err(NotYet::layer_absent(
            "WillowAIPawn.SetVehicleRBActorEnabled: active vehicle rigid-body creation or teardown",
            "PhysX rigid-body physics scene",
            RECORD,
        )
        .into()),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// §4.6 PrimitiveComponent.AddImpulse / SkeletalMeshComponent.AddImpulse
// ---------------------------------------------------------------------------------------------------------------

fn validate_vector_value(vm: &Vm, val: &Value, arg_name: &str, what: &str) -> Result<(), VmError> {
    let Value::Struct(sv) = val else {
        return Err(bad(what, format!("{arg_name}: expected Vector struct, found {}", val.kind_name())));
    };
    let layout = vm
        .space
        .classes
        .struct_layout(sv.ty)
        .ok_or_else(|| bad(what, format!("{arg_name}: Vector struct has no layout")))?;
    let leaf = layout.path().as_str().rsplit('.').next().unwrap_or("");
    if !leaf.eq_ignore_ascii_case("Vector") {
        return Err(bad(
            what,
            format!("{arg_name}: expected Vector struct, found {}", layout.path().as_str()),
        ));
    }
    for axis in ["X", "Y", "Z"] {
        let (idx, kind) = struct_field(vm, layout, axis, what)?;
        if !matches!(kind, PropKind::Float) {
            return Err(bad(what, format!("{arg_name}.{axis} is not declared as a float")));
        }
        match sv.fields.get(idx) {
            Some(Value::Float(f)) if f.is_finite() => {}
            Some(Value::Float(f)) => return Err(bad(what, format!("{arg_name}.{axis} is non-finite ({f})"))),
            Some(other) => {
                return Err(bad(
                    what,
                    format!("{arg_name}.{axis} holds {}, not a float", other.kind_name()),
                ));
            }
            None => return Err(bad(what, format!("{arg_name} missing {axis}"))),
        }
    }
    Ok(())
}

fn add_impulse(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "PrimitiveComponent.AddImpulse";
    let me = this(c, WHAT)?;
    require_resident(c.vm, me, "receiver", WHAT)?;

    validate_vector_value(c.vm, c.arg(0)?, "Impulse", WHAT)?;
    if c.has(1) && !matches!(c.arg(1)?, Value::None) {
        validate_vector_value(c.vm, c.arg(1)?, "Position", WHAT)?;
    }
    if c.has(2) && !matches!(c.arg(2)?, Value::None) {
        match c.arg(2)? {
            Value::Name(_) => {}
            other => return Err(bad(WHAT, format!("BoneName: expected name, found {}", other.kind_name()))),
        }
    }
    if c.has(3) && !matches!(c.arg(3)?, Value::None) {
        match c.arg(3)? {
            Value::Bool(_) => {}
            other => return Err(bad(WHAT, format!("bVelChange: expected bool, found {}", other.kind_name()))),
        }
    }
    // No live PhysX rigid-body actor or cloth instance is modelled in the headless port -> exact native no-op.
    Ok(Value::None)
}

// ---------------------------------------------------------------------------------------------------------------
// §4.7 WillowPawn.Uncharm()
// ---------------------------------------------------------------------------------------------------------------

fn uncharm(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPawn.Uncharm";
    let me = this(c, WHAT)?;
    require_resident(c.vm, me, "receiver", WHAT)?;
    let (_, charmed_parent) = read_obj(c.vm, me, "CharmedParent", WHAT)?;
    if charmed_parent.is_some() {
        return Err(NotYet::not_read(
            "WillowPawn.Uncharm: active CharmedParent allegiance/controller detach",
            RECORD,
        )
        .into());
    }
    Ok(Value::None)
}

// ---------------------------------------------------------------------------------------------------------------
// §4.8 WillowAIDefinition.OnRevivedPlayerMaster & AIDefinition.OnKilledPawn
// ---------------------------------------------------------------------------------------------------------------

fn validate_consumer_handle_pid(vm: &Vm, val: &Value, what: &str) -> Result<i32, VmError> {
    let Value::Struct(sv) = val else {
        return Err(bad(
            what,
            format!("ConsumerHandle: expected struct, found {}", val.kind_name()),
        ));
    };
    let layout = vm
        .space
        .classes
        .struct_layout(sv.ty)
        .ok_or_else(|| bad(what, "ConsumerHandle struct has no layout"))?;
    let (f_pid, k_pid) = struct_field(vm, layout, "PID", what)?;
    if !matches!(k_pid, PropKind::Int) {
        return Err(bad(what, "ConsumerHandle.PID is not declared as an int"));
    }
    match sv.fields.get(f_pid) {
        Some(Value::Int(pid)) => Ok(*pid),
        Some(other) => Err(bad(what, format!("ConsumerHandle.PID holds {}, not an int", other.kind_name()))),
        None => Err(bad(what, "ConsumerHandle missing PID field")),
    }
}

fn dispatch_ai_provider_event(
    c: &mut NativeCall<'_>,
    what: &str,
    event_name: &str,
    has_killed_arg: bool,
) -> Result<Value, VmError> {
    let me = this(c, what)?;
    require_resident(c.vm, me, "receiver", what)?;
    let pid = validate_consumer_handle_pid(c.vm, c.arg(0)?, what)?;
    let killed_arg = if has_killed_arg {
        Some(opt_obj_arg(c, 1, "Killed", what)?)
    } else {
        None
    };
    let killed = killed_arg.flatten();
    if let Some(k) = killed {
        // Validate handle is live in heap (does not force loading).
        let _ = c.vm.space.heap.get(k)?;
    }

    if pid == kernel_natives::INVALID_PID {
        return Ok(Value::None);
    }

    let owner = kernel_natives::owner_of(c.vm, pid)?;
    match owner {
        Some(kernel_natives::Owner::Kernel) => {
            let registered = kernel_natives::provider_paths(c.vm, pid)?.unwrap_or_default();
            if registered.is_empty() {
                return Ok(Value::None);
            }
            // Collect candidate provider paths declared on this AIDefinition (BehaviorProviderDefinition /
            // AIBehaviorProviderDefinition, plus `me` itself if registered directly).
            let mut candidate_paths: Vec<String> = Vec::new();
            let class = c.vm.space.heap.get(me)?.class;
            for field_name in ["BehaviorProviderDefinition", "AIBehaviorProviderDefinition"] {
                if c.vm.space.prop(class, field_name).is_some()
                    && let (_, Some(prov)) = read_obj(c.vm, me, field_name, what)?
                {
                    require_resident(c.vm, prov, field_name, what)?;
                    if let Ok(sp) = provider::stock_path(c.vm, prov)
                        && !candidate_paths.iter().any(|p| p.eq_ignore_ascii_case(&sp))
                    {
                        candidate_paths.push(sp);
                    }
                }
            }
            if let Ok(sp) = provider::stock_path(c.vm, me)
                && !candidate_paths.iter().any(|p| p.eq_ignore_ascii_case(&sp))
            {
                candidate_paths.push(sp);
            }

            let matched_paths: Vec<String> = registered
                .into_iter()
                .filter(|rp| candidate_paths.iter().any(|cp| cp.eq_ignore_ascii_case(rp)))
                .collect();
            if matched_paths.is_empty() {
                return Ok(Value::None);
            }

            let payload_vec: Option<Vec<PayloadElement>> = killed_arg.map(|k| vec![PayloadElement::object(k)]);

            // Preflight check_payload across every matching provider before firing any event; propagate BOTH layers.
            if let Some(ref payload) = payload_vec {
                for path in &matched_paths {
                    if let Some(inner) = kernel_natives::with_provider(c.vm, pid, path, |_vm, prov| {
                        prov.check_payload(event_name, payload)
                            .map_err(|e| match e {
                                BehaviorError::Vm(v) => v,
                                other => bad(what, other.to_string()),
                            })
                    })? {
                        inner?;
                    }
                }
            }

            // Fire events with VM-counter + provider-state partial-writes tracking, propagating BOTH Result layers.
            let marks = |vm: &Vm| {
                (
                    vm.space.heap.committed_writes(),
                    vm.rng.draws(),
                    vm.defs.load_transitions(),
                    vm.class_code_loads(),
                )
            };
            let before = marks(c.vm);
            let mut any_provider_mutated = false;
            let empty_outputs = DetMap::new();
            for path in &matched_paths {
                let outer = kernel_natives::with_provider(c.vm, pid, path, |vm, prov| {
                    let p_before = prov.state_snapshot();
                    let inner = prov
                        .fire_event_with(vm, event_name, &empty_outputs, 0, payload_vec.as_deref())
                        .map_err(|e| match e {
                            BehaviorError::Vm(v) => v,
                            other => bad(what, other.to_string()),
                        });
                    let p_mutated = prov.state_snapshot() != p_before;
                    (inner, p_mutated)
                });
                match outer {
                    Ok(Some((Ok(()), p_mutated))) => {
                        if p_mutated {
                            any_provider_mutated = true;
                        }
                    }
                    Ok(Some((Err(e), p_mutated))) => {
                        let moved = any_provider_mutated || p_mutated || marks(c.vm) != before;
                        return Err(match e {
                            VmError::NotYet(n) if moved => n.after_partial_writes().into(),
                            other => other,
                        });
                    }
                    Ok(None) => {}
                    Err(e) => {
                        let moved = any_provider_mutated || marks(c.vm) != before;
                        return Err(match e {
                            VmError::NotYet(n) if moved => n.after_partial_writes().into(),
                            other => other,
                        });
                    }
                }
            }
            Ok(Value::None)
        }
        Some(kernel_natives::Owner::Crate(crate::death::CONSUMER_OWNER)) => {
            let (pawn_opt, hook_opt) =
                with_state(c.vm, |s| (s.consumers.get(&pid).copied(), s.on_behavior_event.clone()))?;
            if let (Some(pawn), Some(hook)) = (pawn_opt, hook_opt) {
                let marks = |vm: &Vm| {
                    (
                        vm.space.heap.committed_writes(),
                        vm.rng.draws(),
                        vm.defs.load_transitions(),
                        vm.class_code_loads(),
                    )
                };
                let before = marks(c.vm);
                let event = BehaviorEvent {
                    pawn,
                    definition: Some(me),
                    killer: killed,
                    name: event_name.to_string(),
                    broadcast: false,
                    target: BehaviorTarget::AiDefinition,
                    payload: killed_arg.map(|k| vec![PayloadElement::object(k)]),
                };
                match hook(c.vm, &event) {
                    Ok(()) => {}
                    Err(VmError::NotYet(n)) if marks(c.vm) != before => {
                        return Err(n.after_partial_writes().into());
                    }
                    Err(e) => return Err(e),
                }
            }
            Ok(Value::None)
        }
        _ => Ok(Value::None),
    }
}

fn on_revived_player_master(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    dispatch_ai_provider_event(c, "WillowAIDefinition.OnRevivedPlayerMaster", "OnRevivedPlayerMaster", false)
}

fn on_killed_pawn(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    dispatch_ai_provider_event(c, "AIDefinition.OnKilledPawn", "OnKilledPawn", true)
}

// ---------------------------------------------------------------------------------------------------------------
// §4.9 GearboxEngineGlobals / GearboxGlobals / WillowGlobals.NotifyActorDied(Actor TheActor, bool bKeepBody)
// ---------------------------------------------------------------------------------------------------------------

enum MapFieldLookup<'a> {
    Missing,
    Scalar(&'a ow_object::layout::PropertyDecl, &'a Value),
}

fn map_struct_scalar_field<'a>(
    vm: &'a Vm,
    sv: &'a ow_object::value::StructValue,
    name: &str,
    what: &str,
) -> Result<MapFieldLookup<'a>, VmError> {
    let layout = vm
        .space
        .classes
        .struct_layout(sv.ty)
        .ok_or_else(|| bad(what, "TargetableAllegianceMap struct has no layout"))?;
    let Some(nid) = vm.space.names.find(name) else {
        return Ok(MapFieldLookup::Missing);
    };
    let Some((idx, decl)) = layout.field(nid) else {
        return Ok(MapFieldLookup::Missing);
    };
    if decl.array_dim != 1 {
        return Err(bad(
            what,
            format!("TargetableAllegianceMap.{name} has array_dim {}, expected 1", decl.array_dim),
        ));
    }
    let val = sv
        .fields
        .get(idx as usize)
        .ok_or_else(|| bad(what, format!("TargetableAllegianceMap.{name} field slot {idx} out of bounds")))?;
    Ok(MapFieldLookup::Scalar(decl, val))
}

fn sparse_elements_non_empty(
    vm: &Vm,
    sv: &ow_object::value::StructValue,
    what: &str,
) -> Result<Option<bool>, VmError> {
    let MapFieldLookup::Scalar(elems_decl, elems_val) = map_struct_scalar_field(vm, sv, "Elements", what)? else {
        return Ok(None);
    };
    let total: usize = match &elems_decl.kind {
        PropKind::Array(_) => match elems_val {
            Value::Array(items) => items.len(),
            other => {
                return Err(bad(
                    what,
                    format!("TargetableAllegianceMap.Elements holds {}, not an array", other.kind_name()),
                ));
            }
        },
        PropKind::Struct(arr_sid) => {
            let Value::Struct(arr_sv) = elems_val else {
                return Err(bad(
                    what,
                    format!(
                        "TargetableAllegianceMap.Elements holds {}, not an Array_Mirror struct",
                        elems_val.kind_name()
                    ),
                ));
            };
            if arr_sv.ty != *arr_sid {
                return Err(bad(what, "TargetableAllegianceMap.Elements has wrong struct type"));
            }
            match map_struct_scalar_field(vm, arr_sv, "ArrayNum", what)? {
                MapFieldLookup::Scalar(num_decl, num_val) => {
                    if !matches!(num_decl.kind, PropKind::Int) {
                        return Err(bad(
                            what,
                            format!(
                                "TargetableAllegianceMap.ArrayNum is declared as {:?}, expected an int",
                                num_decl.kind
                            ),
                        ));
                    }
                    match num_val {
                        Value::Int(n) if *n >= 0 => *n as usize,
                        Value::Int(n) => {
                            return Err(bad(what, format!("TargetableAllegianceMap ArrayNum is negative ({n})")));
                        }
                        other => {
                            return Err(bad(
                                what,
                                format!("TargetableAllegianceMap.ArrayNum holds {}, not an int", other.kind_name()),
                            ));
                        }
                    }
                }
                MapFieldLookup::Missing => return Ok(None),
            }
        }
        other => {
            return Err(bad(
                what,
                format!(
                    "TargetableAllegianceMap.Elements is declared as {other:?}, expected an array or Array_Mirror struct"
                ),
            ));
        }
    };
    let free: usize = match map_struct_scalar_field(vm, sv, "NumFreeIndices", what)? {
        MapFieldLookup::Scalar(free_decl, free_val) => {
            if !matches!(free_decl.kind, PropKind::Int) {
                return Err(bad(
                    what,
                    format!(
                        "TargetableAllegianceMap.NumFreeIndices is declared as {:?}, expected an int",
                        free_decl.kind
                    ),
                ));
            }
            match free_val {
                Value::Int(n) if *n >= 0 && (*n as usize) <= total => *n as usize,
                Value::Int(n) => {
                    return Err(bad(
                        what,
                        format!("TargetableAllegianceMap NumFreeIndices ({n}) out of range 0..={total}"),
                    ));
                }
                other => {
                    return Err(bad(
                        what,
                        format!("TargetableAllegianceMap.NumFreeIndices holds {}, not an int", other.kind_name()),
                    ));
                }
            }
        }
        MapFieldLookup::Missing => 0,
    };
    Ok(Some(total > free))
}

/// Strictly checks `TargetableList.TargetableAllegianceMap` (matching `ow-world/src/actors.rs` and `bcyl_tail.rs`):
/// returns `Ok(true)` when populated or opaque non-zero, `Ok(false)` when provably empty, and `VmError::Script` on
/// malformed declarations or slot values.
fn targetable_allegiance_map_non_empty(vm: &Vm, tlist: ObjRef, what: &str) -> Result<bool, VmError> {
    let (p_map, map_kind) = scalar_prop(vm, tlist, "TargetableAllegianceMap", what)?;
    let val = vm.space.read(tlist, PropAddr::scalar(p_map))?;
    match map_kind {
        PropKind::Struct(sid) => {
            let Value::Struct(sv) = val else {
                return Err(bad(
                    what,
                    format!("TargetableAllegianceMap holds {}, not a struct", val.kind_name()),
                ));
            };
            if sv.ty != sid {
                return Err(bad(what, "TargetableAllegianceMap has wrong struct type"));
            }
            if let MapFieldLookup::Scalar(pairs_decl, pairs_val) = map_struct_scalar_field(vm, sv, "Pairs", what)? {
                let PropKind::Struct(pairs_sid) = &pairs_decl.kind else {
                    return Err(bad(
                        what,
                        format!(
                            "TargetableAllegianceMap.Pairs is declared as {:?}, expected a Set_Mirror struct",
                            pairs_decl.kind
                        ),
                    ));
                };
                let Value::Struct(pairs_sv) = pairs_val else {
                    return Err(bad(
                        what,
                        format!(
                            "TargetableAllegianceMap.Pairs holds {}, not a Set_Mirror struct",
                            pairs_val.kind_name()
                        ),
                    ));
                };
                if pairs_sv.ty != *pairs_sid {
                    return Err(bad(what, "TargetableAllegianceMap.Pairs has wrong struct type"));
                }
                if let MapFieldLookup::Scalar(sparse_decl, sparse_val) =
                    map_struct_scalar_field(vm, pairs_sv, "Elements", what)?
                {
                    let PropKind::Struct(sparse_sid) = &sparse_decl.kind else {
                        return Err(bad(
                            what,
                            format!(
                                "TargetableAllegianceMap.Pairs.Elements is declared as {:?}, expected a SparseArray_Mirror struct",
                                sparse_decl.kind
                            ),
                        ));
                    };
                    let Value::Struct(sparse_sv) = sparse_val else {
                        return Err(bad(
                            what,
                            format!(
                                "TargetableAllegianceMap.Pairs.Elements holds {}, not a SparseArray_Mirror struct",
                                sparse_val.kind_name()
                            ),
                        ));
                    };
                    if sparse_sv.ty != *sparse_sid {
                        return Err(bad(what, "TargetableAllegianceMap.Pairs.Elements has wrong struct type"));
                    }
                    if let Some(non_empty) = sparse_elements_non_empty(vm, sparse_sv, what)? {
                        return Ok(non_empty);
                    }
                }
            }
            if let Some(non_empty) = sparse_elements_non_empty(vm, sv, what)? {
                return Ok(non_empty);
            }
            let zero = vm
                .space
                .classes
                .struct_layout(sid)
                .ok_or_else(|| bad(what, "TargetableAllegianceMap struct has no layout"))?
                .zero();
            Ok(!ow_object::value::same_value(val, zero))
        }
        PropKind::Array(_) => match val {
            Value::Array(items) => Ok(!items.is_empty()),
            other => Err(bad(
                what,
                format!("TargetableAllegianceMap holds {}, not an array", other.kind_name()),
            )),
        },
        other => Err(bad(
            what,
            format!("TargetableList.TargetableAllegianceMap is declared as {other:?}, expected a struct or array"),
        )),
    }
}

fn notify_actor_died_engine_base(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    notify_actor_died_impl(c, false)
}

fn notify_actor_died_subclass(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    notify_actor_died_impl(c, true)
}

fn notify_actor_died_impl(c: &mut NativeCall<'_>, check_population: bool) -> Result<Value, VmError> {
    const WHAT: &str = "GearboxEngineGlobals.NotifyActorDied";
    let me = this(c, WHAT)?;
    require_resident(c.vm, me, "receiver", WHAT)?;
    let actor_opt = opt_obj_arg(c, 0, "TheActor", WHAT)?;
    let _keep_body = bool_arg(c, 1, "bKeepBody", WHAT)?;

    // GearboxGlobals / WillowGlobals layer ONLY (not Engine.GearboxEngineGlobals base entry point):
    // ThePopulationMaster when declared on receiver.
    if check_population {
        let class = c.vm.space.heap.get(me)?.class;
        if c.vm.space.prop(class, "ThePopulationMaster").is_some() {
            let (_, pop_master) = read_obj(c.vm, me, "ThePopulationMaster", WHAT)?;
            if pop_master.is_some() {
                return Err(NotYet::not_read(
                    "GearboxGlobals.NotifyActorDied: ThePopulationMaster actor-died notification",
                    RECORD,
                )
                .into());
            }
        }
    }

    // GearboxEngineGlobals layer: TheTargetableList (residency-only-on-dereference: do not dereference
    // TheTargetableList when TheActor is None or confirmed non-ITargetable).
    let (_, tlist_opt) = read_obj(c.vm, me, "TheTargetableList", WHAT)?;
    let Some(tlist) = tlist_opt else {
        return Ok(Value::None);
    };
    let Some(actor) = actor_opt else {
        return Ok(Value::None);
    };
    require_resident(c.vm, actor, "TheActor", WHAT)?;
    let is_targetable = implements_read_only_by_path(c.vm, actor, ITARGETABLE_CLASS)?;
    if is_targetable == Some(false) {
        return Ok(Value::None);
    }

    require_resident(c.vm, tlist, "TheTargetableList", WHAT)?;

    let (p_full, full_kind) = scalar_prop(c.vm, tlist, "FullTargetableList", WHAT)?;
    let PropKind::Array(inner) = full_kind else {
        return Err(bad(WHAT, "TargetableList.FullTargetableList is not declared as an array"));
    };
    if !matches!(*inner, PropKind::Interface { .. } | PropKind::Object { .. }) {
        return Err(bad(
            WHAT,
            "TargetableList.FullTargetableList is not declared as an array of interfaces or objects",
        ));
    }

    let entries: Vec<Value> = match c.vm.space.read(tlist, PropAddr::scalar(p_full))? {
        Value::Array(items) => (**items).clone(),
        other => {
            return Err(bad(
                WHAT,
                format!("FullTargetableList holds {}, not an array", other.kind_name()),
            ));
        }
    };

    let tlist_class = c.vm.space.heap.get(tlist)?.class;
    let allegiance_map_non_empty = if c.vm.space.prop(tlist_class, "TargetableAllegianceMap").is_some() {
        targetable_allegiance_map_non_empty(c.vm, tlist, WHAT)?
    } else {
        false
    };

    match is_targetable {
        Some(false) => return Ok(Value::None),
        None if entries.is_empty() && !allegiance_map_non_empty => return Ok(Value::None),
        None => {
            return Err(NotYet::not_read(
                format!("{WHAT}: TheActor class interface table for {ITARGETABLE_CLASS} is not loaded"),
                RECORD,
            )
            .into());
        }
        Some(true) => {}
    }

    if allegiance_map_non_empty {
        return Err(NotYet::not_read(
            "TargetableList.UnRegisterTargetable: non-empty TargetableAllegianceMap",
            RECORD,
        )
        .into());
    }

    let mut found_match = false;
    for (i, item) in entries.iter().enumerate() {
        let target_obj = match item {
            Value::Interface(o) | Value::Object(o) => *o,
            Value::None => None,
            other => {
                return Err(bad(
                    WHAT,
                    format!("FullTargetableList[{i}] holds {}, not an interface or object", other.kind_name()),
                ));
            }
        };
        if target_obj == Some(actor) {
            found_match = true;
        }
    }

    if !found_match {
        return Ok(Value::None);
    }

    // NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md §1.1 (Layer 4): UnRegisterTargetable evaluates an unresolved
    // ITargetable guard virtual that can block removal before editing FullTargetableList -> refuse write-free.
    Err(NotYet::not_read(
        "TargetableList.UnRegisterTargetable: ITargetable unregister guard virtual on matching FullTargetableList entry",
        "docs/verification/NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md",
    )
    .into())
}

// ---------------------------------------------------------------------------------------------------------------
// §4.10 SeqAct_Latent.AbortFor(Actor latentActor) & Actor.SetNetUpdateTime(float NewUpdateTime)
// ---------------------------------------------------------------------------------------------------------------

fn seq_act_latent_abort_for(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "SeqAct_Latent.AbortFor";
    let me = this(c, WHAT)?;
    require_resident(c.vm, me, "receiver", WHAT)?;
    let latent_actor = opt_obj_arg(c, 0, "latentActor", WHAT)?;

    let (p_aborted, aborted) = read_bool(c.vm, me, "bAborted", WHAT)?;
    let (p_actors, actors_kind) = scalar_prop(c.vm, me, "LatentActors", WHAT)?;
    let PropKind::Array(inner) = actors_kind else {
        return Err(bad(WHAT, "LatentActors is not declared as an array"));
    };
    if !matches!(*inner, PropKind::Object { .. }) {
        return Err(bad(WHAT, "LatentActors is not declared as an array of objects"));
    }

    if aborted {
        return Ok(Value::None);
    }

    let Value::Array(items) = c.vm.space.read(me, PropAddr::scalar(p_actors))? else {
        return Err(bad(WHAT, "LatentActors does not hold an array"));
    };
    let mut found = false;
    for (i, item) in items.iter().enumerate() {
        let entry = match item {
            Value::Object(o) => *o,
            Value::None => None,
            other => {
                return Err(bad(
                    WHAT,
                    format!("LatentActors[{i}] holds {}, not an object", other.kind_name()),
                ));
            }
        };
        if entry == latent_actor {
            found = true;
        }
    }
    if !found {
        return Ok(Value::None);
    }

    check_write(c.vm, me, PropAddr::scalar(p_aborted), &Value::Bool(true))?;
    c.vm.space.write(me, PropAddr::scalar(p_aborted), Value::Bool(true))?;
    Ok(Value::None)
}

fn actor_set_net_update_time(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "Actor.SetNetUpdateTime";
    let me = this(c, WHAT)?;
    require_resident(c.vm, me, "receiver", WHAT)?;
    let new_time = match c.arg(0)? {
        Value::Float(f) if f.is_finite() => *f,
        Value::Float(f) => return Err(bad(WHAT, format!("NewUpdateTime is non-finite ({f})"))),
        other => return Err(bad(WHAT, format!("NewUpdateTime: expected float, found {}", other.kind_name()))),
    };
    let (p_net, _) = read_float(c.vm, me, "NetUpdateTime", WHAT)?;
    check_write(c.vm, me, PropAddr::scalar(p_net), &Value::Float(new_time))?;
    c.vm.space
        .write(me, PropAddr::scalar(p_net), Value::Float(new_time))?;
    Ok(Value::None)
}

// ---------------------------------------------------------------------------------------------------------------
// §4.11 WillowPlayerController.GetWillowPlayerPawn() -> WillowPlayerPawn
// ---------------------------------------------------------------------------------------------------------------

fn get_willow_player_pawn(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPlayerController.GetWillowPlayerPawn";
    let me = this(c, WHAT)?;
    require_resident(c.vm, me, "receiver", WHAT)?;
    let (_, pawn_opt) = read_obj(c.vm, me, "Pawn", WHAT)?;
    let Some(pawn) = pawn_opt else {
        return Ok(Value::Object(None));
    };
    require_resident(c.vm, pawn, "Pawn", WHAT)?;
    if is_a_loaded(c.vm, pawn, WILLOW_PLAYER_PAWN_CLASS)? {
        return Ok(Value::Object(Some(pawn)));
    }
    Err(NotYet::not_read(
        "WillowPlayerController.GetWillowPlayerPawn: non-WillowPlayerPawn (vehicle/proxy) unwrapping interface",
        RECORD,
    )
    .into())
}

#[cfg(test)]
#[path = "l3_l5_tail_tests.rs"]
mod tests;
