//! Owner: lane H-INTERACT. The host interaction facade (`HostInteract`) for `ow-host --play` in `ParityMode::Off`:
//! aimed pickup & decoy selection + take/equip (Links 6 and 7), action skill / Phaselock target selection and cast
//! (Link 9), and interactive-object / mission giver hooks (Links 10 to 12).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Decision:
//! `docs/decisions/2026-12/2026-12-07-06-host-interact-pickup-phaselock-mission.md`.
//!
//! **Host stand-in scope (UNVERIFIED in the running game).** None of the host rules or defaults below were confirmed in
//! a live bl-sdk session; every game rule cited comes from existing clean-room records and remains UNVERIFIED in game:
//! - **Aimed pickup & decoy selection (Links 6 and 7):** [`HostPickupHost`] implements
//!   [`ow_inventory::pickup_targeting::Host`] over caller-supplied [`AimPose`] and H4 [`CollisionWorld`], delegating
//!   pickup bounds height to the port's [`ow_world::world::bounding_cylinder::answer`] without loosening any `NotYet`
//!   guard. [`HostInteract::select_aimed_pickup`] applies the same [`ow_inventory::pickup_targeting`] cone, segment
//!   distance, score, and line-check rules directly over a caller-provided pickup slice (read-only and load-free).
//!   Because H4 `CollisionWorld` holds static brushes only (omitting terrain, BSP, and dynamic actor collision), a clear
//!   H4 line check here is a labelled host stand-in, UNVERIFIED in game. [`HostInteract::touch_pickup`],
//!   [`HostInteract::take_pickup`], [`HostInteract::use_aimed_pickup`], and [`HostInteract::equip_weapon_effects`]
//!   invoke the real `WillowPickup.Touch`, `WillowPlayerController.PickupSomething`, and
//!   `ow_inventory::equip::apply_weapon_external_effects` paths.
//! - **Action skill / Phaselock (Link 9):** [`HostInteract::select_phaselock_target`] projects live resident enemy
//!   pawns into view space using [`crate::frame::rotator_axes`], tests H4 `CollisionWorld` line of sight (host
//!   stand-in, UNVERIFIED), and scores candidates with [`ow_skills::phaselock::pick_target`].
//!   [`HostInteract::cast_phaselock`] dispatches `LiftActionSkill.OnActionSkillStarted` or
//!   `WillowPlayerController.ServerStartActionSkill` / `StartActionSkill` after write-free/load-free preflight and
//!   reads back typed [`PhaselockCastState`] (`LiftedPawn`, `CurrentState` enum name, `SkillDuration`, cooldown pool).
//!   [`HostInteract::drain_phaselock_cooldown`] delegates to [`ow_skills::action_skill::drain`].
//! - **Interactive objects & missions (Links 10 to 12):** [`HostInteract::select_usable_interactive`] composes H4
//!   `CollisionWorld::trace` with [`crate::weapon::ray_intersect_shape`] and feeds ordered hits to
//!   [`ow_mission::interactive::choose_usable`]. [`HostInteract::use_interactive_object`] dispatches `UseObject` on an
//!   interactive actor. [`HostInteract::accept_mission`], [`HostInteract::advance_mission_objective`],
//!   [`HostInteract::turn_in_mission`], [`HostInteract::tick_mission`], and [`HostInteract::interact_fire_mission`]
//!   drive [`ow_mission::tracker::MissionSystem`] and [`ow_mission::slice::FireMissionSlice`] cleanly in `Off`.
//! - **Invariants across every VM-facing entry point:**
//!   1. `ParityMode::Reference` invariance: every VM-facing entry point refuses `ParityMode::Reference` write-free
//!      with `NotYet { NotRead }` (no C++ host interaction layer exists in `src/`).
//!   2. Write-free and load-free preflight: receiver liveness, residency, class ancestry, scalar field declarations
//!      (`array_dim == 1`, exact `PropKind`, decode-skip taint check, finite floats), loaded method resolution
//!      (`find_loaded_method`), and `Vm::check_call` run before any heap write, lazy load, or RNG draw.
//!   3. Post-write refusal tagging: any `NotYet` raised after an actual write/draw/load carries the
//!      `"stopped after partial writes: "` prefix via [`ow_world::pools::after_counted_writes`].

use std::fmt;
use std::rc::Rc;

use ow_core::num::{sqrt_f64, tan_f64};
use ow_core::units::Rotator;
use ow_core::{DetSet, NotYet, ParityMode};
use ow_inventory::equip::ExternalOutcome;
use ow_inventory::pickup_targeting::{
    self, Host as PickupTargetingHost, Outcome as PickupTargetingOutcome, View as PickupView, WorldGlobals,
};
use ow_mission::interactive::{
    self, PLAYER_INTERACTION_DISTANCE, UT_PRIMARY, UT_SECONDARY, Usability, UseHit, choose_usable,
};
use ow_mission::slice::{FireMissionSlice, HostEvent};
use ow_mission::tracker::{Effect, MissionError, MissionSystem, Status};
use ow_object::heap::Origin;
use ow_object::ids::{ClassId, FuncId, ObjRef, PropAddr};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_skills::action_skill::{self, Drained};
use ow_skills::phaselock::{self, AutoAim, Candidate as PhaselockAimCandidate};
use ow_vm::api::Vm;
use ow_vm::error::VmError;
use ow_world::pools::{Counters, after_counted_writes};

use crate::frame::{direction_to_rotator, rotator_axes};
use crate::movement::collide::{CollisionWorld, Shape};
use crate::movement::geom::{V3, add, dot, is_finite, normalize, scale, sub};
use crate::play;
use crate::weapon::ray_intersect_shape;

#[cfg(test)]
mod tests;

/// The clean-room records behind lane H-INTERACT.
pub const RECORD: &str = "NATIVE_LINK7_HUD_TARGETING.md; NATIVE_PICKUP.md; NATIVE_ACTION_SKILL.md; \
     NATIVE_PHASELOCK_TARGETING.md; NATIVE_USE_INTERACTION.md; lane H-INTERACT";

/// The prefix applied to any `NotYet` raised after an actual write, load, or RNG draw.
pub const PARTIAL_WRITES_PREFIX: &str = "stopped after partial writes: ";

/// Default pickup targeting range (uu), matching `GD_HUD.HUDDefinition.PickupRange` (`NATIVE_LINK7_HUD_TARGETING.md`
/// section 3, UNVERIFIED in game).
pub const DEFAULT_PICKUP_RANGE: f32 = 400.0;

/// Host stand-in default `HoverWidthPickup` (uu) used only by [`HostInteract::select_aimed_pickup`] when scanning a
/// caller-supplied pickup slice without reading `GlobalsDefinition` (UNVERIFIED in game).
pub const DEFAULT_HOVER_WIDTH_PICKUP: f32 = 300.0;

/// Host stand-in default `ItemHoverProjectionHeight` (uu) used only by [`HostInteract::select_aimed_pickup`] when
/// scanning a caller-supplied pickup slice without reading `GlobalsDefinition` (UNVERIFIED in game).
pub const DEFAULT_HOVER_PROJECTION_HEIGHT: f32 = 50.0;

/// Default player interaction trace distance (uu), from `ow_mission::interactive::PLAYER_INTERACTION_DISTANCE`
/// (`GD_Globals.General.Globals.PlayerInteractionDistance`, UNVERIFIED in game).
pub const DEFAULT_INTERACTION_DISTANCE: f32 = PLAYER_INTERACTION_DISTANCE;

/// Expected enum value name for `LiftActionSkill.CurrentState` immediately after `PhaseLockTarget` captures a target
/// (matching `ow_cli::cmd::slice_gate::PHASELOCK_LIFTED_STATE`, UNVERIFIED in game).
pub const PHASELOCK_LIFTED_STATE: &str = "EPLS_Intro";

/// Class paths checked read-only via the class table (`by_path`).
pub const ACTOR_CLASS: &str = "Engine.Actor";
pub const PAWN_CLASS: &str = "Engine.Pawn";
pub const CONTROLLER_CLASS: &str = "Engine.Controller";
pub const WILLOW_PICKUP_CLASS: &str = "WillowGame.WillowPickup";
pub const WILLOW_WEAPON_CLASS: &str = "WillowGame.WillowWeapon";
pub const ACTION_SKILL_CLASS: &str = "WillowGame.ActionSkill";
pub const LIFT_ACTION_SKILL_CLASS: &str = "WillowGame.LiftActionSkill";
pub const INTERACTIVE_OBJECT_CLASS: &str = "WillowGame.WillowInteractiveObject";

/// Host stand-in default `AutoAim` parameters for [`HostInteract::select_phaselock_target`] (UNVERIFIED in game;
/// callers with cooked `GD_Autoaim.Default` data should supply it via [`HostInteract::with_phaselock_auto_aim`]).
pub fn default_phaselock_auto_aim() -> AutoAim {
    AutoAim::new(5000.0, 0.0, 1.0, 0.25, 0.0)
}

const RAY_SHAPE: Shape = Shape::Cylinder {
    radius: 0.0,
    half_height: 0.0,
};

/// Errors returned by pure host-side configuration and geometry builders (outside VM calls).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InteractError {
    /// Non-finite or out-of-range coordinate, direction, range, or FOV parameter.
    InvalidInput(&'static str),
}

impl fmt::Display for InteractError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            InteractError::InvalidInput(why) => write!(f, "invalid host interaction input: {why}"),
        }
    }
}

impl std::error::Error for InteractError {}

/// Validated player eye position (uu) and camera rotation used by host interaction queries.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AimPose {
    pub eye: V3,
    pub rotation: Rotator,
}

impl AimPose {
    /// Builds an [`AimPose`] from an eye position (uu) and UE3 rotator, rejecting non-finite coordinates.
    pub fn new(eye: V3, rotation: Rotator) -> Result<Self, InteractError> {
        if !is_finite(eye) {
            return Err(InteractError::InvalidInput("eye position must be finite"));
        }
        if !eye.iter().all(|&c| (c as f32).is_finite()) {
            return Err(InteractError::InvalidInput("eye position overflows f32"));
        }
        Ok(Self { eye, rotation })
    }

    /// Builds an [`AimPose`] from an eye position (uu) and a look direction vector (must be finite and non-zero).
    pub fn from_eye_and_direction(eye: V3, direction: V3) -> Result<Self, InteractError> {
        if !is_finite(eye) {
            return Err(InteractError::InvalidInput("eye position must be finite"));
        }
        if !is_finite(direction) {
            return Err(InteractError::InvalidInput("look direction must be finite"));
        }
        let unit = normalize(direction)
            .ok_or(InteractError::InvalidInput("look direction must be non-zero"))?;
        let dir_f32 = [unit[0] as f32, unit[1] as f32, unit[2] as f32];
        if !dir_f32.iter().all(|c| c.is_finite()) {
            return Err(InteractError::InvalidInput("look direction overflows f32"));
        }
        let rotation = direction_to_rotator(dir_f32);
        Self::new(eye, rotation)
    }

    /// Builds an [`AimPose`] from the play mode's [`crate::sim::ViewPose`].
    pub fn from_view_pose(pose: &crate::sim::ViewPose) -> Result<Self, InteractError> {
        Self::new(
            [f64::from(pose.eye[0]), f64::from(pose.eye[1]), f64::from(pose.eye[2])],
            pose.rotation,
        )
    }

    /// Forward, right, and up unit axes in UE3 world space (`[forward, right, up]`).
    pub fn axes(&self) -> [V3; 3] {
        rotator_axes(self.rotation)
    }

    /// Forward look direction unit vector in UE3 world space.
    pub fn forward(&self) -> V3 {
        self.axes()[0]
    }

    /// Validates that `eye` is finite and representable as `f32`.
    pub fn validate(&self) -> Result<(), InteractError> {
        if !is_finite(self.eye) || !self.eye.iter().all(|&c| (c as f32).is_finite()) {
            return Err(InteractError::InvalidInput("aim pose eye must be finite f32-representable"));
        }
        Ok(())
    }

    /// Converts this pose to [`ow_inventory::pickup_targeting::View`].
    pub fn pickup_view(&self) -> Result<PickupView, InteractError> {
        self.validate()?;
        Ok(PickupView {
            location: [self.eye[0] as f32, self.eye[1] as f32, self.eye[2] as f32],
            pitch: self.rotation.pitch,
            yaw: self.rotation.yaw,
        })
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Strict read-only / load-free VM validation helpers (Off-only preflight)
// ---------------------------------------------------------------------------------------------------------------

fn bad(what: &str, message: impl Into<String>) -> VmError {
    VmError::Script {
        function: what.to_string(),
        message: message.into(),
    }
}

fn off_only(vm: &Vm, what: &str) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Err(NotYet::not_read(
            format!("{what}: host interaction runs in ParityMode::Off only (Reference unchanged)"),
            RECORD,
        )
        .into());
    }
    Ok(())
}

fn off_only_mission(vm: &Vm, what: &str) -> Result<(), MissionError> {
    off_only(vm, what).map_err(MissionError::from)
}

/// Strictly read-only, load-free liveness and residency check.
fn check_resident(vm: &Vm, o: ObjRef, what: &str) -> Result<(), VmError> {
    let space = &vm.space;
    let obj = space.heap.get(o).map_err(|e| bad(what, format!("object is not live ({e})")))?;
    if obj.destroyed {
        return Err(bad(what, format!("{} is destroyed", ow_attr::eval::class_path(space, o))));
    }
    if vm.defs.is_unloaded(space, o) {
        return Err(NotYet::not_read(
            format!("{what}: {} is an unloaded handle (a load is a write)", ow_attr::eval::class_path(space, o)),
            RECORD,
        )
        .into());
    }
    if vm.defs.is_failed(space, o) {
        return Err(NotYet::not_read(
            format!("{what}: {} failed to load", ow_attr::eval::class_path(space, o)),
            RECORD,
        )
        .into());
    }
    let Some(layout) = space.classes.get_layout(obj.class) else {
        return Err(NotYet::not_read(
            format!("{what}: {} has no defined class layout", ow_attr::eval::class_path(space, o)),
            RECORD,
        )
        .into());
    };
    if !layout.is_defined() {
        return Err(NotYet::not_read(
            format!("{what}: {} has an undefined class layout", ow_attr::eval::class_path(space, o)),
            RECORD,
        )
        .into());
    }
    let slotless = obj.slots.is_empty() && layout.slot_count() > 0;
    let short_non_runtime = !matches!(obj.origin, Origin::Runtime) && obj.slots.len() < layout.slot_count() as usize;
    if slotless || short_non_runtime {
        return Err(NotYet::not_read(
            format!("{what}: {} is a stand-in without resident slots", ow_attr::eval::class_path(space, o)),
            RECORD,
        )
        .into());
    }
    Ok(())
}

/// Read-only subclass check through the class table (`by_path`, zero loads).
fn is_subclass_read_only(vm: &Vm, o: ObjRef, base_path: &str) -> Result<bool, VmError> {
    let class = vm.space.heap.get(o)?.class;
    Ok(vm
        .space
        .classes
        .by_path(base_path)
        .is_some_and(|base| vm.space.classes.is_child_of(class, base)))
}

fn require_subclass(vm: &Vm, o: ObjRef, base_path: &str, what: &str) -> Result<(), VmError> {
    if !is_subclass_read_only(vm, o, base_path)? {
        return Err(bad(
            what,
            format!("{} is not a {base_path}", ow_attr::eval::class_path(&vm.space, o)),
        ));
    }
    Ok(())
}

/// Strictly validates a scalar (`array_dim == 1`) property declaration, decode-skip taint, and value type.
fn read_strict_scalar_opt<'a>(
    vm: &'a Vm,
    o: ObjRef,
    name: &str,
    what: &str,
    want: &str,
    kind_ok: fn(&PropKind) -> bool,
) -> Result<Option<&'a Value>, VmError> {
    let space = &vm.space;
    let class = space.heap.get(o)?.class;
    let Some(p) = space.prop(class, name) else {
        return Ok(None);
    };
    let cls_path = ow_attr::eval::class_path(space, o);
    match space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && kind_ok(&d.kind) => {}
        Some(d) if d.array_dim != 1 => {
            return Err(bad(
                what,
                format!("{cls_path}.{name} is a static array of {} (expected scalar)", d.array_dim),
            ));
        }
        _ => {
            return Err(bad(what, format!("{cls_path}.{name} is not declared as {want}")));
        }
    }
    if vm.parity == ParityMode::Off && vm.defs.is_skipped_or_inherited(space, o, p) {
        return Err(NotYet::not_read(format!("{what}: {cls_path}.{name} was skipped when decoded"), RECORD).into());
    }
    Ok(Some(space.read(o, PropAddr::scalar(p))?))
}

fn read_strict_object_opt(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<ObjRef>, VmError> {
    match read_strict_scalar_opt(vm, o, name, what, "an object", |k| {
        matches!(k, PropKind::Object { .. } | PropKind::Interface { .. })
    })? {
        Some(Value::Object(v) | Value::Interface(v)) => Ok(*v),
        Some(other) => Err(bad(what, format!("{name} holds {}, not an object", other.kind_name()))),
        None => Ok(None),
    }
}

fn read_strict_bool_opt(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<bool>, VmError> {
    match read_strict_scalar_opt(vm, o, name, what, "a bool", |k| matches!(k, PropKind::Bool))? {
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(other) => Err(bad(what, format!("{name} holds {}, not a bool", other.kind_name()))),
        None => Ok(None),
    }
}

fn read_strict_bool_required(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<bool, VmError> {
    read_strict_bool_opt(vm, o, name, what)?.ok_or_else(|| {
        bad(
            what,
            format!("{} declares no {name}", ow_attr::eval::class_path(&vm.space, o)),
        )
    })
}

fn read_strict_float_opt(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<f32>, VmError> {
    match read_strict_scalar_opt(vm, o, name, what, "a float", |k| {
        matches!(k, PropKind::Float | PropKind::FloatAttribute)
    })? {
        Some(Value::Float(f)) if f.is_finite() => Ok(Some(*f)),
        Some(Value::Float(_)) => Err(bad(what, format!("{name} is not finite"))),
        Some(other) => Err(bad(what, format!("{name} holds {}, not a float", other.kind_name()))),
        None => Ok(None),
    }
}

fn read_strict_float_required(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<f32, VmError> {
    read_strict_float_opt(vm, o, name, what)?.ok_or_else(|| {
        bad(
            what,
            format!("{} declares no {name}", ow_attr::eval::class_path(&vm.space, o)),
        )
    })
}

fn read_strict_vector_opt(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<[f32; 3]>, VmError> {
    let Some(val) = read_strict_scalar_opt(vm, o, name, what, "a struct", |k| matches!(k, PropKind::Struct(_)))? else {
        return Ok(None);
    };
    let s = val.as_struct().ok_or_else(|| bad(what, format!("{name} holds {}, not a struct", val.kind_name())))?;
    let layout = vm
        .space
        .classes
        .struct_layout(s.ty)
        .ok_or_else(|| bad(what, format!("{name}'s struct has no layout")))?;
    let mut out = [0.0f32; 3];
    for (slot, axis) in out.iter_mut().zip(["X", "Y", "Z"]) {
        let id = vm
            .space
            .names
            .find(axis)
            .ok_or_else(|| bad(what, format!("{name} struct declares no {axis}")))?;
        let (idx, decl) = layout
            .field(id)
            .ok_or_else(|| bad(what, format!("{name} struct declares no {axis}")))?;
        if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Float) {
            return Err(bad(what, format!("{name}.{axis} is not declared as a scalar float")));
        }
        match s.fields.get(idx as usize) {
            Some(Value::Float(x)) if x.is_finite() => *slot = *x,
            Some(Value::Float(_)) => return Err(bad(what, format!("{name}.{axis} is not finite"))),
            Some(other) => return Err(bad(what, format!("{name}.{axis} holds {}, not a float", other.kind_name()))),
            None => return Err(bad(what, format!("{name}.{axis} slot is missing"))),
        }
    }
    Ok(Some(out))
}

fn read_strict_vector_required(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<[f32; 3], VmError> {
    read_strict_vector_opt(vm, o, name, what)?
        .ok_or_else(|| bad(what, format!("{} declares no {name}", ow_attr::eval::class_path(&vm.space, o))))
}

fn read_strict_rotator_opt(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<(i32, i32, i32)>, VmError> {
    let Some(val) = read_strict_scalar_opt(vm, o, name, what, "a struct", |k| matches!(k, PropKind::Struct(_)))? else {
        return Ok(None);
    };
    let s = val.as_struct().ok_or_else(|| bad(what, format!("{name} holds {}, not a struct", val.kind_name())))?;
    let layout = vm
        .space
        .classes
        .struct_layout(s.ty)
        .ok_or_else(|| bad(what, format!("{name}'s struct has no layout")))?;
    let mut out = [0i32; 3];
    for (slot, axis) in out.iter_mut().zip(["Pitch", "Yaw", "Roll"]) {
        let id = vm
            .space
            .names
            .find(axis)
            .ok_or_else(|| bad(what, format!("{name} struct declares no {axis}")))?;
        let (idx, decl) = layout
            .field(id)
            .ok_or_else(|| bad(what, format!("{name} struct declares no {axis}")))?;
        if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Int) {
            return Err(bad(what, format!("{name}.{axis} is not declared as a scalar int")));
        }
        match s.fields.get(idx as usize) {
            Some(Value::Int(x)) => *slot = *x,
            Some(other) => return Err(bad(what, format!("{name}.{axis} holds {}, not an int", other.kind_name()))),
            None => return Err(bad(what, format!("{name}.{axis} slot is missing"))),
        }
    }
    Ok(Some((out[0], out[1], out[2])))
}

/// Strictly read-only, load-free `PickupFlagOffset` lookup matching `ow_inventory::pickup_targeting::particle_offset`.
/// Returns `[0.0; 3]` when the pickup has no `Inventory`, no `DefinitionData` definition, or no `PickupFlagOffset`.
fn read_pickup_flag_offset_opt(vm: &Vm, pickup: ObjRef, what: &str) -> Result<[f32; 3], VmError> {
    let Some(inv) = read_strict_object_opt(vm, pickup, "Inventory", what)? else {
        return Ok([0.0; 3]);
    };
    check_resident(vm, inv, what)?;
    let Some(data) = read_strict_scalar_opt(vm, inv, "DefinitionData", what, "a struct", |k| {
        matches!(k, PropKind::Struct(_))
    })?
    else {
        return Ok([0.0; 3]);
    };
    let s = data
        .as_struct()
        .ok_or_else(|| bad(what, format!("DefinitionData holds {}, not a struct", data.kind_name())))?;
    let layout = vm
        .space
        .classes
        .struct_layout(s.ty)
        .ok_or_else(|| bad(what, "DefinitionData struct has no layout"))?;
    let is_weapon = vm
        .space
        .classes
        .by_path(WILLOW_WEAPON_CLASS)
        .is_some_and(|base| vm.space.classes.is_child_of(vm.space.heap.get(inv).map_or(base, |h| h.class), base));
    let field_candidates: [&str; 2] = if is_weapon {
        ["WeaponTypeDefinition", "ItemDefinition"]
    } else {
        ["ItemDefinition", "WeaponTypeDefinition"]
    };
    let mut def_ref: Option<ObjRef> = None;
    for field_name in field_candidates {
        let Some(id) = vm.space.names.find(field_name) else {
            continue;
        };
        let Some((idx, decl)) = layout.field(id) else {
            continue;
        };
        if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Object { .. }) {
            return Err(bad(what, format!("DefinitionData.{field_name} is not declared as a scalar object")));
        }
        match s.fields.get(idx as usize) {
            Some(Value::Object(o)) => {
                def_ref = *o;
                break;
            }
            Some(other) => {
                return Err(bad(
                    what,
                    format!("DefinitionData.{field_name} holds {}, not an object", other.kind_name()),
                ));
            }
            None => return Err(bad(what, format!("DefinitionData.{field_name} slot is missing"))),
        }
    }
    let Some(def) = def_ref else {
        return Ok([0.0; 3]);
    };
    check_resident(vm, def, what)?;
    let Some(offset) = read_strict_vector_opt(vm, def, "PickupFlagOffset", what)? else {
        return Ok([0.0; 3]);
    };
    if offset == [0.0; 3] {
        return Ok([0.0; 3]);
    }
    let (pitch, yaw, roll) = read_strict_rotator_opt(vm, pickup, "Rotation", what)?.unwrap_or((0, 0, 0));
    Ok(pickup_targeting::rotate(offset, pitch, yaw, roll))
}

/// Reads an optional byte/enum scalar property and maps its value through the declared `EnumLayout` when present.
fn read_strict_enum_name_opt(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<String>, VmError> {
    let space = &vm.space;
    let class = space.heap.get(o)?.class;
    let Some(p) = space.prop(class, name) else {
        return Ok(None);
    };
    let cls_path = ow_attr::eval::class_path(space, o);
    let enum_id = match space.classes.decl(p) {
        Some(d) if d.array_dim == 1 => match d.kind {
            PropKind::Byte { enum_ } => enum_,
            _ => return Err(bad(what, format!("{cls_path}.{name} is not declared as a byte/enum"))),
        },
        Some(d) => {
            return Err(bad(
                what,
                format!("{cls_path}.{name} is a static array of {} (expected scalar)", d.array_dim),
            ));
        }
        None => return Err(bad(what, format!("{cls_path}.{name} has no declaration"))),
    };
    if vm.parity == ParityMode::Off && vm.defs.is_skipped_or_inherited(space, o, p) {
        return Err(NotYet::not_read(format!("{what}: {cls_path}.{name} was skipped when decoded"), RECORD).into());
    }
    let byte = match space.read(o, PropAddr::scalar(p))? {
        Value::Byte(b) => *b,
        other => return Err(bad(what, format!("{name} holds {}, not a byte", other.kind_name()))),
    };
    let Some(enum_id) = enum_id else {
        return Ok(Some(byte.to_string()));
    };
    let Some(layout) = space.classes.enum_layout(enum_id) else {
        return Err(bad(what, format!("{cls_path}.{name}'s enum has no layout")));
    };
    let resolved = layout
        .values()
        .get(usize::from(byte))
        .copied()
        .map(|n| space.names.text(n).into_owned())
        .ok_or_else(|| bad(what, format!("{cls_path}.{name} byte {byte} is out of enum range")))?;
    Ok(Some(resolved))
}

/// Reads a `UT_PRIMARY` bool flag from `name` on `o`, accepting either a scalar `Bool` (`array_dim == 1`) or a
/// 2-element static `Bool` array (`array_dim == 2`, matching `WillowInteractiveObject.bCanBeUsed[EUsabilityType]` and
/// `WillowPawn.bUsable[EUsabilityType]`). Returns `Ok(None)` when the class does not declare `name`.
fn read_usability_primary_flag_opt(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<bool>, VmError> {
    let space = &vm.space;
    let class = space.heap.get(o)?.class;
    let Some(p) = space.prop(class, name) else {
        return Ok(None);
    };
    let cls_path = ow_attr::eval::class_path(space, o);
    let decl = space
        .classes
        .decl(p)
        .ok_or_else(|| bad(what, format!("{cls_path}.{name} has no declaration")))?;
    if !matches!(decl.kind, PropKind::Bool) || !(1..=2).contains(&decl.array_dim) {
        return Err(bad(
            what,
            format!("{cls_path}.{name} must be a scalar or 2-element bool array"),
        ));
    }
    if vm.parity == ParityMode::Off && vm.defs.is_skipped_or_inherited(space, o, p) {
        return Err(NotYet::not_read(format!("{what}: {cls_path}.{name} was skipped when decoded"), RECORD).into());
    }
    let addr = PropAddr { prop: p, index: u32::from(UT_PRIMARY) };
    match space.read(o, addr)? {
        Value::Bool(b) => Ok(Some(*b)),
        other => Err(bad(what, format!("{name}[0] holds {}, not a bool", other.kind_name()))),
    }
}

/// Reads primary usability on an interactive actor (`WillowInteractiveObject.bCanBeUsed[EUsabilityType]` or
/// `WillowPawn`/`WillowAIPawn.bUsable[EUsabilityType]`, each scalar or 2-element bool array; `NATIVE_USE_INTERACTION.md`).
fn read_interactive_primary_usable(vm: &Vm, o: ObjRef, what: &str) -> Result<bool, VmError> {
    if let Some(b) = read_usability_primary_flag_opt(vm, o, "bCanBeUsed", what)? {
        return Ok(b);
    }
    Ok(read_usability_primary_flag_opt(vm, o, "bUsable", what)?.unwrap_or(false))
}

/// Resolves `name` on `o` using only already-loaded class code (load-free preflight).
fn resolve_loaded_method(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<FuncId, VmError> {
    let (class, state) = {
        let h = vm.space.heap.get(o)?;
        (h.class, h.state)
    };
    match vm.find_loaded_method(class, name, state) {
        None => Err(NotYet::not_read(
            format!("{what}: class code for {}.{name} is not loaded (a load is a write)", ow_attr::eval::class_path(&vm.space, o)),
            RECORD,
        )
        .into()),
        Some(Some(f)) => Ok(f),
        Some(None) => Err(bad(what, format!("{} has no method {name}", ow_attr::eval::class_path(&vm.space, o)))),
    }
}

/// Optional load-free method resolution: `Ok(None)` when the class chain is loaded and does not declare `name`,
/// `Err(NotYet)` when class code is not loaded yet.
fn resolve_loaded_method_opt(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<FuncId>, VmError> {
    let (class, state) = {
        let h = vm.space.heap.get(o)?;
        (h.class, h.state)
    };
    match vm.find_loaded_method(class, name, state) {
        None => Err(NotYet::not_read(
            format!("{what}: class code for {}.{name} is not loaded (a load is a write)", ow_attr::eval::class_path(&vm.space, o)),
            RECORD,
        )
        .into()),
        Some(found) => Ok(found),
    }
}

/// Builds a parameter vector matching `f`'s declared parameters (defaulting trailing optional parameters), and
/// validates the exact call via `Vm::check_call` before any write.
fn prepare_checked_args(vm: &Vm, f: FuncId, given: &[Value], what: &str) -> Result<Vec<Value>, VmError> {
    let func = vm.function(f).ok_or_else(|| bad(what, "function metadata missing"))?;
    if given.len() > func.params.len() {
        return Err(bad(
            what,
            format!("{} takes {} parameter(s), got {}", func.path.as_str(), func.params.len(), given.len()),
        ));
    }
    let mut args = Vec::with_capacity(func.params.len());
    for (i, p) in func.params.iter().enumerate() {
        let val = match given.get(i) {
            Some(v) => v.clone(),
            None => vm.space.classes.default_value(&p.kind).map_err(|e| bad(what, e.to_string()))?,
        };
        args.push(val);
    }
    vm.check_call(f, args.clone())?;
    Ok(args)
}

fn mark_mission_after_writes(vm: &Vm, before: Counters, e: MissionError) -> MissionError {
    match e {
        MissionError::Vm(v) => MissionError::Vm(after_counted_writes(vm, before, v)),
        other => other,
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Pillar 1: Aimed pickup & decoy selection + take/equip (Links 6 and 7)
// ---------------------------------------------------------------------------------------------------------------

/// [`ow_inventory::pickup_targeting::Host`] backed by an explicit [`AimPose`] and H4 [`CollisionWorld`].
///
/// - `view`: returns the caller-supplied [`AimPose`] (Off only).
/// - `bounds_height`: calls [`ow_world::world::bounding_cylinder::answer`] directly, never loosening its `NotYet`
///   guards.
/// - `line_blocker` / `line_blocker_for`: traces H4 [`CollisionWorld::trace`] (a host stand-in, UNVERIFIED in game,
///   because H4 collision holds static brushes only).
pub struct HostPickupHost<'a> {
    pub pose: AimPose,
    pub collision: &'a CollisionWorld,
    pub controller: ObjRef,
    pub hud: ObjRef,
}

impl<'a> HostPickupHost<'a> {
    pub fn new(pose: AimPose, collision: &'a CollisionWorld, controller: ObjRef, hud: ObjRef) -> Self {
        Self { pose, collision, controller, hud }
    }

    fn world_blocker_sentinel(&self, vm: &Vm, source: ObjRef, target: ObjRef) -> Result<ObjRef, VmError> {
        let target_base = read_strict_object_opt(vm, target, "Base", "HostPickupHost::line_blocker")?;
        let world_info = vm
            .service::<ow_world::actors::Actors>()
            .and_then(|a| a.try_borrow().ok().and_then(|a| a.world_info()));
        for cand in [world_info, Some(self.hud), Some(self.controller), Some(source)]
            .into_iter()
            .flatten()
        {
            if cand != target && Some(cand) != target_base {
                return Ok(cand);
            }
        }
        Err(NotYet::layer_absent(
            "HostPickupHost::line_blocker: no distinct blocker actor for level geometry hit",
            "level geometry actor handle",
            RECORD,
        )
        .into())
    }
}

impl PickupTargetingHost for HostPickupHost<'_> {
    fn view(&mut self, vm: &Vm, _owner: ObjRef) -> Result<PickupView, VmError> {
        off_only(vm, "HostPickupHost::view")?;
        self.pose.pickup_view().map_err(|e| bad("HostPickupHost::view", e.to_string()))
    }

    fn bounds_height(&mut self, vm: &Vm, pickup: ObjRef) -> Result<f32, VmError> {
        off_only(vm, "HostPickupHost::bounds_height")?;
        let (_, half) = ow_world::world::bounding_cylinder::answer(vm, pickup)?;
        if !(half.is_finite() && half >= 0.0) {
            return Err(bad("HostPickupHost::bounds_height", "bounding cylinder half-height must be finite and >= 0"));
        }
        Ok(2.0 * half)
    }

    fn line_blocker(&mut self, vm: &Vm, from: [f32; 3], to: [f32; 3]) -> Result<Option<ObjRef>, VmError> {
        off_only(vm, "HostPickupHost::line_blocker")?;
        if !from.iter().chain(to.iter()).all(|c| c.is_finite()) {
            return Err(bad("HostPickupHost::line_blocker", "line endpoints must be finite"));
        }
        let f = [f64::from(from[0]), f64::from(from[1]), f64::from(from[2])];
        let t = [f64::from(to[0]), f64::from(to[1]), f64::from(to[2])];
        let hit = self.collision.trace(&RAY_SHAPE, f, t);
        if hit.blocked() || hit.start_solid {
            Ok(Some(self.hud))
        } else {
            Ok(None)
        }
    }

    fn line_blocker_for(
        &mut self,
        vm: &Vm,
        from: [f32; 3],
        to: [f32; 3],
        source: ObjRef,
        target: ObjRef,
    ) -> Result<Option<ObjRef>, VmError> {
        off_only(vm, "HostPickupHost::line_blocker_for")?;
        if !from.iter().chain(to.iter()).all(|c| c.is_finite()) {
            return Err(bad("HostPickupHost::line_blocker_for", "line endpoints must be finite"));
        }
        let f = [f64::from(from[0]), f64::from(from[1]), f64::from(from[2])];
        let t = [f64::from(to[0]), f64::from(to[1]), f64::from(to[2])];
        let hit = self.collision.trace(&RAY_SHAPE, f, t);
        if hit.blocked() || hit.start_solid {
            Ok(Some(self.world_blocker_sentinel(vm, source, target)?))
        } else {
            Ok(None)
        }
    }
}

/// Winning candidate returned by [`HostInteract::select_aimed_pickup`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AimedPickupCandidate {
    pub pickup: ObjRef,
    pub score: f32,
    pub distance: f32,
}

/// Typed result of one aimed-pickup targeting pass ([`HostInteract::aim_pickup`]).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PickupLookResult {
    pub outcome: PickupTargetingOutcome,
    /// `WillowPlayerController.CurrentSeenPickupable` after the pass, when declared.
    pub seen_pickup: Option<ObjRef>,
    /// `WillowPlayerController.CurrentTouchedPickupable` after the pass, when declared.
    pub touched_pickup: Option<ObjRef>,
    /// Effective pickup that `PickupSomething` prioritizes: `seen_pickup.or(touched_pickup)` (aimed beats touched
    /// decoy, matching `NATIVE_PICKUP.md` / `NATIVE_LINK7_HUD_TARGETING.md`; UNVERIFIED in game).
    pub effective_pickup: Option<ObjRef>,
}

/// Typed outcome of [`HostInteract::take_pickup`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickupTakeOutcome {
    /// Neither `CurrentSeenPickupable` nor `CurrentTouchedPickupable` was set; nothing was called or written.
    NothingToTake,
    /// `WillowPlayerController.PickupSomething(bEquip)` ran to completion.
    Attempted {
        target_pickup: ObjRef,
        inventory_item: Option<ObjRef>,
        equip_requested: bool,
        pickup_destroyed: bool,
        item_in_inventory: bool,
    },
}

/// Combined outcome of [`HostInteract::use_aimed_pickup`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AimedPickupOutcome {
    pub look: PickupLookResult,
    pub take: PickupTakeOutcome,
}

// ---------------------------------------------------------------------------------------------------------------
// Pillar 2: Action skill / Phaselock target selection & cast (Link 9)
// ---------------------------------------------------------------------------------------------------------------

/// One candidate enemy pawn for [`HostInteract::select_phaselock_target`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhaselockCandidate {
    pub pawn: ObjRef,
    /// Auto-aim world-space target radius (uu, must be finite and `> 0.0`).
    pub radius: f64,
    /// Vertical offset above `Location.Z` (uu, finite) used as the projection and line-of-sight aim point.
    pub center_z_offset: f64,
}

impl PhaselockCandidate {
    pub fn new(pawn: ObjRef, radius: f64, center_z_offset: f64) -> Self {
        Self { pawn, radius, center_z_offset }
    }
}

/// Selected Phaselock target returned by [`HostInteract::select_phaselock_target`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhaselockTargetPick {
    pub pawn: ObjRef,
    pub score: f64,
    pub depth: f64,
    pub within_world_space_radius: bool,
}

/// Which VM entry point [`HostInteract::cast_phaselock`] invokes.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhaselockEntry {
    /// Calls `LiftActionSkill.OnActionSkillStarted(InstigatorPawn, InstigatorController, TargetActor)` directly on
    /// `skill` (matching `ow_cli::cmd::slice_gate` Link 9).
    LiftActionSkill { skill: ObjRef },
    /// Calls `WillowPlayerController.ServerStartActionSkill(TargetActor)` when declared/loaded on the controller,
    /// falling back to `StartActionSkill()`, and optionally reads back `skill` state afterwards.
    StartActionSkill { skill: Option<ObjRef> },
}

/// Request parameters for [`HostInteract::cast_phaselock`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PhaselockCastRequest {
    pub controller: ObjRef,
    pub pawn: ObjRef,
    pub target: Option<ObjRef>,
    pub entry: PhaselockEntry,
    /// Optional action-skill cooldown `ResourcePool` checked before cast (when `respect_cooldown` is true) and read
    /// back into [`PhaselockCastState`].
    pub cooldown_pool: Option<ObjRef>,
    /// When true and `cooldown_pool` has `CurrentValue > 0.0`, refuses write-free with
    /// [`PhaselockCastOutcome::OnCooldown`] (matching `ow_skills::action_skill::oracle::cooldown_flags`).
    pub respect_cooldown: bool,
}

impl PhaselockCastRequest {
    pub fn lift(controller: ObjRef, pawn: ObjRef, skill: ObjRef, target: Option<ObjRef>) -> Self {
        Self {
            controller,
            pawn,
            target,
            entry: PhaselockEntry::LiftActionSkill { skill },
            cooldown_pool: None,
            respect_cooldown: true,
        }
    }

    pub fn start_action_skill(
        controller: ObjRef,
        pawn: ObjRef,
        skill: Option<ObjRef>,
        target: Option<ObjRef>,
    ) -> Self {
        Self {
            controller,
            pawn,
            target,
            entry: PhaselockEntry::StartActionSkill { skill },
            cooldown_pool: None,
            respect_cooldown: true,
        }
    }

    pub fn with_cooldown_pool(mut self, pool: ObjRef) -> Self {
        self.cooldown_pool = Some(pool);
        self
    }

    pub fn with_respect_cooldown(mut self, respect: bool) -> Self {
        self.respect_cooldown = respect;
        self
    }
}

/// Typed cast state read back after a Phaselock cast succeeds.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct PhaselockCastState {
    pub skill: Option<ObjRef>,
    /// `LiftActionSkill.LiftedPawn`, when declared.
    pub active_target: Option<ObjRef>,
    /// Enum name of `LiftActionSkill.CurrentState` (for example `"EPLS_Intro"`), when declared.
    pub state_name: Option<String>,
    /// True when `active_target` is set (matching the requested target if one was supplied) and `state_name` is
    /// `EPLS_Intro` when `CurrentState` is declared.
    pub lifted: bool,
    /// `LiftActionSkill.SkillDuration` (seconds), when declared and finite.
    pub duration_seconds: Option<f32>,
    /// Cooldown pool `CurrentValue` (seconds remaining), when a cooldown pool is present.
    pub cooldown_remaining: Option<f32>,
    /// Cooldown pool `MaxValue` (seconds), when a cooldown pool is present.
    pub cooldown_max: Option<f32>,
}

/// Outcome of [`HostInteract::cast_phaselock`].
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum PhaselockCastOutcome {
    /// Action skill is currently cooling down; nothing was written or dispatched.
    OnCooldown { remaining: f32, max: f32 },
    /// Cast entry point ran to completion and produced the observed state.
    Cast(PhaselockCastState),
}

// ---------------------------------------------------------------------------------------------------------------
// Pillar 3: Interactive objects & missions (Links 10 to 12)
// ---------------------------------------------------------------------------------------------------------------

/// One candidate interactive object or NPC in the world for [`HostInteract::select_usable_interactive`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InteractiveTarget {
    pub actor: ObjRef,
    pub location: V3,
    pub shape: Shape,
    pub is_trade_proxy: bool,
    /// Optional component-level primary usability override (`IUsable` component instance data).
    pub component_primary: Option<bool>,
    /// Whether this actor blocks the interaction ray when not selected as usable.
    pub blocks: bool,
}

impl InteractiveTarget {
    pub fn cylinder(actor: ObjRef, location: V3, radius: f64, half_height: f64) -> Self {
        Self {
            actor,
            location,
            shape: Shape::Cylinder { radius, half_height },
            is_trade_proxy: false,
            component_primary: None,
            blocks: true,
        }
    }

    pub fn with_trade_proxy(mut self, trade_proxy: bool) -> Self {
        self.is_trade_proxy = trade_proxy;
        self
    }

    pub fn with_component_primary(mut self, primary: Option<bool>) -> Self {
        self.component_primary = primary;
        self
    }

    pub fn with_blocks(mut self, blocks: bool) -> Self {
        self.blocks = blocks;
        self
    }
}

/// Result of [`HostInteract::select_usable_interactive`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InteractiveSelection {
    pub usable: Option<ObjRef>,
    pub trade_proxy: Option<ObjRef>,
    /// Distance (uu) along the interaction ray to `usable`, when one was chosen.
    pub distance: Option<f64>,
}

/// Result of [`HostInteract::use_interactive_object`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InteractiveUseOutcome {
    pub target: ObjRef,
    pub use_type: u8,
    pub used: bool,
}

/// Result of one [`MissionSystem`] trigger helper (`accept_mission`, `advance_mission_objective`, `turn_in_mission`,
/// `tick_mission`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct MissionActionOutcome {
    pub changed: bool,
    pub status: Status,
    pub active_set: String,
    pub effects: Vec<Effect>,
}

/// Host trigger actions dispatched through [`HostInteract::interact_fire_mission`] onto [`FireMissionSlice`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy)]
pub enum FireMissionAction<'a> {
    UseGiver { completed: &'a DetSet<String> },
    Accept { completed: &'a DetSet<String> },
    EnterRange,
    SpawnDummy,
    HitDummy { fire: bool },
    TurnIn,
    ConfirmReward,
    CloseScreen,
    Tick { seconds: f64 },
}

/// Result of [`HostInteract::interact_fire_mission`].
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FireMissionOutcome {
    pub changed: bool,
    pub status: Status,
    pub events: Vec<HostEvent>,
}

// ---------------------------------------------------------------------------------------------------------------
// HostInteract facade
// ---------------------------------------------------------------------------------------------------------------

/// Unified host interaction facade for `ow-host --play` in `ParityMode::Off` (Links 6, 7, 9, 10, 11, and 12).
///
/// Holds H4 [`CollisionWorld`] and validated interaction parameters. Every VM-facing method enforces `ParityMode::Off`
/// invariance, write-free and load-free preflight, strict scalar/finite validation, and post-write refusal tagging
/// (`"stopped after partial writes: "`).
///
/// Every host stand-in default and collision query here is **UNVERIFIED in the running game**.
#[derive(Debug, Clone)]
pub struct HostInteract {
    collision: Rc<CollisionWorld>,
    pickup_range: f32,
    hover_width_pickup: f32,
    hover_projection_height: f32,
    interaction_distance: f32,
    vertical_fov_deg: f64,
    phaselock_auto_aim: AutoAim,
}

impl HostInteract {
    /// Creates a new interaction facade backed by H4 `collision` with documented default parameters (UNVERIFIED).
    pub fn new(collision: Rc<CollisionWorld>) -> Self {
        Self {
            collision,
            pickup_range: DEFAULT_PICKUP_RANGE,
            hover_width_pickup: DEFAULT_HOVER_WIDTH_PICKUP,
            hover_projection_height: DEFAULT_HOVER_PROJECTION_HEIGHT,
            interaction_distance: DEFAULT_INTERACTION_DISTANCE,
            vertical_fov_deg: play::vertical_fov_deg(),
            phaselock_auto_aim: default_phaselock_auto_aim(),
        }
    }

    pub fn collision(&self) -> &Rc<CollisionWorld> {
        &self.collision
    }

    pub fn pickup_range(&self) -> f32 {
        self.pickup_range
    }

    pub fn interaction_distance(&self) -> f32 {
        self.interaction_distance
    }

    pub fn vertical_fov_deg(&self) -> f64 {
        self.vertical_fov_deg
    }

    pub fn phaselock_auto_aim(&self) -> AutoAim {
        self.phaselock_auto_aim
    }

    pub fn with_pickup_range(mut self, range: f32) -> Result<Self, InteractError> {
        if !(range.is_finite() && range > 0.0) {
            return Err(InteractError::InvalidInput("pickup range must be finite and > 0"));
        }
        self.pickup_range = range;
        Ok(self)
    }

    pub fn with_pickup_hover_dimensions(mut self, width: f32, height: f32) -> Result<Self, InteractError> {
        if !(width.is_finite() && width > 0.0 && height.is_finite() && height > 0.0) {
            return Err(InteractError::InvalidInput("pickup hover width and height must be finite and > 0"));
        }
        self.hover_width_pickup = width;
        self.hover_projection_height = height;
        Ok(self)
    }

    pub fn with_interaction_distance(mut self, distance: f32) -> Result<Self, InteractError> {
        if !(distance.is_finite() && distance > 0.0) {
            return Err(InteractError::InvalidInput("interaction distance must be finite and > 0"));
        }
        self.interaction_distance = distance;
        Ok(self)
    }

    pub fn with_vertical_fov_deg(mut self, vfov_deg: f64) -> Result<Self, InteractError> {
        if !(vfov_deg.is_finite() && vfov_deg > 0.0 && vfov_deg < 180.0) {
            return Err(InteractError::InvalidInput("vertical FOV must be finite and in (0, 180)"));
        }
        self.vertical_fov_deg = vfov_deg;
        Ok(self)
    }

    pub fn with_phaselock_auto_aim(mut self, auto_aim: AutoAim) -> Result<Self, InteractError> {
        let ok = auto_aim.max_target_distance.is_finite()
            && auto_aim.max_target_distance > 1.0
            && auto_aim.min_target_distance.is_finite()
            && auto_aim.min_target_distance >= 0.0
            && auto_aim.min_target_distance <= auto_aim.max_target_distance
            && auto_aim.radius_multiplier.is_finite()
            && auto_aim.radius_multiplier >= 0.0
            && auto_aim.max_snap_angle.is_finite()
            && auto_aim.max_snap_angle >= 0.0
            && auto_aim.distance_offset.is_finite();
        if !ok {
            return Err(InteractError::InvalidInput("phaselock AutoAim parameters must be finite and valid"));
        }
        self.phaselock_auto_aim = auto_aim;
        Ok(self)
    }

    // -----------------------------------------------------------------------------------------------------------
    // Links 6 & 7: Aimed pickup & decoy selection + take/equip
    // -----------------------------------------------------------------------------------------------------------

    /// Pure read-only, load-free aimed-pickup selector over `pickups` in `ParityMode::Off`.
    ///
    /// Applies the exact [`ow_inventory::pickup_targeting`] geometry rules (horizontal cosine `> 0.9`, view cosine
    /// `> 0.5`, segment distance to vertical pickup column, `score / distance` ranking, and occlusion ray beyond
    /// `0.25 * pickup_range` stopping 25 uu short of target through H4 [`CollisionWorld`]) plus
    /// [`ow_world::world::bounding_cylinder::answer`] for bounds height. Prefers the aimed pickup over any closer
    /// off-axis decoy. Writes and loads nothing.
    ///
    /// UNVERIFIED in the running game (H4 collision omits terrain, BSP, and dynamic actors).
    pub fn select_aimed_pickup(
        &self,
        vm: &Vm,
        pose: AimPose,
        pickups: &[ObjRef],
    ) -> Result<Option<AimedPickupCandidate>, VmError> {
        const WHAT: &str = "HostInteract::select_aimed_pickup";
        off_only(vm, WHAT)?;
        let view = pose.pickup_view().map_err(|e| bad(WHAT, e.to_string()))?;
        let look = pickup_targeting::view_direction(&view);
        let look_flat = pickup_targeting::view_direction(&PickupView { pitch: 0, ..view });
        let eye = view.location;
        let range = self.pickup_range;
        let radius = self.hover_width_pickup * 0.1;
        let height = self.hover_projection_height;

        let mut best: Option<(f32, AimedPickupCandidate)> = None;
        for &pickup in pickups {
            check_resident(vm, pickup, WHAT)?;
            if !is_subclass_read_only(vm, pickup, WILLOW_PICKUP_CLASS)? {
                continue;
            }
            if !read_strict_bool_required(vm, pickup, "bPickupable", WHAT)? {
                continue;
            }
            let loc = read_strict_vector_required(vm, pickup, "Location", WHAT)?;
            let to = [loc[0] - eye[0], loc[1] - eye[1], loc[2] - eye[2]];
            let dist_sq = f32_dot(to, to);
            let distance = sqrt_f64(f64::from(dist_sq)) as f32;
            if distance <= 0.0 || dist_sq >= range * range {
                continue;
            }
            let horiz = [to[0], to[1], 0.0];
            if f32_cosine(look_flat, horiz) <= 0.9 {
                continue;
            }
            if f32_cosine(look, to) <= 0.5 {
                continue;
            }
            let (_, half_h) = ow_world::world::bounding_cylinder::answer(vm, pickup)?;
            if !(half_h.is_finite() && half_h >= 0.0) {
                return Err(bad(WHAT, "bounding cylinder half-height must be finite and >= 0"));
            }
            let offset = read_pickup_flag_offset_opt(vm, pickup, WHAT)?;
            let centre = [loc[0] + offset[0], loc[1] + offset[1], loc[2] + offset[2]];
            let top = [centre[0], centre[1], centre[2] + height];
            let bottom = [centre[0], centre[1], centre[2] - half_h * 0.75];
            let to_top = [top[0] - eye[0], top[1] - eye[1], top[2] - eye[2]];
            let ray_len = 100.0 * f32_len(to_top);
            let ray_end = [eye[0] + look[0] * ray_len, eye[1] + look[1] * ray_len, eye[2] + look[2] * ray_len];
            let s = pickup_targeting::score(pickup_targeting::segment_distance(bottom, top, eye, ray_end), radius);
            if s <= 0.0 {
                continue;
            }
            // Line-of-sight check beyond 0.25 * PickupRange (NATIVE_PICKUP_TARGETING.md section 5), stopping 25 uu
            // short of target through H4 CollisionWorld (host stand-in, UNVERIFIED).
            if f32_len(horiz) > range * 0.25 {
                let unit_to = f32_unit_or_as_is(to);
                let short = [loc[0] - unit_to[0] * 25.0, loc[1] - unit_to[1] * 25.0, loc[2] - unit_to[2] * 25.0];
                let hit = self.collision.trace(
                    &RAY_SHAPE,
                    [f64::from(eye[0]), f64::from(eye[1]), f64::from(eye[2])],
                    [f64::from(short[0]), f64::from(short[1]), f64::from(short[2])],
                );
                if hit.blocked() || hit.start_solid {
                    continue;
                }
            }
            let rank = s / distance;
            if best.is_none_or(|(b, _)| rank > b) {
                best = Some((rank, AimedPickupCandidate { pickup, score: s, distance }));
            }
        }
        Ok(best.map(|(_, cand)| cand))
    }

    /// Runs one real [`ow_inventory::pickup_targeting::tick`] pass on `controller`'s `myHUD` using `pose` and H4
    /// [`CollisionWorld`] in `ParityMode::Off`.
    ///
    /// Preserves every `NotYet` guard (including `myHUD == None` `LayerAbsent` and any `WorldGlobals` / `bounds_height`
    /// refusal), validates receiver and pose write-free before calling `tick`, and tags any post-write refusal with
    /// `"stopped after partial writes: "`.
    pub fn aim_pickup(&self, vm: &mut Vm, controller: ObjRef, pose: AimPose) -> Result<PickupLookResult, VmError> {
        const WHAT: &str = "HostInteract::aim_pickup";
        off_only(vm, WHAT)?;
        pose.validate().map_err(|e| bad(WHAT, e.to_string()))?;
        check_resident(vm, controller, WHAT)?;
        require_subclass(vm, controller, CONTROLLER_CLASS, WHAT)?;
        let hud = pickup_targeting::hud_of(vm, controller)?;
        check_resident(vm, hud, WHAT)?;

        let before = Counters::read(vm);
        let globals = WorldGlobals::prepare(vm);
        let mut host = HostPickupHost::new(pose, &self.collision, controller, hud);
        let outcome = pickup_targeting::tick(vm, hud, &globals, &mut host)
            .map_err(|e| after_counted_writes(vm, before, e))?;

        let seen_pickup = read_strict_object_opt(vm, controller, "CurrentSeenPickupable", WHAT)
            .map_err(|e| after_counted_writes(vm, before, e))?;
        let touched_pickup = read_strict_object_opt(vm, controller, "CurrentTouchedPickupable", WHAT)
            .map_err(|e| after_counted_writes(vm, before, e))?;
        Ok(PickupLookResult {
            outcome,
            seen_pickup,
            touched_pickup,
            effective_pickup: seen_pickup.or(touched_pickup),
        })
    }

    /// Invokes `WillowPickup.Touch(pawn)` in its `Pickup` state (matching `ow_cli::cmd::slice_pickup::touch`), after
    /// write-free and load-free preflight in `ParityMode::Off`.
    pub fn touch_pickup(&self, vm: &mut Vm, pickup: ObjRef, pawn: ObjRef) -> Result<(), VmError> {
        const WHAT: &str = "HostInteract::touch_pickup";
        off_only(vm, WHAT)?;
        check_resident(vm, pickup, WHAT)?;
        check_resident(vm, pawn, WHAT)?;
        require_subclass(vm, pickup, WILLOW_PICKUP_CLASS, WHAT)?;
        require_subclass(vm, pawn, PAWN_CLASS, WHAT)?;
        if !read_strict_bool_required(vm, pickup, "bPickupable", WHAT)? {
            return Err(bad(WHAT, "pickup is not enabled (bPickupable is false)"));
        }
        let pickup_state = vm.space.names.find("Pickup");
        if pickup_state.is_none() || vm.space.heap.get(pickup)?.state != pickup_state {
            return Err(bad(WHAT, "pickup is not in its Pickup state"));
        }
        let f = resolve_loaded_method(vm, pickup, "Touch", WHAT)?;
        let args = prepare_checked_args(vm, f, &[Value::Object(Some(pawn))], WHAT)?;

        let before = Counters::read(vm);
        vm.call(f, Some(pickup), args)
            .map_err(|e| after_counted_writes(vm, before, e))?;
        Ok(())
    }

    /// Invokes `WillowPlayerController.PickupSomething(bEquip)` (Links 6 and 7 take/equip path) after write-free and
    /// load-free preflight in `ParityMode::Off`.
    ///
    /// Prioritizes `CurrentSeenPickupable` (aimed) over `CurrentTouchedPickupable` (nearest touched decoy), matching
    /// `WillowPlayerController.PickupSomething`. Returns [`PickupTakeOutcome::NothingToTake`] with zero writes when
    /// neither slot holds a pickup.
    pub fn take_pickup(&self, vm: &mut Vm, controller: ObjRef, equip: bool) -> Result<PickupTakeOutcome, VmError> {
        const WHAT: &str = "HostInteract::take_pickup";
        off_only(vm, WHAT)?;
        check_resident(vm, controller, WHAT)?;
        require_subclass(vm, controller, CONTROLLER_CLASS, WHAT)?;
        let Some(pawn) = read_strict_object_opt(vm, controller, "Pawn", WHAT)? else {
            return Err(bad(WHAT, "controller has no Pawn"));
        };
        check_resident(vm, pawn, WHAT)?;
        require_subclass(vm, pawn, PAWN_CLASS, WHAT)?;

        let seen = read_strict_object_opt(vm, controller, "CurrentSeenPickupable", WHAT)?;
        let touched = read_strict_object_opt(vm, controller, "CurrentTouchedPickupable", WHAT)?;
        if let Some(p) = seen {
            check_resident(vm, p, WHAT)?;
        }
        if let Some(p) = touched {
            check_resident(vm, p, WHAT)?;
        }
        let Some(target_pickup) = seen.or(touched) else {
            return Ok(PickupTakeOutcome::NothingToTake);
        };
        let inventory_item = read_strict_object_opt(vm, target_pickup, "Inventory", WHAT)?;

        let f = resolve_loaded_method(vm, controller, "PickupSomething", WHAT)?;
        let param_count = vm.function(f).map_or(0, |d| d.params.len());
        let given: Vec<Value> = if param_count == 0 { Vec::new() } else { vec![Value::Bool(equip)] };
        let args = prepare_checked_args(vm, f, &given, WHAT)?;

        let before = Counters::read(vm);
        vm.call(f, Some(controller), args)
            .map_err(|e| after_counted_writes(vm, before, e))?;

        let pickup_destroyed = ow_world::actors::is_destroyed(&vm.space, target_pickup)
            .map_err(|e| after_counted_writes(vm, before, VmError::from(e)))?;
        let item_in_inventory = match inventory_item {
            Some(item) => inventory_chain_contains(vm, pawn, item, WHAT)
                .map_err(|e| after_counted_writes(vm, before, e))?,
            None => false,
        };
        Ok(PickupTakeOutcome::Attempted {
            target_pickup,
            inventory_item,
            equip_requested: equip,
            pickup_destroyed,
            item_in_inventory,
        })
    }

    /// Runs aimed pickup targeting ([`HostInteract::aim_pickup`]) followed by taking/equipping the chosen pickup
    /// ([`HostInteract::take_pickup`]) in `ParityMode::Off`.
    ///
    /// Tracks VM write counters across both stages so any `NotYet` raised during `take_pickup` after `aim_pickup`
    /// committed HUD writes carries `"stopped after partial writes: "`.
    pub fn use_aimed_pickup(
        &self,
        vm: &mut Vm,
        controller: ObjRef,
        pose: AimPose,
        equip: bool,
    ) -> Result<AimedPickupOutcome, VmError> {
        const WHAT: &str = "HostInteract::use_aimed_pickup";
        off_only(vm, WHAT)?;
        let before = Counters::read(vm);
        let look = self
            .aim_pickup(vm, controller, pose)
            .map_err(|e| after_counted_writes(vm, before, e))?;
        let take = self
            .take_pickup(vm, controller, equip)
            .map_err(|e| after_counted_writes(vm, before, e))?;
        Ok(AimedPickupOutcome { look, take })
    }

    /// Invokes [`ow_inventory::equip::apply_weapon_external_effects`] on a picked-up `WillowWeapon` after write-free
    /// and load-free preflight in `ParityMode::Off`, preserving all `ow-inventory` `NotYet` guards.
    pub fn equip_weapon_effects(&self, vm: &mut Vm, weapon: ObjRef) -> Result<ExternalOutcome, VmError> {
        const WHAT: &str = "HostInteract::equip_weapon_effects";
        off_only(vm, WHAT)?;
        check_resident(vm, weapon, WHAT)?;
        require_subclass(vm, weapon, WILLOW_WEAPON_CLASS, WHAT)?;
        let before = Counters::read(vm);
        ow_inventory::equip::apply_weapon_external_effects(vm, weapon)
            .map_err(|e| after_counted_writes(vm, before, e))
    }

    // -----------------------------------------------------------------------------------------------------------
    // Link 9: Action skill / Phaselock targeting and cast
    // -----------------------------------------------------------------------------------------------------------

    /// Read-only, load-free Phaselock target selector over `candidates` in `ParityMode::Off`.
    ///
    /// Projects each live, resident, non-dead `Engine.Pawn` into view space via [`crate::frame::rotator_axes`], tests
    /// H4 [`CollisionWorld`] line of sight (host stand-in, UNVERIFIED in game), and delegates scoring and selection to
    /// [`ow_skills::phaselock::pick_target`] and [`ow_skills::phaselock::score`].
    pub fn select_phaselock_target(
        &self,
        vm: &Vm,
        pose: AimPose,
        candidates: &[PhaselockCandidate],
    ) -> Result<Option<PhaselockTargetPick>, VmError> {
        const WHAT: &str = "HostInteract::select_phaselock_target";
        off_only(vm, WHAT)?;
        pose.validate().map_err(|e| bad(WHAT, e.to_string()))?;
        let [forward, right, up] = pose.axes();
        let tan_half_fov = tan_f64((self.vertical_fov_deg * 0.5).to_radians());
        if !(tan_half_fov.is_finite() && tan_half_fov > 0.0) {
            return Err(bad(WHAT, "invalid vertical FOV tangent"));
        }

        let mut projected: Vec<PhaselockAimCandidate> = Vec::with_capacity(candidates.len());
        let mut pawns: Vec<ObjRef> = Vec::with_capacity(candidates.len());

        for cand in candidates {
            if !(cand.radius.is_finite() && cand.radius > 0.0 && cand.center_z_offset.is_finite()) {
                return Err(bad(WHAT, "candidate radius must be finite > 0 and center_z_offset must be finite"));
            }
            check_resident(vm, cand.pawn, WHAT)?;
            require_subclass(vm, cand.pawn, PAWN_CLASS, WHAT)?;
            if read_strict_bool_opt(vm, cand.pawn, "bDeleteMe", WHAT)?.unwrap_or(false)
                || read_strict_bool_opt(vm, cand.pawn, "bIsDead", WHAT)?.unwrap_or(false)
            {
                continue;
            }
            let loc_f32 = read_strict_vector_required(vm, cand.pawn, "Location", WHAT)?;
            let target_pt = [
                f64::from(loc_f32[0]),
                f64::from(loc_f32[1]),
                f64::from(loc_f32[2]) + cand.center_z_offset,
            ];
            let to = sub(target_pt, pose.eye);
            let depth = dot(to, forward);
            let in_front = depth > 0.0;
            let (x, y) = if in_front {
                let denom = depth * tan_half_fov;
                (dot(to, right) / denom, dot(to, up) / denom)
            } else {
                (0.0, 0.0)
            };
            let los = if in_front {
                let hit = self.collision.trace(&RAY_SHAPE, pose.eye, target_pt);
                !hit.blocked() && !hit.start_solid
            } else {
                false
            };
            projected.push(PhaselockAimCandidate::new(in_front, x, y, depth, cand.radius, los));
            pawns.push(cand.pawn);
        }

        let Some(best_idx) = phaselock::pick_target(&self.phaselock_auto_aim, &projected, tan_half_fov) else {
            return Ok(None);
        };
        let scored = phaselock::score(&self.phaselock_auto_aim, &projected[best_idx], tan_half_fov);
        Ok(Some(PhaselockTargetPick {
            pawn: pawns[best_idx],
            score: scored.score,
            depth: projected[best_idx].depth,
            within_world_space_radius: scored.within_world_space_radius,
        }))
    }

    /// Invokes Phaselock (`LiftActionSkill.OnActionSkillStarted` or `WillowPlayerController.ServerStartActionSkill` /
    /// `StartActionSkill`) after write-free and load-free preflight in `ParityMode::Off`, returning typed cast state.
    pub fn cast_phaselock(
        &self,
        vm: &mut Vm,
        req: &PhaselockCastRequest,
    ) -> Result<PhaselockCastOutcome, VmError> {
        const WHAT: &str = "HostInteract::cast_phaselock";
        off_only(vm, WHAT)?;
        check_resident(vm, req.controller, WHAT)?;
        require_subclass(vm, req.controller, CONTROLLER_CLASS, WHAT)?;
        check_resident(vm, req.pawn, WHAT)?;
        require_subclass(vm, req.pawn, PAWN_CLASS, WHAT)?;
        if let Some(target) = req.target {
            check_resident(vm, target, WHAT)?;
            require_subclass(vm, target, ACTOR_CLASS, WHAT)?;
        }

        let cooldown_pool = match req.cooldown_pool {
            Some(pool) => Some(pool),
            None => read_strict_object_opt(vm, req.controller, "ActionSkillCooldownPool", WHAT)?,
        };
        if let Some(pool) = cooldown_pool {
            check_resident(vm, pool, WHAT)?;
            let current = read_strict_float_required(vm, pool, "CurrentValue", WHAT)?;
            let max = read_strict_float_required(vm, pool, "MaxValue", WHAT)?;
            let (on_cooldown, _) = action_skill::oracle::cooldown_flags(current, max);
            if req.respect_cooldown && on_cooldown {
                return Ok(PhaselockCastOutcome::OnCooldown { remaining: current, max });
            }
        }

        let (receiver, func, args, skill_ref) = match req.entry {
            PhaselockEntry::LiftActionSkill { skill } => {
                check_resident(vm, skill, WHAT)?;
                require_subclass(vm, skill, LIFT_ACTION_SKILL_CLASS, WHAT)?;
                let f = resolve_loaded_method(vm, skill, "OnActionSkillStarted", WHAT)?;
                let args = prepare_checked_args(
                    vm,
                    f,
                    &[
                        Value::Object(Some(req.pawn)),
                        Value::Object(Some(req.controller)),
                        Value::Object(req.target),
                    ],
                    WHAT,
                )?;
                (skill, f, args, Some(skill))
            }
            PhaselockEntry::StartActionSkill { skill } => {
                if let Some(s) = skill {
                    check_resident(vm, s, WHAT)?;
                    require_subclass(vm, s, ACTION_SKILL_CLASS, WHAT)?;
                }
                let (f, given) = if let Some(f) = resolve_loaded_method_opt(vm, req.controller, "ServerStartActionSkill", WHAT)? {
                    let count = vm.function(f).map_or(0, |d| d.params.len());
                    let g = if count == 0 { Vec::new() } else { vec![Value::Object(req.target)] };
                    (f, g)
                } else {
                    let f = resolve_loaded_method(vm, req.controller, "StartActionSkill", WHAT)?;
                    (f, Vec::new())
                };
                let args = prepare_checked_args(vm, f, &given, WHAT)?;
                (req.controller, f, args, skill)
            }
        };

        let before = Counters::read(vm);
        vm.call(func, Some(receiver), args)
            .map_err(|e| after_counted_writes(vm, before, e))?;

        let state = read_phaselock_cast_state(vm, skill_ref, req.target, cooldown_pool, WHAT)
            .map_err(|e| after_counted_writes(vm, before, e))?;
        Ok(PhaselockCastOutcome::Cast(state))
    }

    /// Advances an action-skill cooldown pool by `dt` seconds through [`ow_skills::action_skill::drain`] in
    /// `ParityMode::Off` after write-free preflight.
    pub fn drain_phaselock_cooldown(&self, vm: &mut Vm, pool: ObjRef, dt: f32) -> Result<Drained, VmError> {
        const WHAT: &str = "HostInteract::drain_phaselock_cooldown";
        off_only(vm, WHAT)?;
        if !(dt.is_finite() && dt >= 0.0) {
            return Err(bad(WHAT, format!("cooldown drain dt must be finite and >= 0, got {dt}")));
        }
        check_resident(vm, pool, WHAT)?;
        let before = Counters::read(vm);
        action_skill::drain(vm, pool, dt).map_err(|e| after_counted_writes(vm, before, e))
    }

    // -----------------------------------------------------------------------------------------------------------
    // Links 10 to 12: Interactive objects & mission triggers
    // -----------------------------------------------------------------------------------------------------------

    /// Read-only, load-free usable interactive-object selection along the view ray in `ParityMode::Off`.
    ///
    /// Intersects the interaction ray (length [`HostInteract::interaction_distance`]) against H4 [`CollisionWorld`]
    /// static geometry and each candidate [`InteractiveTarget`], orders hits nearest first (wall wins exact ties,
    /// earlier slice entry wins target ties), and delegates selection to [`ow_mission::interactive::choose_usable`].
    ///
    /// UNVERIFIED in the running game (cylinder/capsule bounds and H4 static-brush ray occlusion are host stand-ins).
    pub fn select_usable_interactive(
        &self,
        vm: &Vm,
        pose: AimPose,
        targets: &[InteractiveTarget],
        gate_open: bool,
    ) -> Result<InteractiveSelection, VmError> {
        const WHAT: &str = "HostInteract::select_usable_interactive";
        off_only(vm, WHAT)?;
        pose.validate().map_err(|e| bad(WHAT, e.to_string()))?;
        let dir = pose.forward();
        let range = f64::from(self.interaction_distance);

        // Validate every target upfront before assembling hits (strict validation even when gate_open == false).
        let mut target_info: Vec<(ObjRef, bool, bool)> = Vec::with_capacity(targets.len());
        for t in targets {
            if !is_finite(t.location) {
                return Err(bad(WHAT, "interactive target location must be finite"));
            }
            validate_shape(t.shape, WHAT)?;
            check_resident(vm, t.actor, WHAT)?;
            require_subclass(vm, t.actor, ACTOR_CLASS, WHAT)?;
            let skipped = read_strict_bool_opt(vm, t.actor, "bDeleteMe", WHAT)?.unwrap_or(false);
            let object_primary = read_interactive_primary_usable(vm, t.actor, WHAT)?;
            target_info.push((t.actor, skipped, object_primary));
        }

        if !gate_open {
            return Ok(InteractiveSelection {
                usable: None,
                trade_proxy: None,
                distance: None,
            });
        }

        #[derive(Clone, Copy)]
        struct RayHit {
            distance: f64,
            is_wall: bool,
            order: usize,
            actor: Option<ObjRef>,
            use_hit: UseHit,
        }

        let mut raw_hits: Vec<RayHit> = Vec::with_capacity(targets.len() + 1);
        let wall_trace = self.collision.trace(&RAY_SHAPE, pose.eye, add(pose.eye, scale(dir, range)));
        if wall_trace.blocked() || wall_trace.start_solid {
            let wall_dist = if wall_trace.start_solid { 0.0 } else { wall_trace.fraction * range };
            let mut use_hit = UseHit::default();
            use_hit.blocks = true;
            raw_hits.push(RayHit {
                distance: wall_dist,
                is_wall: true,
                order: 0,
                actor: None,
                use_hit,
            });
        }

        for (idx, (t, &(actor, skipped, object_primary))) in targets.iter().zip(&target_info).enumerate() {
            if let Some((dist, _, _)) = ray_intersect_shape(pose.eye, dir, range, t.location, t.shape) {
                let usable = if t.is_trade_proxy {
                    None
                } else {
                    Some(Usability::new(t.component_primary, object_primary))
                };
                let mut use_hit = UseHit::default();
                use_hit.skipped = skipped;
                use_hit.usable = usable;
                use_hit.trade_proxy = t.is_trade_proxy;
                use_hit.blocks = t.blocks;
                raw_hits.push(RayHit {
                    distance: dist,
                    is_wall: false,
                    order: idx + 1,
                    actor: Some(actor),
                    use_hit,
                });
            }
        }

        // Deterministic sort: nearest first; wall wins exact distance ties; earlier slice entry wins actor ties.
        raw_hits.sort_by(|a, b| {
            a.distance
                .total_cmp(&b.distance)
                .then_with(|| b.is_wall.cmp(&a.is_wall))
                .then_with(|| a.order.cmp(&b.order))
        });

        let hits: Vec<UseHit> = raw_hits.iter().map(|h| h.use_hit).collect();
        let choice = choose_usable(&hits, true);
        let usable = choice.usable.and_then(|i| raw_hits[i].actor);
        let distance = choice.usable.map(|i| raw_hits[i].distance);
        let trade_proxy = choice.trade_proxy.and_then(|i| raw_hits[i].actor);
        Ok(InteractiveSelection { usable, trade_proxy, distance })
    }

    /// Invokes `IUsable.UseObject(Pawn User, PrimitiveComponent UsedComponent, EUsabilityType UsedType)` (or
    /// compatible 0/1/2-parameter synthetic signatures) on an interactive actor (such as a `WillowInteractiveObject`
    /// or `WillowAIPawn` mission giver) after write-free and load-free preflight in `ParityMode::Off`.
    ///
    /// Resolves `User` from `controller.Pawn` (checked live, resident, and `Engine.Pawn`) when parameter 0 expects a
    /// `Pawn` subclass, and passes `controller` when parameter 0 expects a `Controller` subclass. For the 3-parameter
    /// `IUsable.UseObject` signature, passes `(user, None, use_type)`.
    pub fn use_interactive_object(
        &self,
        vm: &mut Vm,
        controller: ObjRef,
        interactive: ObjRef,
        use_type: u8,
    ) -> Result<InteractiveUseOutcome, VmError> {
        const WHAT: &str = "HostInteract::use_interactive_object";
        off_only(vm, WHAT)?;
        if use_type != UT_PRIMARY && use_type != UT_SECONDARY {
            return Err(bad(WHAT, format!("invalid usability type {use_type} (expected UT_PRIMARY or UT_SECONDARY)")));
        }
        check_resident(vm, controller, WHAT)?;
        require_subclass(vm, controller, CONTROLLER_CLASS, WHAT)?;
        check_resident(vm, interactive, WHAT)?;
        require_subclass(vm, interactive, ACTOR_CLASS, WHAT)?;
        if read_strict_bool_opt(vm, interactive, "bDeleteMe", WHAT)?.unwrap_or(false) {
            return Err(bad(WHAT, "interactive object is marked bDeleteMe"));
        }

        let f = resolve_loaded_method(vm, interactive, "UseObject", WHAT)?;
        let params: Vec<PropKind> = vm
            .function(f)
            .ok_or_else(|| bad(WHAT, "UseObject function metadata missing"))?
            .params
            .iter()
            .map(|p| p.kind.clone())
            .collect();

        let resolve_user = |kind: &PropKind| -> Result<ObjRef, VmError> {
            let PropKind::Object { class: param_cls } = *kind else {
                return Err(bad(WHAT, "UseObject parameter 0 is not declared as an object"));
            };
            let pawn_base = vm.space.classes.by_path(PAWN_CLASS);
            let ctrl_base = vm.space.classes.by_path(CONTROLLER_CLASS);
            if pawn_base.is_some_and(|pb| vm.space.classes.is_child_of(param_cls, pb)) {
                let pawn = read_strict_object_opt(vm, controller, "Pawn", WHAT)?
                    .ok_or_else(|| bad(WHAT, "controller has no Pawn for UseObject(Pawn, ...)"))?;
                check_resident(vm, pawn, WHAT)?;
                require_subclass(vm, pawn, PAWN_CLASS, WHAT)?;
                Ok(pawn)
            } else if ctrl_base.is_some_and(|cb| vm.space.classes.is_child_of(param_cls, cb)) {
                Ok(controller)
            } else {
                Err(bad(
                    WHAT,
                    format!("UseObject parameter 0 must expect {PAWN_CLASS} or {CONTROLLER_CLASS}"),
                ))
            }
        };

        let given: Vec<Value> = match params.as_slice() {
            [] => Vec::new(),
            [p0] => vec![Value::Object(Some(resolve_user(p0)?))],
            [p0, p1] => {
                let user = resolve_user(p0)?;
                match p1 {
                    PropKind::Byte { .. } => vec![Value::Object(Some(user)), Value::Byte(use_type)],
                    PropKind::Object { .. } | PropKind::Interface { .. } => {
                        vec![Value::Object(Some(user)), Value::Object(None)]
                    }
                    _ => return Err(bad(WHAT, "UseObject parameter 1 must be a byte or component object")),
                }
            }
            [p0, p1, p2, ..] => {
                let user = resolve_user(p0)?;
                if !matches!(p1, PropKind::Object { .. } | PropKind::Interface { .. }) {
                    return Err(bad(WHAT, "UseObject parameter 1 must be a UsedComponent object"));
                }
                if !matches!(p2, PropKind::Byte { .. }) {
                    return Err(bad(WHAT, "UseObject parameter 2 must be an EUsabilityType byte"));
                }
                vec![Value::Object(Some(user)), Value::Object(None), Value::Byte(use_type)]
            }
        };
        let args = prepare_checked_args(vm, f, &given, WHAT)?;

        let before = Counters::read(vm);
        let ret = vm
            .call(f, Some(interactive), args)
            .map_err(|e| after_counted_writes(vm, before, e))?
            .ret;
        let used = match ret {
            Value::Bool(b) => b,
            Value::None => true,
            other => {
                return Err(after_counted_writes(
                    vm,
                    before,
                    bad(WHAT, format!("UseObject returned {}, expected bool or void", other.kind_name())),
                ));
            }
        };
        Ok(InteractiveUseOutcome { target: interactive, use_type, used })
    }

    /// Accepts a mission through [`ow_mission::tracker::MissionSystem`] in `ParityMode::Off` after write-free
    /// preflight (`can_start`).
    pub fn accept_mission(
        &self,
        vm: &mut Vm,
        mission: &MissionSystem,
        completed: &DetSet<String>,
    ) -> Result<MissionActionOutcome, MissionError> {
        const WHAT: &str = "HostInteract::accept_mission";
        off_only_mission(vm, WHAT)?;
        if !mission.can_start(completed, vm)? {
            return Ok(MissionActionOutcome {
                changed: false,
                status: mission.status(),
                active_set: mission.active_set(),
                effects: Vec::new(),
            });
        }
        let before = Counters::read(vm);
        let changed = mission
            .accept(vm, completed)
            .map_err(|e| mark_mission_after_writes(vm, before, e))?;
        Ok(MissionActionOutcome {
            changed,
            status: mission.status(),
            active_set: mission.active_set(),
            effects: mission.drain(),
        })
    }

    /// Advances an objective on [`ow_mission::tracker::MissionSystem`] in `ParityMode::Off` after write-free
    /// preflight.
    pub fn advance_mission_objective(
        &self,
        vm: &mut Vm,
        mission: &MissionSystem,
        objective: &str,
        bit: i32,
    ) -> Result<MissionActionOutcome, MissionError> {
        const WHAT: &str = "HostInteract::advance_mission_objective";
        off_only_mission(vm, WHAT)?;
        if objective.trim().is_empty() {
            return Err(MissionError::Data("HostInteract::advance_mission_objective: objective name is empty".into()));
        }
        if mission.status() != Status::Active {
            return Ok(MissionActionOutcome {
                changed: false,
                status: mission.status(),
                active_set: mission.active_set(),
                effects: Vec::new(),
            });
        }
        let before = Counters::read(vm);
        let changed = mission
            .update_objective(vm, objective, bit)
            .map_err(|e| mark_mission_after_writes(vm, before, e))?;
        Ok(MissionActionOutcome {
            changed,
            status: mission.status(),
            active_set: mission.active_set(),
            effects: mission.drain(),
        })
    }

    /// Turns in a ready mission through [`ow_mission::tracker::MissionSystem`] in `ParityMode::Off` after write-free
    /// preflight (`can_end`).
    pub fn turn_in_mission(
        &self,
        vm: &mut Vm,
        mission: &MissionSystem,
    ) -> Result<MissionActionOutcome, MissionError> {
        const WHAT: &str = "HostInteract::turn_in_mission";
        off_only_mission(vm, WHAT)?;
        if !mission.can_end() {
            return Ok(MissionActionOutcome {
                changed: false,
                status: mission.status(),
                active_set: mission.active_set(),
                effects: Vec::new(),
            });
        }
        let before = Counters::read(vm);
        let changed = mission
            .turn_in_mission(vm)
            .map_err(|e| mark_mission_after_writes(vm, before, e))?;
        Ok(MissionActionOutcome {
            changed,
            status: mission.status(),
            active_set: mission.active_set(),
            effects: mission.drain(),
        })
    }

    /// Ticks [`ow_mission::tracker::MissionSystem`] by `dt` seconds in `ParityMode::Off` after validating finite
    /// non-negative `dt`.
    pub fn tick_mission(
        &self,
        vm: &mut Vm,
        mission: &MissionSystem,
        dt: f64,
    ) -> Result<MissionActionOutcome, MissionError> {
        const WHAT: &str = "HostInteract::tick_mission";
        off_only_mission(vm, WHAT)?;
        if !(dt.is_finite() && dt >= 0.0) {
            return Err(MissionError::Data(format!(
                "HostInteract::tick_mission: dt must be finite and >= 0, got {dt}"
            )));
        }
        let before = Counters::read(vm);
        mission
            .tick(vm, dt)
            .map_err(|e| mark_mission_after_writes(vm, before, e))?;
        Ok(MissionActionOutcome {
            changed: true,
            status: mission.status(),
            active_set: mission.active_set(),
            effects: mission.drain(),
        })
    }

    /// Host trigger helper for [`ow_mission::slice::FireMissionSlice`] (Links 10 to 12) in `ParityMode::Off`.
    pub fn interact_fire_mission(
        &self,
        vm: &mut Vm,
        slice: &FireMissionSlice,
        action: FireMissionAction<'_>,
    ) -> Result<FireMissionOutcome, MissionError> {
        const WHAT: &str = "HostInteract::interact_fire_mission";
        off_only_mission(vm, WHAT)?;
        if let FireMissionAction::Tick { seconds } = action
            && !(seconds.is_finite() && seconds >= 0.0)
        {
            return Err(MissionError::Data(format!(
                "HostInteract::interact_fire_mission: tick seconds must be finite and >= 0, got {seconds}"
            )));
        }
        let before = Counters::read(vm);
        let changed = match action {
            FireMissionAction::UseGiver { completed } => slice
                .use_marcus(vm, completed)
                .map(|u| u.interface_opened || !u.cascade.is_empty()),
            FireMissionAction::Accept { completed } => slice.accept(vm, completed),
            FireMissionAction::EnterRange => slice.enter_range(vm),
            FireMissionAction::SpawnDummy => slice.spawn_dummy(vm),
            FireMissionAction::HitDummy { fire } => slice.hit_dummy(vm, fire),
            FireMissionAction::TurnIn => slice.turn_in(vm),
            FireMissionAction::ConfirmReward => slice.confirm_reward(vm),
            FireMissionAction::CloseScreen => slice.close_screen(vm),
            FireMissionAction::Tick { seconds } => slice.tick(vm, seconds).map(|()| true),
        }
        .map_err(|e| mark_mission_after_writes(vm, before, e))?;
        Ok(FireMissionOutcome {
            changed,
            status: slice.mission().status(),
            events: slice.drain(),
        })
    }

    /// Convenience wrapper exposing [`interactive::query_cost`] under `ParityMode::Off` preflight.
    pub fn query_interactive_cost(
        &self,
        vm: &mut Vm,
        interactive: ObjRef,
        use_type: u8,
    ) -> Result<Option<interactive::UseCost>, VmError> {
        const WHAT: &str = "HostInteract::query_interactive_cost";
        off_only(vm, WHAT)?;
        if use_type != UT_PRIMARY && use_type != UT_SECONDARY {
            return Err(bad(WHAT, format!("invalid usability type {use_type}")));
        }
        check_resident(vm, interactive, WHAT)?;
        let before = Counters::read(vm);
        interactive::query_cost(vm, interactive, use_type).map_err(|e| after_counted_writes(vm, before, e))
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Internal helpers
// ---------------------------------------------------------------------------------------------------------------

fn validate_shape(shape: Shape, what: &str) -> Result<(), VmError> {
    match shape {
        Shape::Cylinder { radius, half_height } | Shape::Capsule { radius, half_height } => {
            if !(radius.is_finite() && half_height.is_finite() && radius > 0.0 && half_height > 0.0) {
                return Err(bad(what, "target shape radius and half_height must be finite and > 0"));
            }
            Ok(())
        }
        _ => Err(bad(what, "unsupported interactive target shape")),
    }
}

fn read_phaselock_cast_state(
    vm: &Vm,
    skill: Option<ObjRef>,
    requested_target: Option<ObjRef>,
    cooldown_pool: Option<ObjRef>,
    what: &str,
) -> Result<PhaselockCastState, VmError> {
    let (active_target, state_name, duration_seconds) = if let Some(s) = skill {
        check_resident(vm, s, what)?;
        let active = read_strict_object_opt(vm, s, "LiftedPawn", what)?;
        let state = read_strict_enum_name_opt(vm, s, "CurrentState", what)?;
        let dur = read_strict_float_opt(vm, s, "SkillDuration", what)?;
        (active, state, dur)
    } else {
        (None, None, None)
    };
    let (cooldown_remaining, cooldown_max) = if let Some(pool) = cooldown_pool {
        check_resident(vm, pool, what)?;
        let cur = read_strict_float_opt(vm, pool, "CurrentValue", what)?;
        let max = read_strict_float_opt(vm, pool, "MaxValue", what)?;
        (cur, max)
    } else {
        (None, None)
    };
    let target_ok = match (active_target, requested_target) {
        (Some(a), Some(t)) => a == t,
        (Some(_), None) => true,
        (None, _) => false,
    };
    let state_ok = match state_name.as_deref() {
        Some(name) => name.eq_ignore_ascii_case(PHASELOCK_LIFTED_STATE),
        None => true,
    };
    Ok(PhaselockCastState {
        skill,
        active_target,
        state_name,
        lifted: target_ok && state_ok,
        duration_seconds,
        cooldown_remaining,
        cooldown_max,
    })
}

fn inventory_chain_contains(vm: &Vm, pawn: ObjRef, target_item: ObjRef, what: &str) -> Result<bool, VmError> {
    let Some(mgr) = read_strict_object_opt(vm, pawn, "InvManager", what)? else {
        return Ok(false);
    };
    check_resident(vm, mgr, what)?;
    let mut cursor = read_strict_object_opt(vm, mgr, "InventoryChain", what)?;
    let mut seen: DetSet<ObjRef> = DetSet::new();
    while let Some(entry) = cursor {
        if !seen.insert(entry) {
            return Err(bad(what, "InvManager.InventoryChain contains a cycle"));
        }
        if seen.len() > ow_inventory::manager::MAX_CHAIN {
            return Err(bad(
                what,
                format!("InvManager.InventoryChain exceeds {} entries", ow_inventory::manager::MAX_CHAIN),
            ));
        }
        if entry == target_item {
            return Ok(true);
        }
        check_resident(vm, entry, what)?;
        cursor = read_strict_object_opt(vm, entry, "Inventory", what)?;
    }
    Ok(false)
}

fn f32_dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn f32_len(a: [f32; 3]) -> f32 {
    sqrt_f64(f64::from(f32_dot(a, a))) as f32
}

fn f32_unit_or_as_is(a: [f32; 3]) -> [f32; 3] {
    let sq = f32_dot(a, a);
    if sq > 1e-8 {
        let inv = 1.0 / (sqrt_f64(f64::from(sq)) as f32);
        [a[0] * inv, a[1] * inv, a[2] * inv]
    } else {
        a
    }
}

fn f32_cosine(unit_look: [f32; 3], to: [f32; 3]) -> f32 {
    f32_dot(unit_look, f32_unit_or_as_is(to))
}

/// Ensures `class` exists in the class table read-only; helper used by tests and diagnostics.
#[allow(dead_code)]
fn has_class(vm: &Vm, path: &str) -> Option<ClassId> {
    vm.space.classes.by_path(path)
}
