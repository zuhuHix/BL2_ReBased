//! Owner: lane IMPL-L14-BLEED-OUT-RESPAWN. Clean-room `ParityMode::Off` bindings for Link 14 (`bleed_out_respawn`,
//! `bleed:50`) bleed-out and respawn natives from `docs/verification/NATIVE_L14_BLEED_OUT_RESPAWN.md` (decision
//! `2026-12-05-11`). AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! **Every rule here is UNVERIFIED in the running game.** `ParityMode::Reference` binds nothing and stays unchanged.
//! Every native checks receiver and referenced object residency without loading (unloaded -> typed `NotRead`),
//! validates declared property and argument kinds (`VmError::Script` on mismatch), and dry-runs heap writes via
//! `Heap::check_write_in` before mutating anything.
//!
//! **Approved Hub rulings (decision `2026-12-05-11`, extending `2026-12-04-05`, Off only):**
//! - **L14-R1:** under `crate::bleed_natives::HeadlessPresentation`, `SkeletalMeshComponent.GetBoneLocation` with a
//!   non-`None` `SkeletalMesh` and empty `SpaceBases` returns `(0, 0, 0)` and logs one `harness input:` line instead of
//!   refusing `LayerAbsent`. (`BoneName == None` or `SkeletalMesh == None` always returns `(0, 0, 0)` with no stand-in.)
//! - **L14-R2:** under `crate::bleed_natives::HeadlessPresentation`, enables logged headless stand-ins for active calls
//!   to `ParticleSystemComponent.DeactivateSystem`, `Emitter.SetTemplate` (non-`None` `ParticleSystemComponent`),
//!   `EmitterPool.SpawnEmitter` (non-`None` `EmitterTemplate`), `WorldSoundManager.StaticPlayWorldAkEvent` (non-`None`
//!   `InSoundCue`), and `WillowEffectCoordinator.PushEffect` / `PopEffect` (non-`None` `Target` and `TheDefinition`, and
//!   matching `Processes` entry for `PopEffect`). Without `HeadlessPresentation`, each active path refuses with typed
//!   `NotPorted` before any write; exact no-op paths stay unconditional.

use std::cell::RefCell;
use std::rc::Rc;

use ow_core::detmap::{DetMap, DetSet};
use ow_core::{NotYet, ParityMode};
use ow_object::heap::Origin;
use ow_object::ids::{ObjRef, PropAddr, PropId, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;

use crate::bleed_natives::{commit_set_hidden, headless_presentation, preflight_set_hidden};
use crate::hit::{bind_fn, this, with_state};

/// Where these rules are recorded.
pub const RECORD: &str = "docs/verification/NATIVE_L14_BLEED_OUT_RESPAWN.md";

/// Group A — Pure gameplay and state bookkeeping native paths (Off only).
pub const SKILL_GET_SKILL_STATE: &str = "WillowGame.Skill.GetSkillState";
pub const SKILL_IS_FOR_INSTIGATOR: &str = "WillowGame.Skill.IsSkillForInstigator";
pub const NOT_EQUAL_INTERFACE_INTERFACE: &str = "Core.Object.NotEqual_InterfaceInterface";
pub const GET_INJURED_DEFINITION: &str = "WillowGame.WillowPlayerController.GetInjuredDefinition";
pub const HUD_GET_HUD_MOVIE: &str = "WillowGame.WillowHUD.GetHUDMovie";
pub const HUD_START_FADE: &str = "WillowGame.WillowHUD.StartFade";
pub const PAWN_SET_ANCHOR: &str = "Engine.Pawn.SetAnchor";
pub const GET_VEHICLE_LIFETIME_MANAGER: &str = "WillowGame.WillowGlobals.GetVehicleLifetimeManager";
pub const NOTIFY_SET_CINEMATIC_MODE: &str = "WillowGame.VehicleLifetimeManager.NotifySetCinematicMode";
pub const GET_STREAMING_PERSISTENT_MAP_NAME: &str = "Engine.WorldInfo.GetStreamingPersistentMapName";
/// `WillowGame.WillowPawn.IsSplitScreen()` (`docs/verification/NATIVE_AI_CLEAR_STATE.md` §2, PR #913; UNVERIFIED).
pub const WILLOW_PAWN_IS_SPLIT_SCREEN: &str = "WillowGame.WillowPawn.IsSplitScreen";

/// Group B — Physics and skeleton native paths (Off only; `Actor.Trace` lives in `ow_world::world::actor_trace`).
pub const GET_BONE_LOCATION: &str = "Engine.SkeletalMeshComponent.GetBoneLocation";
pub const SET_RB_COLLIDES_WITH_CHANNEL: &str = "Engine.PrimitiveComponent.SetRBCollidesWithChannel";

/// Group C — Presentation, audio, particles, and coordinated effects native paths (Off only).
pub const MATERIAL_INTERFACE_GET_MATERIAL: &str = "Engine.MaterialInterface.GetMaterial";
pub const PSC_DEACTIVATE_SYSTEM: &str = "Engine.ParticleSystemComponent.DeactivateSystem";
pub const EMITTER_SET_TEMPLATE: &str = "Engine.Emitter.SetTemplate";
pub const EMITTER_POOL_SPAWN_EMITTER: &str = "Engine.EmitterPool.SpawnEmitter";
pub const STATIC_PLAY_WORLD_AK_EVENT: &str = "Engine.WorldSoundManager.StaticPlayWorldAkEvent";
pub const EFFECT_COORDINATOR_PUSH: &str = "WillowGame.WillowEffectCoordinator.PushEffect";
pub const EFFECT_COORDINATOR_POP: &str = "WillowGame.WillowEffectCoordinator.PopEffect";
/// Coordinator target-proxy interface checked load-free by `PushEffect` and `PopEffect` (`#884` §4.6).
pub const COORDINATOR_TARGET_PROXY_INTERFACE: &str = "WillowGame.ICoordinatedEffectTargetProxy";

/// Per-call `harness input:` log lines under approved Hub rulings L14-R1 and L14-R2 (`2026-12-05-11`).
pub const GET_BONE_LOCATION_HEADLESS_LINE: &str = "harness input: SkeletalMeshComponent.GetBoneLocation returned \
     (0, 0, 0) for unpopulated SpaceBases (headless presentation stand-in, hub ruling 2026-12-05-11 L14-R1; UNVERIFIED)";
pub const DEACTIVATE_SYSTEM_HEADLESS_LINE: &str = "harness input: ParticleSystemComponent.DeactivateSystem committed \
     state flags and LastRenderTime and skipped emitter teardown and Wwise stop-audio (headless presentation stand-in, \
     hub ruling 2026-12-05-11 L14-R2; UNVERIFIED)";
pub const EMITTER_SET_TEMPLATE_HEADLESS_LINE: &str = "harness input: Emitter.SetTemplate committed \
     bDestroyOnSystemFinish and ParticleSystemComponent.Template and skipped particle activation/reattach (headless \
     presentation stand-in, hub ruling 2026-12-05-11 L14-R2; UNVERIFIED)";
pub const SPAWN_EMITTER_HEADLESS_LINE: &str = "harness input: EmitterPool.SpawnEmitter returned None without pooling \
     or activating particles (headless presentation stand-in, hub ruling 2026-12-05-11 L14-R2; UNVERIFIED)";
pub const PLAY_WORLD_AK_EVENT_HEADLESS_LINE: &str = "harness input: WorldSoundManager.StaticPlayWorldAkEvent returned \
     zeroed AkPlayingInfo and skipped Wwise audio playback (headless presentation stand-in, hub ruling 2026-12-05-11 \
     L14-R2; UNVERIFIED)";
pub const PUSH_EFFECT_HEADLESS_LINE: &str = "harness input: WillowEffectCoordinator.PushEffect returned remaining \
     EffectDuration and skipped coordinated VFX/material/audio stack (headless presentation stand-in, hub ruling \
     2026-12-05-11 L14-R2; UNVERIFIED)";
pub const POP_EFFECT_HEADLESS_LINE: &str = "harness input: WillowEffectCoordinator.PopEffect skipped coordinated \
     effect teardown (headless presentation stand-in, hub ruling 2026-12-05-11 L14-R2; UNVERIFIED)";

/// Verified cooked `Engine.PrimitiveComponent.RBCollisionChannelContainer` bool field names in `ERBCollisionChannel`
/// order (fallback when a synthetic parameter declaration attaches no enum layout).
const RB_COLLISION_CHANNEL_FIELDS: [&str; 25] = [
    "Default",
    "Nothing",
    "Pawn",
    "Vehicle",
    "Water",
    "GameplayPhysics",
    "EffectPhysics",
    "Untitled1",
    "Untitled2",
    "TossedItems",
    "TossedItemsPlayerVehicle",
    "Cloth",
    "FluidDrain",
    "SoftBody",
    "FracturedMeshPart",
    "BlockingVolume",
    "DeadPawn",
    "Clothing",
    "ClothingCollision",
    "TossedItemsEnemyVehicle",
    "PlayerVehicle",
    "EnemyVehicle",
    "PlayerVehicleEnemyVehicle",
    "TossedItemsPlayerVehicleEnemyVehicle",
    "WillowPickup",
];

/// Binds all 20 Link 14 bleed-out and respawn natives in `ParityMode::Off` (keep-existing).
/// `ParityMode::Reference` binds nothing.
pub fn register(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    bind_fn(vm, SKILL_GET_SKILL_STATE, skill_get_skill_state)?;
    bind_fn(vm, SKILL_IS_FOR_INSTIGATOR, skill_is_for_instigator)?;
    bind_fn(vm, NOT_EQUAL_INTERFACE_INTERFACE, not_equal_interface_interface)?;
    bind_fn(vm, GET_INJURED_DEFINITION, get_injured_definition)?;
    bind_fn(vm, HUD_GET_HUD_MOVIE, hud_get_hud_movie)?;
    bind_fn(vm, HUD_START_FADE, hud_start_fade)?;
    bind_fn(vm, PAWN_SET_ANCHOR, pawn_set_anchor)?;
    bind_fn(vm, GET_VEHICLE_LIFETIME_MANAGER, get_vehicle_lifetime_manager)?;
    bind_fn(vm, NOTIFY_SET_CINEMATIC_MODE, notify_set_cinematic_mode)?;
    bind_fn(vm, GET_STREAMING_PERSISTENT_MAP_NAME, get_streaming_persistent_map_name)?;
    bind_fn(vm, WILLOW_PAWN_IS_SPLIT_SCREEN, willow_pawn_is_split_screen)?;
    bind_fn(vm, GET_BONE_LOCATION, get_bone_location)?;
    bind_fn(vm, SET_RB_COLLIDES_WITH_CHANNEL, set_rb_collides_with_channel)?;
    bind_fn(vm, MATERIAL_INTERFACE_GET_MATERIAL, material_interface_get_material)?;
    bind_fn(vm, PSC_DEACTIVATE_SYSTEM, psc_deactivate_system)?;
    bind_fn(vm, EMITTER_SET_TEMPLATE, emitter_set_template)?;
    bind_fn(vm, EMITTER_POOL_SPAWN_EMITTER, emitter_pool_spawn_emitter)?;
    bind_fn(vm, STATIC_PLAY_WORLD_AK_EVENT, static_play_world_ak_event)?;
    bind_fn(vm, EFFECT_COORDINATOR_PUSH, effect_coordinator_push)?;
    bind_fn(vm, EFFECT_COORDINATOR_POP, effect_coordinator_pop)?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------
// Shared preflight & reflected property helpers
// ---------------------------------------------------------------------------------------------------------------

fn bad(what: &str, message: impl Into<String>) -> VmError {
    VmError::Script {
        function: what.to_string(),
        message: message.into(),
    }
}

fn after_partial_writes(e: VmError) -> VmError {
    match e {
        VmError::NotYet(mut n) => {
            if !n.what.starts_with("stopped after partial writes: ") {
                n.what = format!("stopped after partial writes: {}", n.what).into();
            }
            VmError::NotYet(n)
        }
        other => other,
    }
}

fn marks(vm: &Vm) -> (u64, u64, u64, u64) {
    (
        vm.space.heap.committed_writes(),
        vm.rng.draws(),
        vm.defs.load_transitions(),
        vm.class_code_loads(),
    )
}

fn after_counted_writes(vm: &Vm, before: (u64, u64, u64, u64), e: VmError) -> VmError {
    if marks(vm) != before {
        after_partial_writes(e)
    } else {
        e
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

fn read_int(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, i32), VmError> {
    let (p, d) = prop_decl(vm, o, name, what)?;
    if !matches!(d.kind, PropKind::Int) || d.array_dim != 1 {
        return Err(bad(what, format!("{name} is not declared as a scalar int")));
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Int(n) => Ok((p, *n)),
        other => Err(bad(what, format!("{name} holds {}, not an int", other.kind_name()))),
    }
}

fn read_float(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, f32), VmError> {
    let (p, d) = prop_decl(vm, o, name, what)?;
    if !matches!(d.kind, PropKind::Float) || d.array_dim != 1 {
        return Err(bad(what, format!("{name} is not declared as a scalar float")));
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Float(f) => Ok((p, *f)),
        other => Err(bad(what, format!("{name} holds {}, not a float", other.kind_name()))),
    }
}

fn read_finite_float(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, f32), VmError> {
    let (p, f) = read_float(vm, o, name, what)?;
    if !f.is_finite() {
        return Err(bad(what, format!("{name} holds non-finite float {f}")));
    }
    Ok((p, f))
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

fn check_not_skipped(vm: &Vm, obj: ObjRef, prop: PropId, name: &str, what: &str) -> Result<(), VmError> {
    if vm.defs.is_skipped(&vm.space, obj, prop) {
        return Err(NotYet::not_read(format!("{what}: {name} was skipped when decoded"), RECORD).into());
    }
    Ok(())
}

fn name_text<'a>(vm: &'a Vm, id: ow_object::ids::NameId, what: &str) -> Result<std::borrow::Cow<'a, str>, VmError> {
    vm.space
        .names
        .get(id)
        .ok_or_else(|| bad(what, format!("invalid NameId {id:?}")))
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
    match &v {
        Value::Struct(st) if st.ty == sid => Ok((p, sid, v)),
        Value::Struct(_) => Err(bad(what, format!("{name} holds a struct of unexpected type"))),
        _ => Err(bad(what, format!("{name} holds {}, not a struct", v.kind_name()))),
    }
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
        match item {
            Value::Struct(st) if st.ty == sid => {}
            Value::Struct(_) => return Err(bad(what, format!("{name} contains a struct of unexpected type"))),
            _ => {
                return Err(bad(
                    what,
                    format!("{name} contains {}, not a struct", item.kind_name()),
                ));
            }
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

fn req_obj_arg(c: &NativeCall<'_>, i: usize, what: &str) -> Result<Option<ObjRef>, VmError> {
    if !c.has(i) {
        return Err(bad(what, format!("missing object argument {i}")));
    }
    match c.arg(i)? {
        Value::Object(r) => Ok(*r),
        Value::None => Ok(None),
        other => Err(bad(what, format!("argument {i} holds {}, not an object", other.kind_name()))),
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

fn req_finite_float_arg(c: &NativeCall<'_>, i: usize, what: &str) -> Result<f32, VmError> {
    if !c.has(i) {
        return Err(bad(what, format!("missing float argument {i}")));
    }
    match c.arg(i)? {
        Value::Float(f) if f.is_finite() => Ok(*f),
        Value::Float(f) => Err(bad(what, format!("argument {i} holds non-finite float {f}"))),
        other => Err(bad(what, format!("argument {i} holds {}, not a float", other.kind_name()))),
    }
}

fn opt_float_arg(c: &NativeCall<'_>, i: usize, default: f32, what: &str) -> Result<f32, VmError> {
    if !c.has(i) {
        return Ok(default);
    }
    match c.arg(i)? {
        Value::Float(f) => Ok(*f),
        Value::None => Ok(default),
        other => Err(bad(what, format!("argument {i} holds {}, not a float", other.kind_name()))),
    }
}

fn expected_param_struct_id(c: &NativeCall<'_>, idx: usize, fallback_path: &str) -> Option<StructId> {
    if let Some(func) = c.vm.function(c.function)
        && let Some(param) = func.params.get(idx)
        && let PropKind::Struct(sid) = param.kind
    {
        return Some(sid);
    }
    c.vm.space.classes.struct_by_path(fallback_path)
}

fn validate_vector_arg(c: &NativeCall<'_>, idx: usize, v: &Value, what: &str) -> Result<(), VmError> {
    let vm = &*c.vm;
    let Value::Struct(st) = v else {
        return Err(bad(what, format!("expected a Vector struct, got {}", v.kind_name())));
    };
    if let Some(expected) = expected_param_struct_id(c, idx, "Core.Object.Vector")
        && st.ty != expected
    {
        return Err(bad(what, "argument struct type does not match Core.Object.Vector"));
    }
    let layout = vm
        .space
        .classes
        .struct_layout(st.ty)
        .ok_or_else(|| bad(what, "Vector struct has no layout"))?;
    for axis in ["X", "Y", "Z"] {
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
            Some(Value::Float(f)) if f.is_finite() => {}
            Some(Value::Float(_)) => return Err(bad(what, format!("Vector.{axis} is not finite"))),
            _ => return Err(bad(what, format!("Vector.{axis} is not a float"))),
        }
    }
    Ok(())
}

fn validate_rotator_arg(c: &NativeCall<'_>, idx: usize, v: &Value, what: &str) -> Result<(), VmError> {
    let vm = &*c.vm;
    let Value::Struct(st) = v else {
        return Err(bad(what, format!("SpawnRotation holds {}, not a Rotator struct", v.kind_name())));
    };
    if let Some(expected) = expected_param_struct_id(c, idx, "Core.Object.Rotator")
        && st.ty != expected
    {
        return Err(bad(what, "SpawnRotation struct type does not match Core.Object.Rotator"));
    }
    let layout = vm
        .space
        .classes
        .struct_layout(st.ty)
        .ok_or_else(|| bad(what, "Rotator struct has no layout"))?;
    for axis in ["Pitch", "Yaw", "Roll"] {
        let name = vm
            .space
            .names
            .find(axis)
            .ok_or_else(|| bad(what, format!("Rotator declares no {axis}")))?;
        let (fidx, decl) = layout
            .field(name)
            .ok_or_else(|| bad(what, format!("Rotator declares no {axis}")))?;
        if !matches!(decl.kind, PropKind::Int) || decl.array_dim != 1 {
            return Err(bad(what, format!("Rotator.{axis} is not a scalar int")));
        }
        match st.fields.get(fidx as usize) {
            Some(Value::Int(_)) => {}
            _ => return Err(bad(what, format!("Rotator.{axis} is not an int"))),
        }
    }
    Ok(())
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

fn require_world_info(vm: &Vm, actor: ObjRef, what: &str) -> Result<ObjRef, VmError> {
    let Some(wi) = resolve_world_info(vm, actor, what)? else {
        return Err(NotYet::layer_absent("the world's WorldInfo", "ow-world (World::new)", RECORD).into());
    };
    resident(vm, wi)?;
    Ok(wi)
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

fn check_struct_defined(classes: &ow_object::layout::ClassTable, sid: StructId) -> Result<(), String> {
    let Some(layout) = classes.struct_layout(sid) else {
        return Err("struct layout is not defined".to_string());
    };
    for (_, decl) in layout.fields() {
        if let PropKind::Struct(nested) = decl.kind {
            check_struct_defined(classes, nested)?;
        }
    }
    Ok(())
}

fn zero_struct(vm: &Vm, sid: StructId, label: &str, what: &str) -> Result<Value, VmError> {
    check_struct_defined(&vm.space.classes, sid)
        .map_err(|e| bad(what, format!("{label}: {e}")))?;
    Ok(vm.space.classes.zero_value(&PropKind::Struct(sid)))
}

fn return_struct_id(c: &NativeCall<'_>, fallback_path: &str, what: &str) -> Result<StructId, VmError> {
    if let Some(func) = c.vm.function(c.function)
        && let Some(ret) = &func.result
        && let PropKind::Struct(sid) = ret.kind
    {
        return Ok(sid);
    }
    c.vm
        .space
        .classes
        .struct_by_path(fallback_path)
        .ok_or_else(|| bad(what, format!("return struct {fallback_path} is not registered")))
}

// ---------------------------------------------------------------------------------------------------------------
// §2.1 WillowGame.Skill.GetSkillState()
// ---------------------------------------------------------------------------------------------------------------

fn skill_get_skill_state(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "Skill.GetSkillState";
    let me = this(c, WHAT)?;
    resident(c.vm, me)?;
    let (_, _, state) = read_byte(c.vm, me, "SkillState", WHAT)?;
    Ok(Value::Byte(state))
}

// ---------------------------------------------------------------------------------------------------------------
// §2.2 WillowGame.Skill.IsSkillForInstigator(Controller Instigator)
// ---------------------------------------------------------------------------------------------------------------

fn skill_is_for_instigator(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "Skill.IsSkillForInstigator";
    let me = this(c, WHAT)?;
    resident(c.vm, me)?;
    let arg = req_obj_arg(c, 0, WHAT)?;
    let (_, instigator) = read_obj(c.vm, me, "SkillInstigator", WHAT)?;
    Ok(Value::Bool(instigator == arg))
}

// ---------------------------------------------------------------------------------------------------------------
// §2.3 Core.Object.NotEqual_InterfaceInterface(interface A, interface B)
// ---------------------------------------------------------------------------------------------------------------

fn interface_arg(c: &NativeCall<'_>, i: usize, what: &str) -> Result<Option<ObjRef>, VmError> {
    if !c.has(i) {
        return Err(bad(what, format!("missing interface argument {i}")));
    }
    match c.arg(i)? {
        Value::Interface(r) | Value::Object(r) => Ok(*r),
        Value::None => Ok(None),
        other => Err(bad(what, format!("argument {i} holds {}, not an interface", other.kind_name()))),
    }
}

fn not_equal_interface_interface(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "Object.NotEqual_InterfaceInterface";
    let a = interface_arg(c, 0, WHAT)?;
    let b = interface_arg(c, 1, WHAT)?;
    // #884 §2.3: Value::Interface(Option<ObjRef>) does not carry interface descriptor identity, so two non-None
    // interface values referencing the same object must refuse write-free with NotPorted.
    match (a, b) {
        (None, None) => Ok(Value::Bool(false)),
        (Some(x), Some(y)) if x == y => Err(NotYet::not_ported(
            "Object.NotEqual_InterfaceInterface: same-object interface identity comparison",
            RECORD,
        )
        .into()),
        _ => Ok(Value::Bool(true)),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// §2.4 WillowGame.WillowPlayerController.GetInjuredDefinition()
// ---------------------------------------------------------------------------------------------------------------

fn name_based_path_non_empty(vm: &Vm, path_val: &Value, sid: StructId, what: &str) -> Result<bool, VmError> {
    let Value::Struct(st) = path_val else {
        return Err(bad(what, format!("InjuredDefOverridePath holds {}, not a struct", path_val.kind_name())));
    };
    if st.ty != sid {
        return Err(bad(what, "InjuredDefOverridePath struct type does not match declaration"));
    }
    let layout = vm
        .space
        .classes
        .struct_layout(sid)
        .ok_or_else(|| bad(what, "NameBasedObjectPath struct has no layout"))?;
    let Some(field_name) = vm.space.names.find("PathComponentNames") else {
        return Err(bad(what, "NameBasedObjectPath declares no PathComponentNames"));
    };
    let (idx, field_decl) = layout
        .field(field_name)
        .ok_or_else(|| bad(what, "NameBasedObjectPath declares no PathComponentNames"))?;
    if field_decl.array_dim < 1 {
        return Err(bad(
            what,
            format!(
                "NameBasedObjectPath.PathComponentNames has invalid array_dim {}",
                field_decl.array_dim
            ),
        ));
    }
    let is_real_name = |v: &Value| -> Result<bool, VmError> {
        match v {
            Value::Name(n) => {
                let t = name_text(vm, *n, what)?;
                Ok(!t.is_empty() && !t.eq_ignore_ascii_case("None"))
            }
            Value::None => Ok(false),
            other => Err(bad(
                what,
                format!("PathComponentNames element holds {}, not a name", other.kind_name()),
            )),
        }
    };
    // Cooked BL2 `NameBasedObjectPath.PathComponentNames` is a fixed-size `Name[6]` (`array_dim == 6`, stored in
    // `array_dim` contiguous struct field slots); also accept scalar `Name` (`array_dim == 1`) and dynamic
    // `array<name>` (`PropKind::Array(Name)` with `array_dim == 1`). Validate every slot before answering.
    match &field_decl.kind {
        PropKind::Name => {
            let start = idx as usize;
            let end = start
                .checked_add(field_decl.array_dim as usize)
                .ok_or_else(|| bad(what, "NameBasedObjectPath.PathComponentNames slot range overflow"))?;
            let Some(slots) = st.fields.get(start..end) else {
                return Err(bad(
                    what,
                    format!(
                        "NameBasedObjectPath.PathComponentNames missing fixed-array slots (expected {})",
                        field_decl.array_dim
                    ),
                ));
            };
            let mut any = false;
            for slot in slots {
                if is_real_name(slot)? {
                    any = true;
                }
            }
            Ok(any)
        }
        PropKind::Array(inner) if matches!(inner.as_ref(), PropKind::Name) && field_decl.array_dim == 1 => {
            let Some(slot) = st.fields.get(idx as usize) else {
                return Err(bad(what, "NameBasedObjectPath.PathComponentNames field is missing"));
            };
            let Value::Array(items) = slot else {
                return Err(bad(
                    what,
                    format!("NameBasedObjectPath.PathComponentNames holds {}, not an array", slot.kind_name()),
                ));
            };
            let mut any = false;
            for item in items.iter() {
                if is_real_name(item)? {
                    any = true;
                }
            }
            Ok(any)
        }
        other => Err(bad(
            what,
            format!(
                "NameBasedObjectPath.PathComponentNames has unsupported declaration {other:?}[{}]",
                field_decl.array_dim
            ),
        )),
    }
}

fn get_injured_definition(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPlayerController.GetInjuredDefinition";
    let me = this(c, WHAT)?;
    resident(c.vm, me)?;
    let (_, player_class) = read_obj(c.vm, me, "PlayerClass", WHAT)?;
    let Some(pc) = player_class else {
        return Ok(Value::Object(None));
    };
    resident(c.vm, pc)?;

    let resolved_pawn = match read_obj(c.vm, me, "Pawn", WHAT)?.1 {
        Some(p) => {
            resident(c.vm, p)?;
            if is_a(c.vm, p, "Engine.Vehicle")? {
                let (_, driver) = read_obj(c.vm, p, "Driver", WHAT)?;
                if let Some(d) = driver {
                    resident(c.vm, d)?;
                }
                driver
            } else {
                Some(p)
            }
        }
        None => None,
    };

    let use_override = if let Some(pawn) = resolved_pawn
        && is_a(c.vm, pawn, "WillowGame.WillowPlayerPawn")?
    {
        read_int(c.vm, pawn, "UseInjuredDefinitionOverride", WHAT)?.1 > 0
    } else {
        false
    };

    if use_override {
        let (p_override_def, override_def) = read_obj(c.vm, pc, "CharacterInjuredDefinitionOverride", WHAT)?;
        check_not_skipped(c.vm, pc, p_override_def, "CharacterInjuredDefinitionOverride", WHAT)?;
        if override_def.is_some() {
            return Ok(Value::Object(override_def));
        }
        let (p_override_path, path_sid, path_val) = read_struct(c.vm, pc, "InjuredDefOverridePath", WHAT)?;
        check_not_skipped(c.vm, pc, p_override_path, "InjuredDefOverridePath", WHAT)?;
        if name_based_path_non_empty(c.vm, &path_val, path_sid, WHAT)? {
            return Err(NotYet::not_read(
                "WillowPlayerController.GetInjuredDefinition: synchronous load of InjuredDefOverridePath",
                RECORD,
            )
            .into());
        }
    }

    let (p_base_def, base_def) = read_obj(c.vm, pc, "CharacterInjuredDefinition", WHAT)?;
    check_not_skipped(c.vm, pc, p_base_def, "CharacterInjuredDefinition", WHAT)?;
    Ok(Value::Object(base_def))
}

// ---------------------------------------------------------------------------------------------------------------
// §2.5 WillowGame.WillowHUD.GetHUDMovie()
// ---------------------------------------------------------------------------------------------------------------

fn hud_get_hud_movie(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowHUD.GetHUDMovie";
    let me = this(c, WHAT)?;
    resident(c.vm, me)?;
    let (_, movie) = read_obj(c.vm, me, "HUDMovie", WHAT)?;
    Ok(Value::Object(movie))
}

// ---------------------------------------------------------------------------------------------------------------
// §2.6 WillowGame.WillowHUD.StartFade(float InOpacity, float InFadeDuration, optional Color InColor)
// ---------------------------------------------------------------------------------------------------------------

fn hud_start_fade(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowHUD.StartFade";
    let me = this(c, WHAT)?;
    resident(c.vm, me)?;
    let in_opacity = req_finite_float_arg(c, 0, WHAT)?;
    let in_duration = req_finite_float_arg(c, 1, WHAT)?;
    let wi = require_world_info(c.vm, me, WHAT)?;
    let (_, time_seconds) = read_finite_float(c.vm, wi, "TimeSeconds", WHAT)?;

    let (p_start_op, _) = read_float(c.vm, me, "ScreenFadeStartOpacity", WHAT)?;
    let (p_op, cur_op) = read_float(c.vm, me, "ScreenFadeOpacity", WHAT)?;
    let (p_dur, _) = read_float(c.vm, me, "ScreenFadeDuration", WHAT)?;
    let (p_start_time, _) = read_float(c.vm, me, "ScreenFadeStartTime", WHAT)?;
    let (p_color, color_sid, _) = read_struct(c.vm, me, "ScreenFadeColor", WHAT)?;

    let color_val = if !c.has(2) || matches!(c.arg(2)?, Value::None) {
        zero_struct(c.vm, color_sid, "ScreenFadeColor", WHAT)?
    } else {
        let arg = c.arg(2)?;
        match arg {
            Value::Struct(st) if st.ty == color_sid => arg.clone(),
            Value::Struct(_) => return Err(bad(WHAT, "InColor struct type does not match ScreenFadeColor")),
            other => return Err(bad(WHAT, format!("InColor holds {}, not a Color struct", other.kind_name()))),
        }
    };

    check_write(c.vm, me, p_start_op, &Value::Float(cur_op), WHAT)?;
    check_write(c.vm, me, p_op, &Value::Float(in_opacity), WHAT)?;
    check_write(c.vm, me, p_dur, &Value::Float(in_duration), WHAT)?;
    check_write(c.vm, me, p_start_time, &Value::Float(time_seconds), WHAT)?;
    check_write(c.vm, me, p_color, &color_val, WHAT)?;

    c.vm.space.write(me, PropAddr::scalar(p_start_op), Value::Float(cur_op))?;
    c.vm.space.write(me, PropAddr::scalar(p_op), Value::Float(in_opacity))?;
    c.vm.space.write(me, PropAddr::scalar(p_dur), Value::Float(in_duration))?;
    c.vm.space
        .write(me, PropAddr::scalar(p_start_time), Value::Float(time_seconds))?;
    c.vm.space.write(me, PropAddr::scalar(p_color), color_val)?;
    Ok(Value::None)
}

// ---------------------------------------------------------------------------------------------------------------
// §2.7 Engine.Pawn.SetAnchor(NavigationPoint NewAnchor)
// ---------------------------------------------------------------------------------------------------------------

fn pawn_set_anchor(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "Pawn.SetAnchor";
    let me = this(c, WHAT)?;
    resident(c.vm, me)?;
    let new_anchor = req_obj_arg(c, 0, WHAT)?;
    if let Some(na) = new_anchor {
        // #884 §2.7: validate Engine.NavigationPoint class from the handle without loading; residency is required
        // only when NewAnchor.AnchoredPawn will actually be written (non-human-controlled pawn path).
        if !is_a(c.vm, na, "Engine.NavigationPoint")? {
            return Err(bad(
                WHAT,
                format!("NewAnchor {} is not an Engine.NavigationPoint", path_of(c.vm, na)),
            ));
        }
    }

    let (p_anchor, old_anchor) = read_obj(c.vm, me, "Anchor", WHAT)?;
    let (p_last_anchor, _) = read_obj(c.vm, me, "LastAnchor", WHAT)?;
    let (p_last_valid_time, _) = read_float(c.vm, me, "LastValidAnchorTime", WHAT)?;
    let (_, controller) = read_obj(c.vm, me, "Controller", WHAT)?;
    let (_, driven_vehicle) = read_obj(c.vm, me, "DrivenVehicle", WHAT)?;

    let old_anchor_info = if let Some(old) = old_anchor {
        resident(c.vm, old)?;
        let (p_old_pawn, old_anchored) = read_obj(c.vm, old, "AnchoredPawn", WHAT)?;
        let (p_old_time, _) = read_float(c.vm, old, "LastAnchoredPawnTime", WHAT)?;
        if old_anchored == Some(me) {
            Some((old, p_old_pawn, p_old_time))
        } else {
            None
        }
    } else {
        None
    };

    // #884 §2.7: require WorldInfo only when OldAnchor.LastAnchoredPawnTime or Pawn.LastValidAnchorTime is written.
    let time_seconds = if old_anchor_info.is_some() || new_anchor.is_some() {
        let wi = require_world_info(c.vm, me, WHAT)?;
        read_finite_float(c.vm, wi, "TimeSeconds", WHAT)?.1
    } else {
        0.0
    };

    let clear_old = if let Some((old, p_old_pawn, p_old_time)) = old_anchor_info {
        check_write(c.vm, old, p_old_pawn, &Value::Object(None), WHAT)?;
        check_write(c.vm, old, p_old_time, &Value::Float(time_seconds), WHAT)?;
        Some((old, p_old_pawn, p_old_time))
    } else {
        None
    };

    check_write(c.vm, me, p_anchor, &Value::Object(new_anchor), WHAT)?;

    let set_new_anchored = if let Some(na) = new_anchor {
        check_write(c.vm, me, p_last_valid_time, &Value::Float(time_seconds), WHAT)?;
        check_write(c.vm, me, p_last_anchor, &Value::Object(Some(na)), WHAT)?;

        let eff_ctrl = if let Some(ctrl) = controller {
            resident(c.vm, ctrl)?;
            Some(ctrl)
        } else if let Some(veh) = driven_vehicle {
            resident(c.vm, veh)?;
            let (_, vctrl) = read_obj(c.vm, veh, "Controller", WHAT)?;
            if let Some(vc) = vctrl {
                resident(c.vm, vc)?;
            }
            vctrl
        } else {
            None
        };

        let is_human = match eff_ctrl {
            Some(ctrl) => read_bool(c.vm, ctrl, "bIsHumanPlayer", WHAT)?.1,
            None => false,
        };
        if !is_human {
            resident(c.vm, na)?;
            let (p_na_pawn, _) = read_obj(c.vm, na, "AnchoredPawn", WHAT)?;
            check_write(c.vm, na, p_na_pawn, &Value::Object(Some(me)), WHAT)?;
            Some((na, p_na_pawn))
        } else {
            None
        }
    } else {
        None
    };

    // Commit in native order (marking any unexpected post-write failure `after_partial_writes`).
    let before = marks(c.vm);
    let commit = (|| -> Result<(), VmError> {
        if let Some((old, p_old_pawn, p_old_time)) = clear_old {
            c.vm.space.write(old, PropAddr::scalar(p_old_pawn), Value::Object(None))?;
            c.vm.space
                .write(old, PropAddr::scalar(p_old_time), Value::Float(time_seconds))?;
        }
        c.vm.space.write(me, PropAddr::scalar(p_anchor), Value::Object(new_anchor))?;
        if let Some(na) = new_anchor {
            c.vm.space
                .write(me, PropAddr::scalar(p_last_valid_time), Value::Float(time_seconds))?;
            c.vm.space.write(me, PropAddr::scalar(p_last_anchor), Value::Object(Some(na)))?;
            if let Some((na_ref, p_na_pawn)) = set_new_anchored {
                c.vm.space
                    .write(na_ref, PropAddr::scalar(p_na_pawn), Value::Object(Some(me)))?;
            }
        }
        Ok(())
    })();
    commit.map_err(|e| after_counted_writes(c.vm, before, e))?;
    Ok(Value::None)
}

// ---------------------------------------------------------------------------------------------------------------
// §2.8 WillowGame.WillowGlobals.GetVehicleLifetimeManager()
// ---------------------------------------------------------------------------------------------------------------

/// Per-VM guard against duplicate `VehicleLifetimeManager` publication when `WillowGlobals.GetVehicleLifetimeManager`
/// re-enters during `PreBeginPlay`/`PostBeginPlay` or is retried after a failed spawn callback once `Actors` already
/// contains the newly spawned manager actor.
#[derive(Default)]
struct VehicleLifetimeManagerGuard {
    in_progress: DetSet<ObjRef>,
    failed: DetMap<ObjRef, VmError>,
}

fn vlm_guard(vm: &mut Vm) -> Result<Rc<RefCell<VehicleLifetimeManagerGuard>>, VmError> {
    if let Some(svc) = vm.service::<VehicleLifetimeManagerGuard>() {
        return Ok(svc);
    }
    vm.add_service(VehicleLifetimeManagerGuard::default())?;
    vm.service::<VehicleLifetimeManagerGuard>()
        .ok_or_else(|| bad(GET_VEHICLE_LIFETIME_MANAGER, "VehicleLifetimeManagerGuard service missing"))
}

fn get_vehicle_lifetime_manager(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowGlobals.GetVehicleLifetimeManager";
    const VLM_CLASS: &str = "WillowGame.VehicleLifetimeManager";
    let me = this(c, WHAT)?;
    resident(c.vm, me)?;
    let (p_vlm, current) = read_obj(c.vm, me, "TheVehicleLifetimeManager", WHAT)?;
    if current.is_some() {
        return Ok(Value::Object(current));
    }
    if let Some(svc) = c.vm.service::<VehicleLifetimeManagerGuard>() {
        let guard = svc
            .try_borrow()
            .map_err(|_| VmError::ServiceBorrowed("VehicleLifetimeManagerGuard"))?;
        if guard.in_progress.contains(&me) {
            return Err(NotYet::not_ported(
                "WillowGlobals.GetVehicleLifetimeManager: re-entrant creation while manager spawn is in progress",
                RECORD,
            )
            .into());
        }
        if let Some(prev) = guard.failed.get(&me) {
            return Err(prev.clone());
        }
    }

    // #884 §2.8: resolve WorldInfo and check NetMode FIRST — absent world or NM_Client returns None with zero writes
    // and without requiring the actor spawning service.
    let Some(wi) = resolve_world_info(c.vm, me, WHAT)? else {
        return Ok(Value::Object(None));
    };
    resident(c.vm, wi)?;
    if net_mode_matches(c.vm, wi, "NM_Client", WHAT)? {
        return Ok(Value::Object(None));
    }

    // Creation path only (live world with NetMode != NM_Client): require Actors service & level WorldInfo.
    let Some(actors_svc) = c.vm.service::<ow_world::actors::Actors>() else {
        return Err(NotYet::layer_absent(
            "WillowGlobals.GetVehicleLifetimeManager: lazy VehicleLifetimeManager spawn",
            "ow-world (Actors service)",
            RECORD,
        )
        .into());
    };
    let actors_has_wi = actors_svc
        .try_borrow()
        .map_err(|_| VmError::ServiceBorrowed("Actors"))?
        .world_info()
        .is_some();
    if !actors_has_wi {
        return Err(NotYet::layer_absent(
            "WillowGlobals.GetVehicleLifetimeManager: Spawn in a level without its WorldInfo actor",
            "the map load (Actors::place_world_info)",
            RECORD,
        )
        .into());
    }

    let (_, loc_sid, _) = read_struct(c.vm, wi, "Location", WHAT)?;
    let (_, rot_sid, _) = read_struct(c.vm, wi, "Rotation", WHAT)?;
    let zero_loc = zero_struct(c.vm, loc_sid, "Location", WHAT)?;
    let zero_rot = zero_struct(c.vm, rot_sid, "Rotation", WHAT)?;
    check_write(c.vm, me, p_vlm, &Value::Object(None), WHAT)?;

    let before = marks(c.vm);
    let vlm_class = match c.vm.space.classes.by_path(VLM_CLASS) {
        Some(id) => id,
        None => match c.vm.find_class_if_present(VLM_CLASS) {
            Ok(Some(id)) => id,
            Ok(None) => {
                return Err(after_counted_writes(
                    c.vm,
                    before,
                    NotYet::not_read(
                        "WillowGlobals.GetVehicleLifetimeManager: WillowGame.VehicleLifetimeManager class is not registered",
                        RECORD,
                    )
                    .into(),
                ));
            }
            Err(e) => return Err(after_counted_writes(c.vm, before, e)),
        },
    };
    let Some(actor_class) = c.vm.space.classes.by_path("Engine.Actor") else {
        return Err(after_counted_writes(
            c.vm,
            before,
            NotYet::not_read("WillowGlobals.GetVehicleLifetimeManager: Engine.Actor class is not registered", RECORD).into(),
        ));
    };
    if !c.vm.space.classes.is_child_of(vlm_class, actor_class) {
        return Err(after_counted_writes(
            c.vm,
            before,
            bad(WHAT, format!("{VLM_CLASS} is not an Engine.Actor subclass")),
        ));
    }
    let (_, vlm_prop_decl) = prop_decl(c.vm, me, "TheVehicleLifetimeManager", WHAT)?;
    let PropKind::Object { class: vlm_field_cls } = vlm_prop_decl.kind else {
        return Err(bad(WHAT, "TheVehicleLifetimeManager is not declared as a scalar object"));
    };
    if vlm_prop_decl.array_dim != 1 {
        return Err(bad(WHAT, "TheVehicleLifetimeManager is not declared as a scalar object"));
    }
    if !c.vm.space.classes.is_child_of(vlm_class, vlm_field_cls) {
        return Err(after_counted_writes(
            c.vm,
            before,
            bad(
                WHAT,
                format!("{VLM_CLASS} does not fit TheVehicleLifetimeManager's declared object class"),
            ),
        ));
    }
    // Verify required scalar bool declarations on the manager class before spawning.
    for field in ["Initialized", "bNetDirty"] {
        let Some(p) = c.vm.space.prop(vlm_class, field) else {
            return Err(after_counted_writes(
                c.vm,
                before,
                bad(WHAT, format!("{VLM_CLASS} declares no {field}")),
            ));
        };
        let Some(d) = c.vm.space.classes.decl(p) else {
            return Err(after_counted_writes(
                c.vm,
                before,
                bad(WHAT, format!("{field} has no declaration")),
            ));
        };
        if !matches!(d.kind, PropKind::Bool) || d.array_dim != 1 {
            return Err(after_counted_writes(
                c.vm,
                before,
                bad(WHAT, format!("{VLM_CLASS}.{field} is not declared as a scalar bool")),
            ));
        }
    }

    let guard_svc = vlm_guard(c.vm)?;
    {
        let mut guard = guard_svc
            .try_borrow_mut()
            .map_err(|_| VmError::ServiceBorrowed("VehicleLifetimeManagerGuard"))?;
        guard.in_progress.insert(me);
    }

    let req = ow_world::actors::SpawnRequest::new(Some(vlm_class))
        .with_location(zero_loc)
        .with_rotation(zero_rot);
    let mut published: Option<ObjRef> = None;
    let spawn_and_finish = (|| -> Result<Option<ObjRef>, VmError> {
        let spawned = match ow_world::actors::spawn_tracking_inserted(c.vm, wi, &req) {
            Ok(ow_world::actors::SpawnTracked::Live(actor)) => {
                published = Some(actor);
                actor
            }
            Ok(
                ow_world::actors::SpawnTracked::NotInserted
                | ow_world::actors::SpawnTracked::DestroyedDuringBeginPlay(_),
            ) => return Ok(None),
            Err((inserted, e)) => {
                published = inserted;
                return Err(e);
            }
        };
        let (p_init, _) = read_bool(c.vm, spawned, "Initialized", WHAT)?;
        let (p_dirty, _) = read_bool(c.vm, spawned, "bNetDirty", WHAT)?;
        check_write(c.vm, spawned, p_init, &Value::Bool(true), WHAT)?;
        check_write(c.vm, spawned, p_dirty, &Value::Bool(true), WHAT)?;
        check_write(c.vm, me, p_vlm, &Value::Object(Some(spawned)), WHAT)?;
        c.vm.space.write(spawned, PropAddr::scalar(p_init), Value::Bool(true))?;
        c.vm.space.write(spawned, PropAddr::scalar(p_dirty), Value::Bool(true))?;
        c.vm.space
            .write(me, PropAddr::scalar(p_vlm), Value::Object(Some(spawned)))?;
        Ok(Some(spawned))
    })();

    // Latch failure against `me` ONLY if the exact `ObjRef` published by THIS spawn is still in `Actors` and not
    // destroyed (`ow_world::actors::is_destroyed`, matching `spawn`'s own `destroyed` + `bDeleteMe` check; Sol r4).
    let published_still_live = match published {
        Some(actor) => {
            let in_actors = c
                .vm
                .service::<ow_world::actors::Actors>()
                .and_then(|s| s.try_borrow().ok().map(|a| a.list().contains(&actor)))
                .unwrap_or(false);
            if in_actors {
                ow_world::actors::is_destroyed(&c.vm.space, actor).map(|destroyed| !destroyed)
            } else {
                Ok(false)
            }
        }
        None => Ok(false),
    };

    match spawn_and_finish {
        Ok(maybe_spawned) => {
            let mut guard = guard_svc
                .try_borrow_mut()
                .map_err(|_| VmError::ServiceBorrowed("VehicleLifetimeManagerGuard"))?;
            guard.in_progress.remove(&me);
            Ok(Value::Object(maybe_spawned))
        }
        Err(e) => {
            let still_live = match published_still_live {
                Ok(live) => live,
                Err(check_err) => {
                    let mut guard = guard_svc
                        .try_borrow_mut()
                        .map_err(|_| VmError::ServiceBorrowed("VehicleLifetimeManagerGuard"))?;
                    guard.in_progress.remove(&me);
                    return Err(after_counted_writes(c.vm, before, check_err));
                }
            };
            let marked = if still_live {
                after_partial_writes(e)
            } else {
                after_counted_writes(c.vm, before, e)
            };
            let mut guard = guard_svc
                .try_borrow_mut()
                .map_err(|_| VmError::ServiceBorrowed("VehicleLifetimeManagerGuard"))?;
            guard.in_progress.remove(&me);
            if still_live {
                guard.failed.insert(me, marked.clone());
            }
            Err(marked)
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// §2.9 WillowGame.VehicleLifetimeManager.NotifySetCinematicMode(bool bInCinematicMode)
// ---------------------------------------------------------------------------------------------------------------

fn notify_set_cinematic_mode(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "VehicleLifetimeManager.NotifySetCinematicMode";
    let me = this(c, WHAT)?;
    resident(c.vm, me)?;
    let in_cinematic = req_bool_arg(c, 0, WHAT)?;
    let (_, vehicles) = read_obj_array(c.vm, me, "AllVehicles", WHAT)?;

    let mut plans = Vec::new();
    for veh in vehicles.into_iter().flatten() {
        plans.push(preflight_set_hidden(c.vm, veh, in_cinematic, WHAT)?);
    }
    let before = marks(c.vm);
    let commit = (|| -> Result<(), VmError> {
        for plan in plans {
            commit_set_hidden(c.vm, plan)?;
        }
        Ok(())
    })();
    commit.map_err(|e| after_counted_writes(c.vm, before, e))?;
    Ok(Value::None)
}

// ---------------------------------------------------------------------------------------------------------------
// §2.10 Engine.WorldInfo.GetStreamingPersistentMapName()
// ---------------------------------------------------------------------------------------------------------------

fn outermost_name(vm: &Vm, start: ObjRef, allow_bare_runtime_self: bool, what: &str) -> Result<String, VmError> {
    let mut cursor = start;
    let mut visited = Vec::with_capacity(8);
    let mut reached_root = false;
    for _ in 0..64 {
        if visited.contains(&cursor) {
            return Err(bad(what, "outer chain contains a cycle"));
        }
        visited.push(cursor);
        resident(vm, cursor)?;
        let obj = vm.space.heap.get(cursor)?;
        match obj.outer {
            Some(outer) => cursor = outer,
            None => {
                reached_root = true;
                break;
            }
        }
    }
    if !reached_root {
        if visited.contains(&cursor) {
            return Err(bad(what, "outer chain contains a cycle"));
        }
        return Err(NotYet::not_read(format!("{what}: outer chain depth exceeded 64 hops"), RECORD).into());
    }
    let root = vm.space.heap.get(cursor)?;
    match root.origin {
        Origin::Export { package, index } | Origin::Resource { package, index } => {
            let pkg = vm.defs.packages().get(package);
            if let Ok(full) = ow_defs::identity::full_path(pkg, index)
                && let Some(first) = full.split(['.', ':']).next()
                && !first.is_empty()
            {
                return Ok(first.to_string());
            }
            if !pkg.name.is_empty() {
                return Ok(pkg.name.clone());
            }
            let text = vm.space.names.text(root.name);
            if !text.is_empty() && !text.eq_ignore_ascii_case("None") {
                return Ok(text.into_owned());
            }
            Err(NotYet::layer_absent(
                "WorldInfo.GetStreamingPersistentMapName: persistent map package",
                "the map load (WorldInfo persistent map package)",
                RECORD,
            )
            .into())
        }
        Origin::Default { class } => {
            let Some(layout) = vm.space.classes.get_layout(class) else {
                return Err(bad(what, "default object class has no layout"));
            };
            let pkg = layout.path().as_str().split('.').next().unwrap_or("");
            if !pkg.is_empty() {
                Ok(pkg.to_string())
            } else {
                Err(bad(what, "default object class has no package"))
            }
        }
        Origin::Runtime => {
            let is_package = vm
                .space
                .classes
                .get_layout(root.class)
                .is_some_and(|l| l.path().as_str().eq_ignore_ascii_case("Core.Package"));
            if cursor != start || allow_bare_runtime_self || is_package {
                let text = vm.space.names.text(root.name);
                if !text.is_empty() && !text.eq_ignore_ascii_case("None") {
                    return Ok(text.into_owned());
                }
            }
            Err(NotYet::layer_absent(
                "WorldInfo.GetStreamingPersistentMapName: persistent map package",
                "the map load (WorldInfo persistent map package)",
                RECORD,
            )
            .into())
        }
        _ => Err(NotYet::layer_absent(
            "WorldInfo.GetStreamingPersistentMapName: persistent map package",
            "the map load (WorldInfo persistent map package)",
            RECORD,
        )
        .into()),
    }
}

fn get_streaming_persistent_map_name(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WorldInfo.GetStreamingPersistentMapName";
    let me = this(c, WHAT)?;
    resident(c.vm, me)?;
    let (_, committed) = read_obj(c.vm, me, "CommittedPersistentLevel", WHAT)?;
    let (_, streaming_levels) = read_obj_array(c.vm, me, "StreamingLevels", WHAT)?;

    let resolved = if let Some(level) = committed {
        outermost_name(c.vm, level, true, WHAT)?
    } else {
        let mut found_persistent = None;
        for entry in streaming_levels.into_iter().flatten() {
            resident(c.vm, entry)?;
            if is_a(c.vm, entry, "Engine.LevelStreamingPersistent")? {
                let (_, loaded) = read_obj(c.vm, entry, "LoadedLevel", WHAT)?;
                let Some(lvl) = loaded else {
                    return Err(NotYet::not_read(
                        "WorldInfo.GetStreamingPersistentMapName: LevelStreamingPersistent.LoadedLevel is None",
                        RECORD,
                    )
                    .into());
                };
                found_persistent = Some(outermost_name(c.vm, lvl, true, WHAT)?);
                break;
            }
        }
        match found_persistent {
            Some(name) => name,
            None => outermost_name(c.vm, me, false, WHAT)?,
        }
    };

    let name_id = c.vm.space.names.intern(&resolved);
    Ok(Value::Name(name_id))
}

// ---------------------------------------------------------------------------------------------------------------
// §3.2 Engine.SkeletalMeshComponent.GetBoneLocation(name BoneName, optional int Space)
// ---------------------------------------------------------------------------------------------------------------

fn get_bone_location(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "SkeletalMeshComponent.GetBoneLocation";
    let me = this(c, WHAT)?;
    resident(c.vm, me)?;
    if !c.has(0) {
        return Err(bad(WHAT, "missing BoneName argument"));
    }
    let bone_name = match c.arg(0)? {
        Value::Name(n) => *n,
        other => return Err(bad(WHAT, format!("BoneName holds {}, not a name", other.kind_name()))),
    };
    if c.has(1) {
        match c.arg(1)? {
            Value::Int(_) | Value::None => {}
            other => return Err(bad(WHAT, format!("Space holds {}, not an int", other.kind_name()))),
        }
    }

    let vector_sid = return_struct_id(c, "Core.Object.Vector", WHAT)?;
    let zero_vec = zero_struct(c.vm, vector_sid, "return Vector", WHAT)?;
    let (_, skel_mesh) = read_obj(c.vm, me, "SkeletalMesh", WHAT)?;
    let (_, space_bases) = read_any_array(c.vm, me, "SpaceBases", WHAT)?;

    let bone_is_none = name_text(c.vm, bone_name, WHAT)?.eq_ignore_ascii_case("None");
    let Some(_mesh) = skel_mesh.filter(|_| !bone_is_none) else {
        return Ok(zero_vec);
    };
    // #884 §3.2: do NOT require SkeletalMesh residency solely to refuse or return the headless stand-in.
    // Inspect ParentAnimComponent and SpaceBases:
    let parent_populated = if let Some(parent) = read_opt_obj(c.vm, me, "ParentAnimComponent", WHAT)? {
        resident(c.vm, parent)?;
        let (_, parent_bases) = read_any_array(c.vm, parent, "SpaceBases", WHAT)?;
        !parent_bases.is_empty()
    } else {
        false
    };

    if !space_bases.is_empty() || parent_populated {
        return Err(NotYet::layer_absent(
            "SkeletalMeshComponent.GetBoneLocation: populated bone-pose lookup and LocalToWorld transform",
            "skeletal bone-pose lookup and LocalToWorld transform evaluation",
            RECORD,
        )
        .into());
    }

    if headless_presentation(c.vm) {
        c.vm.log.push(GET_BONE_LOCATION_HEADLESS_LINE.to_string());
        return Ok(zero_vec);
    }
    Err(NotYet::layer_absent(
        "SkeletalMeshComponent.GetBoneLocation: unpopulated SpaceBases",
        "skeletal animation / bone pose evaluation",
        RECORD,
    )
    .into())
}

// ---------------------------------------------------------------------------------------------------------------
// §3.3 Engine.PrimitiveComponent.SetRBCollidesWithChannel(ERBCollisionChannel Channel, bool bNewCollides)
// ---------------------------------------------------------------------------------------------------------------

fn rb_channel_field_name(c: &NativeCall<'_>, channel: u8, what: &str) -> Result<String, VmError> {
    if let Some(func) = c.vm.function(c.function)
        && let Some(param) = func.params.first()
        && let PropKind::Byte { enum_: Some(eid) } = param.kind
        && let Some(layout) = c.vm.space.classes.enum_layout(eid)
    {
        let Some(&name_id) = layout.values().get(usize::from(channel)) else {
            return Err(bad(what, format!("Channel {channel} is outside ERBCollisionChannel")));
        };
        let raw = c.vm.space.names.text(name_id);
        let stripped = raw
            .strip_prefix("RBCC_")
            .or_else(|| raw.strip_prefix("rbcc_"))
            .unwrap_or(&raw);
        if stripped.eq_ignore_ascii_case("MAX") {
            return Err(bad(what, format!("Channel {channel} ({raw}) is out of range")));
        }
        return Ok(stripped.to_string());
    }
    RB_COLLISION_CHANNEL_FIELDS
        .get(usize::from(channel))
        .map(|s| (*s).to_string())
        .ok_or_else(|| bad(what, format!("Channel {channel} is out of range")))
}

fn set_rb_collides_with_channel(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "PrimitiveComponent.SetRBCollidesWithChannel";
    let me = this(c, WHAT)?;
    resident(c.vm, me)?;
    if !c.has(0) {
        return Err(bad(WHAT, "missing Channel argument"));
    }
    let channel = match c.arg(0)? {
        Value::Byte(b) => *b,
        other => return Err(bad(WHAT, format!("Channel holds {}, not a byte", other.kind_name()))),
    };
    let new_collides = req_bool_arg(c, 1, WHAT)?;

    let (p_channels, channels_sid, channels_val) = read_struct(c.vm, me, "RBCollideWithChannels", WHAT)?;
    let field_name_str = rb_channel_field_name(c, channel, WHAT)?;

    let layout = c
        .vm
        .space
        .classes
        .struct_layout(channels_sid)
        .ok_or_else(|| bad(WHAT, "RBCollisionChannelContainer struct has no layout"))?;
    let field_name_id = c
        .vm
        .space
        .names
        .find(&field_name_str)
        .ok_or_else(|| bad(WHAT, format!("RBCollisionChannelContainer declares no {field_name_str}")))?;
    let (field_idx, field_decl) = layout
        .field(field_name_id)
        .ok_or_else(|| bad(WHAT, format!("RBCollisionChannelContainer declares no {field_name_str}")))?;
    if !matches!(field_decl.kind, PropKind::Bool) || field_decl.array_dim != 1 {
        return Err(bad(
            WHAT,
            format!("RBCollisionChannelContainer.{field_name_str} is not declared as a scalar bool"),
        ));
    }

    let Value::Struct(existing) = channels_val else {
        return Err(bad(WHAT, "RBCollideWithChannels does not hold a struct"));
    };
    if existing.ty != channels_sid {
        return Err(bad(WHAT, "RBCollideWithChannels struct type does not match declaration"));
    }
    let mut fields = existing.fields.clone();
    let Some(slot) = fields.get_mut(field_idx as usize) else {
        return Err(bad(WHAT, format!("RBCollisionChannelContainer missing slot for {field_name_str}")));
    };
    *slot = Value::Bool(new_collides);
    let updated = Value::structure(existing.ty, fields);

    check_write(c.vm, me, p_channels, &updated, WHAT)?;

    let body_field = if is_a(c.vm, me, "Engine.SkeletalMeshComponent")? {
        "PhysicsAssetInstance"
    } else {
        "BodyInstance"
    };
    if read_opt_obj(c.vm, me, body_field, WHAT)?.is_some() {
        return Err(NotYet::layer_absent(
            "PrimitiveComponent.SetRBCollidesWithChannel: rigid-body physics filter sync",
            "a physics layer (rigid bodies)",
            RECORD,
        )
        .into());
    }

    c.vm.space.write(me, PropAddr::scalar(p_channels), updated)?;
    Ok(Value::None)
}

// ---------------------------------------------------------------------------------------------------------------
// §4.1 Engine.MaterialInterface.GetMaterial()
// ---------------------------------------------------------------------------------------------------------------

fn resolve_default_material(vm: &Vm, what: &str) -> Result<Value, VmError> {
    let Some(engine_svc) = vm.service::<ow_world::world::online::EngineObject>() else {
        return Err(NotYet::not_read(
            "MaterialInterface.GetMaterial: Engine.DefaultMaterial (no EngineObject registered)",
            RECORD,
        )
        .into());
    };
    let engine = engine_svc
        .try_borrow()
        .map_err(|_| VmError::ServiceBorrowed("EngineObject"))?
        .0;
    resident(vm, engine)?;
    let (p_default_mat, default_mat) = read_obj(vm, engine, "DefaultMaterial", what)?;
    check_not_skipped(vm, engine, p_default_mat, "DefaultMaterial", what)?;
    if let Some(dm) = default_mat {
        resident(vm, dm)?;
    }
    Ok(Value::Object(default_mat))
}

fn material_interface_get_material(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "MaterialInterface.GetMaterial";
    let me = this(c, WHAT)?;
    let mut cur = me;
    let mut visited = Vec::with_capacity(8);

    loop {
        resident(c.vm, cur)?;
        if is_a(c.vm, cur, "Engine.Material")? {
            return Ok(Value::Object(Some(cur)));
        }
        if is_a(c.vm, cur, "Engine.MaterialInstance")? {
            if visited.contains(&cur) || visited.len() >= 256 {
                return resolve_default_material(c.vm, WHAT);
            }
            visited.push(cur);
            let (p_parent, parent) = read_obj(c.vm, cur, "Parent", WHAT)?;
            check_not_skipped(c.vm, cur, p_parent, "Parent", WHAT)?;
            match parent {
                Some(next) => cur = next,
                None => return resolve_default_material(c.vm, WHAT),
            }
        } else {
            return Err(NotYet::not_read(
                format!("MaterialInterface.GetMaterial: unread virtual on {}", path_of(c.vm, cur)),
                RECORD,
            )
            .into());
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// §4.2 Engine.ParticleSystemComponent.DeactivateSystem()
// ---------------------------------------------------------------------------------------------------------------

/// Walks `start` and its `outer` chain (cycle- & depth-guarded) to detect CDOs and subobject templates inside a CDO.
/// Because `ow-package` skips export `ObjectFlags` (`RF_ArchetypeObject`), any cooked `Origin::Export` /
/// `Origin::Resource` receiver (or non-`Core.Package`/non-`Engine.Level` cooked outer) outside a CDO outer chain cannot
/// be proven non-template and refuses write-free with `NotRead` rather than mutating a possible shared archetype.
fn is_template_object(vm: &Vm, start: ObjRef, what: &str) -> Result<bool, VmError> {
    let mut cursor = Some(start);
    let mut visited = Vec::with_capacity(8);
    let mut ambiguous_cooked: Option<ObjRef> = None;
    while let Some(cur) = cursor {
        if visited.contains(&cur) {
            return Err(bad(what, "outer chain contains a cycle"));
        }
        if visited.len() >= 64 {
            return Err(NotYet::not_read(format!("{what}: outer chain depth exceeded 64 hops"), RECORD).into());
        }
        visited.push(cur);
        resident(vm, cur)?;
        let obj = vm.space.heap.get(cur)?;
        let name = name_text(vm, obj.name, what)?;
        if matches!(obj.origin, Origin::Default { .. }) || name.starts_with("Default__") {
            return Ok(true);
        }
        if matches!(obj.origin, Origin::Export { .. } | Origin::Resource { .. })
            && (cur == start || (!is_a(vm, cur, "Core.Package")? && !is_a(vm, cur, "Engine.Level")?))
        {
            ambiguous_cooked.get_or_insert(cur);
        }
        cursor = obj.outer;
    }
    if let Some(cooked_obj) = ambiguous_cooked {
        return Err(NotYet::not_read(
            format!(
                "{what}: cannot prove cooked export/resource {} is not a shared archetype \
                 (export ObjectFlags / RF_ArchetypeObject are not decoded)",
                path_of(vm, cooked_obj)
            ),
            RECORD,
        )
        .into());
    }
    Ok(false)
}

fn psc_deactivate_system(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "ParticleSystemComponent.DeactivateSystem";
    let me = this(c, WHAT)?;
    resident(c.vm, me)?;

    let (p_suppress, _) = read_bool(c.vm, me, "bSuppressSpawning", WHAT)?;
    let (p_deactivated, _) = read_bool(c.vm, me, "bWasDeactivated", WHAT)?;
    let (p_kill_idle, _) = read_bool(c.vm, me, "bCheckForKillWhileIdle", WHAT)?;
    let (p_last_render, _) = read_float(c.vm, me, "LastRenderTime", WHAT)?;
    let _ = read_any_array(c.vm, me, "EmitterInstances", WHAT)?;

    if is_template_object(c.vm, me, WHAT)? {
        return Ok(Value::None);
    }

    let wi = require_world_info(c.vm, me, WHAT)?;
    let (_, time_seconds) = read_finite_float(c.vm, wi, "TimeSeconds", WHAT)?;

    check_write(c.vm, me, p_suppress, &Value::Bool(true), WHAT)?;
    check_write(c.vm, me, p_deactivated, &Value::Bool(true), WHAT)?;
    check_write(c.vm, me, p_kill_idle, &Value::Bool(false), WHAT)?;
    check_write(c.vm, me, p_last_render, &Value::Float(time_seconds), WHAT)?;

    if !headless_presentation(c.vm) {
        return Err(NotYet::not_ported(
            "ParticleSystemComponent.DeactivateSystem: particle emitter teardown and audio stop",
            RECORD,
        )
        .into());
    }

    c.vm.log.push(DEACTIVATE_SYSTEM_HEADLESS_LINE.to_string());
    c.vm.space.write(me, PropAddr::scalar(p_suppress), Value::Bool(true))?;
    c.vm.space
        .write(me, PropAddr::scalar(p_deactivated), Value::Bool(true))?;
    c.vm.space
        .write(me, PropAddr::scalar(p_kill_idle), Value::Bool(false))?;
    c.vm.space
        .write(me, PropAddr::scalar(p_last_render), Value::Float(time_seconds))?;
    Ok(Value::None)
}

// ---------------------------------------------------------------------------------------------------------------
// §4.3 Engine.Emitter.SetTemplate(ParticleSystem NewTemplate, optional bool bDestroyOnFinish)
// ---------------------------------------------------------------------------------------------------------------

fn emitter_set_template(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "Emitter.SetTemplate";
    const TG_POST_UPDATE_WORK_DEFAULT: u8 = 3;
    let me = this(c, WHAT)?;
    resident(c.vm, me)?;
    let new_template = req_obj_arg(c, 0, WHAT)?;
    let destroy_on_finish = opt_bool_arg(c, 1, false, WHAT)?;

    let (_, psc) = read_obj(c.vm, me, "ParticleSystemComponent", WHAT)?;
    let (_, post_update_tg) = read_bool(c.vm, me, "bPostUpdateTickGroup", WHAT)?;
    let (p_destroy, _) = read_bool(c.vm, me, "bDestroyOnSystemFinish", WHAT)?;
    check_write(c.vm, me, p_destroy, &Value::Bool(destroy_on_finish), WHAT)?;

    let Some(psc_ref) = psc else {
        c.vm.space
            .write(me, PropAddr::scalar(p_destroy), Value::Bool(destroy_on_finish))?;
        return Ok(Value::None);
    };

    resident(c.vm, psc_ref)?;
    let (p_template, _) = read_obj(c.vm, psc_ref, "Template", WHAT)?;
    check_write(c.vm, psc_ref, p_template, &Value::Object(new_template), WHAT)?;

    // #884 §4.3: when bPostUpdateTickGroup is true, preflight ParticleSystemComponent.TickGroup = TG_PostUpdateWork
    // before committing any write.
    let tg_write = if post_update_tg {
        let (p_tg, tg_decl, _) = read_byte(c.vm, psc_ref, "TickGroup", WHAT)?;
        let tg_val = match tg_decl.kind {
            PropKind::Byte { enum_: Some(eid) } => {
                let layout = c
                    .vm
                    .space
                    .classes
                    .enum_layout(eid)
                    .ok_or_else(|| bad(WHAT, "TickGroup enum has no layout"))?;
                layout
                    .values()
                    .iter()
                    .position(|n| c.vm.space.names.text(*n).eq_ignore_ascii_case("TG_PostUpdateWork"))
                    .and_then(|i| u8::try_from(i).ok())
                    .ok_or_else(|| bad(WHAT, "TickGroup enum declares no TG_PostUpdateWork"))?
            }
            _ => TG_POST_UPDATE_WORK_DEFAULT,
        };
        check_write(c.vm, psc_ref, p_tg, &Value::Byte(tg_val), WHAT)?;
        Some((p_tg, tg_val))
    } else {
        None
    };

    if !headless_presentation(c.vm) {
        return Err(NotYet::not_ported(
            "Emitter.SetTemplate: ParticleSystemComponent.SetTemplate and reattach context",
            RECORD,
        )
        .into());
    }

    c.vm.log.push(EMITTER_SET_TEMPLATE_HEADLESS_LINE.to_string());
    c.vm.space
        .write(psc_ref, PropAddr::scalar(p_template), Value::Object(new_template))?;
    if let Some((p_tg, tg_val)) = tg_write {
        c.vm.space.write(psc_ref, PropAddr::scalar(p_tg), Value::Byte(tg_val))?;
    }
    c.vm.space
        .write(me, PropAddr::scalar(p_destroy), Value::Bool(destroy_on_finish))?;
    Ok(Value::None)
}

// ---------------------------------------------------------------------------------------------------------------
// §4.4 Engine.EmitterPool.SpawnEmitter(...)
// ---------------------------------------------------------------------------------------------------------------

fn emitter_pool_spawn_emitter(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "EmitterPool.SpawnEmitter";
    let me = this(c, WHAT)?;
    resident(c.vm, me)?;

    let template = req_obj_arg(c, 0, WHAT)?;
    if !c.has(1) {
        return Err(bad(WHAT, "missing SpawnLocation argument"));
    }
    validate_vector_arg(c, 1, c.arg(1)?, WHAT)?;
    if c.has(2) && !matches!(c.arg(2)?, Value::None) {
        validate_rotator_arg(c, 2, c.arg(2)?, WHAT)?;
    }
    for (idx, label) in [(3, "AttachToActor"), (4, "InInstigator")] {
        if c.has(idx) && !matches!(c.arg(idx)?, Value::None | Value::Object(_)) {
            return Err(bad(WHAT, format!("{label} holds {}, not an object", c.arg(idx)?.kind_name())));
        }
    }
    if c.has(5) && !matches!(c.arg(5)?, Value::None | Value::Int(_)) {
        return Err(bad(
            WHAT,
            format!("MaxDLEPooledReuses holds {}, not an int", c.arg(5)?.kind_name()),
        ));
    }
    let _ = opt_bool_arg(c, 6, false, WHAT)?;
    let _ = opt_bool_arg(c, 7, true, WHAT)?;

    if template.is_none() {
        return Ok(Value::Object(None));
    }
    if !headless_presentation(c.vm) {
        return Err(NotYet::not_ported(
            "EmitterPool.SpawnEmitter: pooled particle component activation",
            RECORD,
        )
        .into());
    }
    c.vm.log.push(SPAWN_EMITTER_HEADLESS_LINE.to_string());
    Ok(Value::Object(None))
}

// ---------------------------------------------------------------------------------------------------------------
// §4.5 Engine.WorldSoundManager.StaticPlayWorldAkEvent(...)
// ---------------------------------------------------------------------------------------------------------------

fn static_play_world_ak_event(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WorldSoundManager.StaticPlayWorldAkEvent";
    let sound_cue = req_obj_arg(c, 0, WHAT)?;
    if !c.has(1) {
        return Err(bad(WHAT, "missing SoundLocation argument"));
    }
    validate_vector_arg(c, 1, c.arg(1)?, WHAT)?;
    let _ = opt_bool_arg(c, 2, false, WHAT)?;
    let _ = opt_bool_arg(c, 3, false, WHAT)?;
    let _ = opt_bool_arg(c, 4, false, WHAT)?;
    if c.has(5) && !matches!(c.arg(5)?, Value::None | Value::Object(_)) {
        return Err(bad(WHAT, format!("InSwitch holds {}, not an object", c.arg(5)?.kind_name())));
    }

    let info_sid = return_struct_id(c, "Engine.AkEvent.AkPlayingInfo", WHAT)?;
    let zeroed = zero_struct(c.vm, info_sid, "AkPlayingInfo", WHAT)?;

    if sound_cue.is_none() {
        return Ok(zeroed);
    }
    if !headless_presentation(c.vm) {
        return Err(NotYet::not_ported(
            "WorldSoundManager.StaticPlayWorldAkEvent: Wwise audio playback",
            RECORD,
        )
        .into());
    }
    c.vm.log.push(PLAY_WORLD_AK_EVENT_HEADLESS_LINE.to_string());
    Ok(zeroed)
}

// ---------------------------------------------------------------------------------------------------------------
// §4.6 WillowGame.WillowEffectCoordinator.PushEffect / PopEffect
// ---------------------------------------------------------------------------------------------------------------

/// Load-free check of whether `target` is a coordinator target-proxy object/interface implementer (`#884` §4.6).
/// Evaluated on any non-`None` `Target` BEFORE `TheDefinition == None`, without requiring residency on `target`.
/// For package-backed targets (`CodeIndex` class or ancestor, or cooked `Export`/`Resource` origin), requires a
/// **proven negative** (target class and `ICoordinatedEffectTargetProxy` indexed with decoded bodies, every interface
/// entry resolved, and zero entries resolved to missing targets) before returning `Ok(false)`; otherwise refuses
/// write-free with `NotRead`.
fn is_coordinator_target_proxy(vm: &Vm, target: ObjRef, what: &str) -> Result<bool, VmError> {
    if is_a(vm, target, "WillowGame.StatusEffectProxyActor")?
        || is_a(vm, target, "WillowGame.InteractionProxy")?
        || is_a(vm, target, COORDINATOR_TARGET_PROXY_INTERFACE)?
    {
        return Ok(true);
    }
    let obj = vm.space.heap.get(target)?;
    let class = obj.class;
    let code = vm.defs.code();

    let mut chain_in_code = false;
    let mut cursor = Some(class);
    let mut steps = 0usize;
    while let Some(c) = cursor {
        if code.key_of(c).is_some() {
            chain_in_code = true;
            break;
        }
        steps += 1;
        if steps > vm.space.classes.len() {
            return Err(bad(what, "class super chain loops"));
        }
        cursor = vm.space.classes.get_layout(c).and_then(|l| l.super_class());
    }
    let package_backed = chain_in_code || matches!(obj.origin, Origin::Export { .. } | Origin::Resource { .. });
    if !package_backed {
        return Ok(false);
    }

    let Some(c_key) = code.key_of(class) else {
        return Err(NotYet::not_read(
            format!(
                "{what}: cannot verify {COORDINATOR_TARGET_PROXY_INTERFACE} on {} (class has no CodeIndex entry)",
                path_of(vm, target)
            ),
            RECORD,
        )
        .into());
    };
    let i_key = vm
        .space
        .classes
        .by_path(COORDINATOR_TARGET_PROXY_INTERFACE)
        .and_then(|id| code.key_of(id))
        .or_else(|| {
            code.classes()
                .find(|(_, info)| info.path.eq_ignore_ascii_case(COORDINATOR_TARGET_PROXY_INTERFACE))
                .map(|(k, _)| k)
        });
    let Some(i_key) = i_key else {
        return Err(NotYet::not_read(
            format!(
                "{what}: cannot verify {COORDINATOR_TARGET_PROXY_INTERFACE} on {} (interface class is not indexed)",
                path_of(vm, target)
            ),
            RECORD,
        )
        .into());
    };
    if !code.class(i_key).body_decoded() || !code.super_chain(c_key).all(|k| code.class(k).body_decoded()) {
        return Err(NotYet::not_read(
            format!(
                "{what}: cannot verify {COORDINATOR_TARGET_PROXY_INTERFACE} on {} without decoded class bodies",
                path_of(vm, target)
            ),
            RECORD,
        )
        .into());
    }
    match code.implements_resolved_chain(c_key, i_key) {
        Ok(true) => Ok(true),
        Ok(false) => {
            if let Some(missing) = code.interface_target_missing(c_key) {
                return Err(NotYet::not_read(
                    format!(
                        "{what}: cannot prove {} does not implement {COORDINATOR_TARGET_PROXY_INTERFACE} \
                         (interface target missing on {})",
                        path_of(vm, target),
                        code.class(missing).path
                    ),
                    RECORD,
                )
                .into());
            }
            if let Some(incomplete) = code.resolved_interface_ancestry_incomplete(c_key) {
                return Err(NotYet::not_read(
                    format!(
                        "{what}: cannot prove {} does not implement {COORDINATOR_TARGET_PROXY_INTERFACE} \
                         (incomplete superclass ancestry on {})",
                        path_of(vm, target),
                        code.class(incomplete).path
                    ),
                    RECORD,
                )
                .into());
            }
            Ok(false)
        }
        Err(unresolved) => Err(NotYet::not_read(
            format!(
                "{what}: cannot resolve interface chain for {} (unresolved {})",
                path_of(vm, target),
                code.class(unresolved).path
            ),
            RECORD,
        )
        .into()),
    }
}

fn effect_coordinator_push(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowEffectCoordinator.PushEffect";
    let me = this(c, WHAT)?;
    resident(c.vm, me)?;
    let _ = read_struct_array(c.vm, me, "Processes", WHAT)?;
    let _ = read_any_array(c.vm, me, "SupportedEffects", WHAT)?;

    let target = req_obj_arg(c, 0, WHAT)?;
    let def = req_obj_arg(c, 1, WHAT)?;
    let _owner = req_obj_arg(c, 2, WHAT)?;
    let starting_percent = opt_float_arg(c, 3, 0.0, WHAT)?;
    if c.has(4) {
        match c.arg(4)? {
            Value::None => {}
            Value::Name(n) => {
                let _ = name_text(c.vm, *n, WHAT)?;
            }
            other => {
                return Err(bad(
                    WHAT,
                    format!("IgnoreInstanceData holds {}, not a name", other.kind_name()),
                ));
            }
        }
    }
    let _ = opt_bool_arg(c, 5, false, WHAT)?;
    if c.has(6) && !matches!(c.arg(6)?, Value::None | Value::Delegate(_)) {
        return Err(bad(
            WHAT,
            format!("EffectCompleteDelegate holds {}, not a delegate", c.arg(6)?.kind_name()),
        ));
    }

    // #884 §4.6: target-proxy check runs on any non-None Target BEFORE checking TheDefinition == None, without
    // requiring residency on Target.
    let Some(target_ref) = target else {
        return Ok(Value::Float(0.0));
    };
    if is_coordinator_target_proxy(c.vm, target_ref, WHAT)? {
        return Err(NotYet::not_read(
            format!(
                "{WHAT}: coordinator target-proxy unwrapping on {} is not read",
                path_of(c.vm, target_ref)
            ),
            RECORD,
        )
        .into());
    }
    let Some(def_ref) = def else {
        return Ok(Value::Float(0.0));
    };

    if !headless_presentation(c.vm) {
        return Err(NotYet::not_ported(
            "WillowEffectCoordinator.PushEffect: coordinated VFX/material/audio stack",
            RECORD,
        )
        .into());
    }

    // Only TheDefinition is read (Target and EffectOwner are reference-only).
    resident(c.vm, def_ref)?;
    let (p_duration, duration) = read_float(c.vm, def_ref, "EffectDuration", WHAT)?;
    check_not_skipped(c.vm, def_ref, p_duration, "EffectDuration", WHAT)?;

    // #884 §4.6 single consistent clamp rule: 0.0 whenever EffectDuration or StartingPercent is non-finite,
    // EffectDuration <= 0.0, or StartingPercent >= 1.0; otherwise EffectDuration * (1.0 - StartingPercent).
    let remaining = if !duration.is_finite() || !starting_percent.is_finite() || duration <= 0.0 || starting_percent >= 1.0 {
        0.0
    } else {
        let r = duration * (1.0 - starting_percent);
        if r.is_finite() { r.max(0.0) } else { 0.0 }
    };
    c.vm.log.push(PUSH_EFFECT_HEADLESS_LINE.to_string());
    Ok(Value::Float(remaining))
}

fn effect_coordinator_pop(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowEffectCoordinator.PopEffect";
    let me = this(c, WHAT)?;
    resident(c.vm, me)?;
    let (p_processes, proc_sid, processes) = read_struct_array(c.vm, me, "Processes", WHAT)?;
    let (_, supported_effects) = read_any_array(c.vm, me, "SupportedEffects", WHAT)?;

    let target = req_obj_arg(c, 0, WHAT)?;
    let def = req_obj_arg(c, 1, WHAT)?;
    let owner = req_obj_arg(c, 2, WHAT)?;
    let _include_chained = opt_bool_arg(c, 3, true, WHAT)?;

    // #884 §4.6: target-proxy check runs on any non-None Target BEFORE checking TheDefinition == None, without
    // requiring residency on Target.
    let Some(target_ref) = target else {
        return Ok(Value::Bool(false));
    };
    if is_coordinator_target_proxy(c.vm, target_ref, WHAT)? {
        return Err(NotYet::not_read(
            format!(
                "{WHAT}: coordinator target-proxy unwrapping on {} is not read",
                path_of(c.vm, target_ref)
            ),
            RECORD,
        )
        .into());
    }
    let Some(def_ref) = def else {
        return Ok(Value::Bool(false));
    };

    let layout = c
        .vm
        .space
        .classes
        .struct_layout(proc_sid)
        .ok_or_else(|| bad(WHAT, "CoordinatedEffectProcess struct has no layout"))?
        .clone();
    let target_name = c
        .vm
        .space
        .names
        .find("Target")
        .ok_or_else(|| bad(WHAT, "CoordinatedEffectProcess declares no Target"))?;
    let (target_idx, target_decl) = layout
        .field(target_name)
        .ok_or_else(|| bad(WHAT, "CoordinatedEffectProcess declares no Target"))?;
    if !matches!(target_decl.kind, PropKind::Object { .. }) || target_decl.array_dim != 1 {
        return Err(bad(WHAT, "CoordinatedEffectProcess.Target is not a scalar object"));
    }

    let mut matched_proc_idx = None;
    for (p_idx, entry) in processes.iter().enumerate() {
        let Value::Struct(st) = entry else {
            return Err(bad(WHAT, "Processes contains a non-struct entry"));
        };
        if st.ty != proc_sid {
            return Err(bad(WHAT, "Processes contains a struct of unexpected type"));
        }
        match st.fields.get(target_idx as usize) {
            Some(Value::Object(r)) => {
                if *r == Some(target_ref) {
                    matched_proc_idx = Some(p_idx);
                    break;
                }
            }
            Some(other) => {
                return Err(bad(
                    WHAT,
                    format!("CoordinatedEffectProcess.Target holds {}, not an object", other.kind_name()),
                ));
            }
            None => return Err(bad(WHAT, "CoordinatedEffectProcess missing Target field")),
        }
    }

    let Some(proc_idx) = matched_proc_idx else {
        return Ok(Value::Bool(false));
    };
    if !headless_presentation(c.vm) {
        return Err(NotYet::not_ported(
            "WillowEffectCoordinator.PopEffect: coordinated effect teardown",
            RECORD,
        )
        .into());
    }

    // #884 §4.6: inspect whether tracked per-slot active-effect metadata (`Threads`) is modelled on the process struct.
    // If untracked, refuse write-free with NotRead. If tracked, locate the active slot matching `TheDefinition` (by
    // `EffectDefinition` or by `EffectID` index in `SupportedEffects`) and `EffectOwner`: mark `bPendingDelete = true`,
    // log one `harness input:` line, and return `true` on a match, or return `false` write-free with zero logs on miss.
    let threads_meta = c.vm.space.names.find("Threads").and_then(|n| layout.field(n));
    let Some((threads_idx, threads_decl)) = threads_meta else {
        return Err(NotYet::not_read(
            "WillowEffectCoordinator.PopEffect: per-slot active-effect metadata is not tracked on CoordinatedEffectProcess",
            RECORD,
        )
        .into());
    };
    let PropKind::Array(elem_kind) = &threads_decl.kind else {
        return Err(bad(WHAT, "CoordinatedEffectProcess.Threads is not an array"));
    };
    if threads_decl.array_dim != 1 {
        return Err(bad(WHAT, "CoordinatedEffectProcess.Threads is not a scalar dynamic array"));
    }
    let PropKind::Struct(thread_sid) = **elem_kind else {
        return Err(bad(WHAT, "CoordinatedEffectProcess.Threads is not an array of structs"));
    };
    let thread_layout = c
        .vm
        .space
        .classes
        .struct_layout(thread_sid)
        .ok_or_else(|| bad(WHAT, "CoordinatedEffectThread struct has no layout"))?
        .clone();
    let owner_field = c
        .vm
        .space
        .names
        .find("EffectOwner")
        .and_then(|n| thread_layout.field(n));
    let pending_field = c
        .vm
        .space
        .names
        .find("bPendingDelete")
        .and_then(|n| thread_layout.field(n));
    let def_field = c
        .vm
        .space
        .names
        .find("EffectDefinition")
        .and_then(|n| thread_layout.field(n));
    let id_field = c
        .vm
        .space
        .names
        .find("EffectID")
        .and_then(|n| thread_layout.field(n));
    let (Some((owner_idx, owner_decl)), Some((pending_idx, pending_decl))) = (owner_field, pending_field) else {
        return Err(NotYet::not_read(
            "WillowEffectCoordinator.PopEffect: tracked thread slot lacks EffectOwner or bPendingDelete",
            RECORD,
        )
        .into());
    };
    if !matches!(owner_decl.kind, PropKind::Object { .. }) || owner_decl.array_dim != 1 {
        return Err(bad(WHAT, "CoordinatedEffectThread.EffectOwner is not a scalar object"));
    }
    if !matches!(pending_decl.kind, PropKind::Bool) || pending_decl.array_dim != 1 {
        return Err(bad(WHAT, "CoordinatedEffectThread.bPendingDelete is not a scalar bool"));
    }
    if let Some((_, def_decl)) = def_field
        && (!matches!(def_decl.kind, PropKind::Object { .. }) || def_decl.array_dim != 1)
    {
        return Err(bad(WHAT, "CoordinatedEffectThread.EffectDefinition is not a scalar object"));
    }
    if let Some((_, id_decl)) = id_field
        && (!matches!(id_decl.kind, PropKind::Byte { .. }) || id_decl.array_dim != 1)
    {
        return Err(bad(WHAT, "CoordinatedEffectThread.EffectID is not a scalar byte"));
    }
    if def_field.is_none() && id_field.is_none() {
        return Err(NotYet::not_read(
            "WillowEffectCoordinator.PopEffect: tracked thread slot lacks EffectDefinition and EffectID",
            RECORD,
        )
        .into());
    }

    // Optional SupportedEffects index for `def_ref` (by object reference or object name, when matching by `EffectID`).
    let def_name = c.vm.space.heap.get(def_ref)?.name;
    let supported_idx: Option<u8> = supported_effects.iter().position(|entry| match entry {
        Value::Object(Some(o)) => *o == def_ref,
        Value::Name(n) => def_name == *n,
        _ => false,
    }).and_then(|i| u8::try_from(i).ok());

    let Value::Struct(proc_st) = &processes[proc_idx] else {
        return Err(bad(WHAT, "Processes entry is not a struct"));
    };
    let Some(Value::Array(threads_rc)) = proc_st.fields.get(threads_idx as usize) else {
        return Err(bad(WHAT, "CoordinatedEffectProcess.Threads does not hold an array"));
    };

    let mut matched_thread_idx = None;
    for (t_idx, t_val) in threads_rc.iter().enumerate() {
        let Value::Struct(tst) = t_val else {
            return Err(bad(WHAT, "CoordinatedEffectProcess.Threads contains a non-struct entry"));
        };
        if tst.ty != thread_sid {
            return Err(bad(WHAT, "CoordinatedEffectProcess.Threads contains a struct of unexpected type"));
        }
        let is_pending = match tst.fields.get(pending_idx as usize) {
            Some(Value::Bool(b)) => *b,
            Some(other) => {
                return Err(bad(
                    WHAT,
                    format!("CoordinatedEffectThread.bPendingDelete holds {}, not a bool", other.kind_name()),
                ));
            }
            None => return Err(bad(WHAT, "CoordinatedEffectThread missing bPendingDelete field")),
        };
        if is_pending {
            continue;
        }
        let slot_owner = match tst.fields.get(owner_idx as usize) {
            Some(Value::Object(o)) => *o,
            Some(Value::None) => None,
            Some(other) => {
                return Err(bad(
                    WHAT,
                    format!("CoordinatedEffectThread.EffectOwner holds {}, not an object", other.kind_name()),
                ));
            }
            None => return Err(bad(WHAT, "CoordinatedEffectThread missing EffectOwner field")),
        };
        if slot_owner != owner {
            continue;
        }
        let def_matches = if let Some((d_idx, _)) = def_field {
            match tst.fields.get(d_idx as usize) {
                Some(Value::Object(Some(d))) => *d == def_ref,
                Some(Value::Object(None)) | Some(Value::None) => {
                    if let Some((id_i, _)) = id_field {
                        match tst.fields.get(id_i as usize) {
                            Some(Value::Byte(b)) => supported_idx == Some(*b),
                            Some(other) => {
                                return Err(bad(
                                    WHAT,
                                    format!("CoordinatedEffectThread.EffectID holds {}, not a byte", other.kind_name()),
                                ));
                            }
                            None => return Err(bad(WHAT, "CoordinatedEffectThread missing EffectID field")),
                        }
                    } else {
                        false
                    }
                }
                Some(other) => {
                    return Err(bad(
                        WHAT,
                        format!("CoordinatedEffectThread.EffectDefinition holds {}, not an object", other.kind_name()),
                    ));
                }
                None => return Err(bad(WHAT, "CoordinatedEffectThread missing EffectDefinition field")),
            }
        } else if let Some((id_i, _)) = id_field {
            match tst.fields.get(id_i as usize) {
                Some(Value::Byte(b)) => supported_idx == Some(*b),
                Some(other) => {
                    return Err(bad(
                        WHAT,
                        format!("CoordinatedEffectThread.EffectID holds {}, not a byte", other.kind_name()),
                    ));
                }
                None => return Err(bad(WHAT, "CoordinatedEffectThread missing EffectID field")),
            }
        } else {
            false
        };
        if def_matches {
            matched_thread_idx = Some(t_idx);
            break;
        }
    }

    let Some(t_idx) = matched_thread_idx else {
        return Ok(Value::Bool(false));
    };

    // Build updated Processes array with the matched active slot's bPendingDelete = true, preflight, then commit.
    let mut new_threads: Vec<Value> = threads_rc.iter().cloned().collect();
    let Value::Struct(ref old_t) = new_threads[t_idx] else {
        return Err(bad(WHAT, "Threads slot is not a struct"));
    };
    let mut t_fields = old_t.fields.clone();
    t_fields[pending_idx as usize] = Value::Bool(true);
    new_threads[t_idx] = Value::structure(old_t.ty, t_fields);

    let proc_ty = proc_st.ty;
    let mut new_proc_fields = proc_st.fields.clone();
    new_proc_fields[threads_idx as usize] = Value::array(new_threads);
    let mut new_processes = processes;
    new_processes[proc_idx] = Value::structure(proc_ty, new_proc_fields);
    let updated = Value::array(new_processes);

    check_write(c.vm, me, p_processes, &updated, WHAT)?;
    c.vm.space.write(me, PropAddr::scalar(p_processes), updated)?;
    c.vm.log.push(POP_EFFECT_HEADLESS_LINE.to_string());
    Ok(Value::Bool(true))
}

// ---------------------------------------------------------------------------------------------------------------
// §2 (NATIVE_AI_CLEAR_STATE.md, PR #913) WillowGame.WillowPawn.IsSplitScreen()
// ---------------------------------------------------------------------------------------------------------------

/// Identical to `Engine.Engine.IsSplitScreen()`: ignores `this`, writes nothing, loads nothing, and returns whether
/// more than one local player is active (`local_player_count(vm)? > 1`). UNVERIFIED in game.
fn willow_pawn_is_split_screen(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    Ok(Value::Bool(crate::go_down::local_player_count(c.vm)? > 1))
}

#[cfg(test)]
#[path = "l14_respawn_tail_tests.rs"]
mod tests;
