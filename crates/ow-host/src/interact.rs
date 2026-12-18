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
use std::path::{Path, PathBuf};
use std::rc::Rc;

use ow_core::num::{cos_f64, sin_f64, sqrt_f64, tan_f64};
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
use ow_object::prefix::PropertyPrefix;
use ow_object::value::Value;
use ow_package::package::Package;
use ow_package::props::{self, NoArrayTypes, PropEntry, PropValue};
use ow_package::tables::RF_TEMPLATE_MASK;
use ow_skills::action_skill::{self, Drained};
use ow_skills::phaselock::{self, AutoAim, Candidate as PhaselockAimCandidate};
use ow_vm::api::Vm;
use ow_vm::error::VmError;
use ow_world::pools::{Counters, after_counted_writes};

use crate::frame::{direction_to_rotator, normalize_axis, rotator_axes};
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

// ---------------------------------------------------------------------------------------------------------------
// Lane WD2: Interactive Loot Chests, Ammo Crates & Lockers with Open State & 3D Loot Spawning
//
// AI-assisted (Antigravity / Gemini 4 Neon).
//
// **UNVERIFIED host stand-in scope (AGENTS.md rules 4 & 7):**
// - Container extraction reads `Location`, `Rotation`, `bHidden`, `PopulationDef`, `InteractiveObjectDefinition`,
//   `BalanceDefinitionState`/`BalanceDefinition`, and `StaticMeshComponent`/`SkeletalMeshComponent` via documented
//   `ow_object::prefix::PropertyPrefix` offsets (`PlacedActor = 26`, `Ordinary = 4`, `Component = 8`) directly from
//   `ow_package::package::Package` exports.
// - Name-pattern classification into [`LootContainerKind`], lid open animation durations (`0.55 s` weapon chests,
//   `0.35 s` ammo crates & lockers, etc.), aim-cone half-angle threshold (`cos >= 0.78`), fallback container
//   placement, and deterministic pop-out 3D drop tables/velocities are clean-room host stand-ins and remain
//   **UNVERIFIED** in the running game.
// ---------------------------------------------------------------------------------------------------------------

/// Minimum forward-cone cosine for [`LootContainerRegistry::nearest_closed_in_range`] (~38.7 deg half-angle;
/// **UNVERIFIED** host stand-in).
pub const LOOT_CONTAINER_AIM_CONE_MIN_DOT: f32 = 0.78;

/// Vertical aim center offset (uu) above a container's floor origin when testing player aim rays/cones
/// (**UNVERIFIED** host stand-in).
const LOOT_CONTAINER_AIM_CENTER_Z_UU: f32 = 24.0;

/// Category of a map-extracted interactive loot container (Lane WD2 / WF5; **UNVERIFIED** host classification).
///
/// Sanctuary `WillowInteractiveObject` / `InteractiveObjectDefinition` mapping:
/// - `CardboardBox`: CardboardBox / SmallBox / Mailbox
/// - `AmmoCrate`: AmmoBox / AmmoCrate / BanditCooler
/// - `MoneyBox`: StrongBox / Safe / MoneyBox / CashBox / LockBox
/// - `Locker`: StorageLocker / Locker / LaundryMachine / Fridge
/// - `GoldenChest`: Sanctuary Golden Chest (golden key chest)
/// - `RedWeaponChest`: Red / Dahl / Hyperion / Epic Weapon Chest
/// - `WhiteWeaponChest`: White / Bandit Weapon Chest
/// - `TrashPile`: TrashPile / SkagPile / BullymongPile / Dumpster
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum LootContainerKind {
    RedWeaponChest,
    WhiteWeaponChest,
    GoldenChest,
    AmmoCrate,
    Locker,
    MoneyBox,
    CardboardBox,
    TrashPile,
}

impl LootContainerKind {
    /// Human-readable display name for UI prompts and telemetry.
    pub const fn display_name(&self) -> &'static str {
        match self {
            LootContainerKind::RedWeaponChest => "Red Weapon Chest",
            LootContainerKind::WhiteWeaponChest => "White Weapon Chest",
            LootContainerKind::GoldenChest => "Golden Chest",
            LootContainerKind::AmmoCrate => "Ammo Crate",
            LootContainerKind::Locker => "Locker",
            LootContainerKind::MoneyBox => "Money Box",
            LootContainerKind::CardboardBox => "Cardboard Box",
            LootContainerKind::TrashPile => "Trash Pile",
        }
    }

    /// Player-facing interact prompt shown when aiming at a closed container (**UNVERIFIED** host wording).
    pub const fn open_prompt(&self) -> &'static str {
        match self {
            LootContainerKind::RedWeaponChest | LootContainerKind::WhiteWeaponChest => "[E] OPEN WEAPON CHEST",
            LootContainerKind::GoldenChest => "[E] OPEN GOLDEN CHEST",
            LootContainerKind::AmmoCrate => "[E] OPEN AMMO CRATE",
            LootContainerKind::Locker => "[E] OPEN LOCKER",
            LootContainerKind::MoneyBox => "[E] OPEN MONEY BOX",
            LootContainerKind::CardboardBox => "[E] OPEN CARDBOARD BOX",
            LootContainerKind::TrashPile => "[E] OPEN TRASH PILE",
        }
    }

    /// Lid/door open animation duration in seconds (**UNVERIFIED** host stand-in).
    pub const fn open_duration_s(&self) -> f32 {
        match self {
            LootContainerKind::GoldenChest => 0.70,
            LootContainerKind::RedWeaponChest | LootContainerKind::WhiteWeaponChest => 0.55,
            LootContainerKind::AmmoCrate | LootContainerKind::Locker => 0.35,
            LootContainerKind::MoneyBox => 0.30,
            LootContainerKind::CardboardBox => 0.25,
            LootContainerKind::TrashPile => 0.20,
        }
    }

    /// Maximum lid/door swing angle in radians when fully open (**UNVERIFIED** host stand-in).
    pub const fn max_lid_pitch_rad(&self) -> f32 {
        match self {
            // 125 deg cardboard flap fold-back
            LootContainerKind::CardboardBox => 2.181_661_6,
            // 95 deg ammo box hinged top lid
            LootContainerKind::AmmoCrate => 1.658_062_8,
            // 90 deg strongbox / money box upright lid
            LootContainerKind::MoneyBox => 1.570_796_4,
            // 115 deg storage locker door swing
            LootContainerKind::Locker => 2.007_128_7,
            // 110 deg ornate Sanctuary Golden Chest wide opening
            LootContainerKind::GoldenChest => 1.919_862_2,
            // 105 deg red weapon chest lid swing
            LootContainerKind::RedWeaponChest => 1.832_595_7,
            // 100 deg white weapon chest lid swing
            LootContainerKind::WhiteWeaponChest => 1.745_329_3,
            // 35 deg rummaged pile top tilt
            LootContainerKind::TrashPile => 0.610_865_24,
        }
    }

    /// Emissive interior/trim glow intensity in `0.0..=1.0` at eased `lid_open_frac`
    /// (nonzero for Golden/Red/White chests; **UNVERIFIED** host stand-in).
    pub fn glow_intensity_at(&self, lid_open_frac: f32) -> f32 {
        let f = if lid_open_frac.is_finite() {
            lid_open_frac.clamp(0.0, 1.0)
        } else {
            0.0
        };
        match self {
            LootContainerKind::GoldenChest => (0.35 + 0.65 * f).clamp(0.0, 1.0),
            LootContainerKind::RedWeaponChest => (0.20 + 0.65 * f).clamp(0.0, 1.0),
            LootContainerKind::WhiteWeaponChest => (0.10 + 0.40 * f).clamp(0.0, 1.0),
            LootContainerKind::AmmoCrate
            | LootContainerKind::Locker
            | LootContainerKind::MoneyBox
            | LootContainerKind::CardboardBox
            | LootContainerKind::TrashPile => 0.0,
        }
    }

    /// Vertical pop-out spawn offset (uu) above the container's world origin (**UNVERIFIED** host stand-in).
    const fn pop_origin_z_offset(&self) -> f32 {
        match self {
            LootContainerKind::GoldenChest => 42.0,
            LootContainerKind::RedWeaponChest | LootContainerKind::WhiteWeaponChest => 38.0,
            LootContainerKind::Locker => 56.0,
            LootContainerKind::AmmoCrate => 28.0,
            LootContainerKind::MoneyBox => 26.0,
            LootContainerKind::CardboardBox => 24.0,
            LootContainerKind::TrashPile => 20.0,
        }
    }
}

/// Lifecycle state of an interactive [`LootContainer`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LootContainerOpenState {
    Closed,
    /// Actively opening; payload is elapsed opening time in seconds (`0.0..open_duration_s`) stepped by
    /// [`LootContainerRegistry::step`].
    Opening(f32),
    /// Actively opening since world-clock timestamp `started_s` (seconds), evaluated smoothly against `now_s`
    /// via [`LootContainer::lid_open_fraction`] (**UNVERIFIED** host stand-in).
    OpeningSince(f64),
    Open,
}

/// Alias for [`LootContainerOpenState`].
pub type LootContainerState = LootContainerOpenState;

/// Cooked Borderlands 2 skeletal loot container mesh archetype (**UNVERIFIED** host mapping).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LootContainerMeshHint {
    BullymongPile,
    CardboardBox,
    CashBox,
    DahlAmmo,
    Dumpster,
    HyperionAmmo,
    HyperionChest,
    HyperionMinibox,
    HyperionSmallBox,
    Mailbox,
    StorageLocker,
    StrongBox,
    Toilet,
    TreasureChest,
}

impl LootContainerMeshHint {
    /// All supported cooked lootable skeletal archetypes in deterministic order.
    pub const ALL: &'static [LootContainerMeshHint] = &[
        Self::BullymongPile,
        Self::CardboardBox,
        Self::CashBox,
        Self::DahlAmmo,
        Self::Dumpster,
        Self::HyperionAmmo,
        Self::HyperionChest,
        Self::HyperionMinibox,
        Self::HyperionSmallBox,
        Self::Mailbox,
        Self::StorageLocker,
        Self::StrongBox,
        Self::Toilet,
        Self::TreasureChest,
    ];

    /// Candidate cooked `SkeletalMesh` export leaf names for this container archetype.
    pub const fn skeletal_mesh_leaves(self) -> &'static [&'static str] {
        match self {
            Self::BullymongPile => &["Skel_BullymongPile"],
            Self::CardboardBox => &["Skel_CardboardBox"],
            Self::CashBox => &["Skel_CashBox"],
            Self::DahlAmmo => &["Skel_DahlChest_Ammo", "Skel_HyperionAmmoLocker"],
            Self::Dumpster => &["Skel_Dumpster"],
            Self::HyperionAmmo => &["Skel_HyperionAmmoLocker", "Skel_DahlChest_Ammo"],
            Self::HyperionChest => &["Skel_HyperionChest", "Skel_TreasureChest"],
            Self::HyperionMinibox => &["Skel_Hyperion_Misc2", "Skel_CardboardBox"],
            Self::HyperionSmallBox => &["Skel_HyperionMiscLocker", "Skel_StorageLocker"],
            Self::Mailbox => &["Skel_Mailbox"],
            Self::StorageLocker => &["Skel_StorageLocker", "Skel_HyperionMiscLocker"],
            Self::StrongBox => &["Skel_StrongBox", "Skel_CashBox"],
            Self::Toilet => &["Skel_Toilet"],
            Self::TreasureChest => &["Skel_TreasureChest", "Skel_HyperionChest"],
        }
    }

    /// Candidate cooked `AnimSet` export leaf names for this container archetype.
    pub const fn anim_set_leaves(self) -> &'static [&'static str] {
        match self {
            Self::BullymongPile => &["Anim_BullymongPile"],
            Self::CardboardBox => &["Anim_CardboardBox"],
            Self::CashBox => &["Anim_CashBox"],
            Self::DahlAmmo => &["Anim_DahlChest_Ammo"],
            Self::Dumpster => &["Anim_Dumpster"],
            Self::HyperionAmmo => &["Anim_HyperionAmmoLocker"],
            Self::HyperionChest => &["Anim_HyperionChest"],
            Self::HyperionMinibox => &["Anim_Hyperion_Misc2"],
            Self::HyperionSmallBox => &["Anim_HyperionMiscLocker"],
            Self::Mailbox => &["Anim_Mailbox"],
            Self::StorageLocker => &["Anim_StorageLocker"],
            Self::StrongBox => &["Anim_StrongBox"],
            Self::Toilet => &["Anim_Toilet"],
            Self::TreasureChest => &["Anim_TreasureChest"],
        }
    }

    /// Returns `true` when this lootable container archetype can be smashed open by melee or
    /// gunfire in addition to `[E]` (e.g. Bullymong piles; **UNVERIFIED** live-game trigger parity).
    pub const fn is_smashable(self) -> bool {
        matches!(self, Self::BullymongPile)
    }

    /// Verified Borderlands 2 Wwise open/smash `AkEvent` name confirmed in `Glacial_P.upk` /
    /// `Glacial_Dynamic.upk` (`UNVERIFIED` live-game attenuation & switch routing).
    pub const fn open_wwise_event(self) -> &'static str {
        match self {
            Self::BullymongPile => "Ak_Play_Obj_BullyMong_Pile_Open",
            Self::CardboardBox => "Ak_Play_Cardboard_Open",
            Self::CashBox | Self::StrongBox | Self::Mailbox => "Ak_Play_Metal_Crate_Open",
            Self::DahlAmmo => "Ak_Play_obj_Chest_Ammo_Open",
            Self::Dumpster => "Ak_Play_Hatch_Open",
            Self::HyperionAmmo => "Ak_Play_Hyperion_AmmoLocker_open",
            Self::HyperionChest => "Ak_Play_HyperionChest_Open",
            Self::HyperionMinibox => "Ak_Play_Hyperion_SmallAmmo_Open",
            Self::HyperionSmallBox => "Ak_Play_Hyperion_Misc_Locker_Open",
            Self::StorageLocker => "Ak_Play_Locker_Open",
            Self::Toilet => "Ak_Play_Toilet_Open",
            Self::TreasureChest => "Ak_Play_Chest_Open_01",
        }
    }

    /// Returns `true` when `event_name` is one of [`Self::open_wwise_event`]'s per-archetype
    /// container open/smash events (used by the audio coordinator to suppress duplicate generic
    /// `ChestOpen` cues when the 3D spatial event already played).
    pub fn is_container_open_wwise_event(event_name: &str) -> bool {
        matches!(
            event_name,
            "Ak_Play_Obj_BullyMong_Pile_Open"
                | "Ak_Play_Cardboard_Open"
                | "Ak_Play_Metal_Crate_Open"
                | "Ak_Play_obj_Chest_Ammo_Open"
                | "Ak_Play_Hatch_Open"
                | "Ak_Play_Hyperion_AmmoLocker_open"
                | "Ak_Play_HyperionChest_Open"
                | "Ak_Play_Hyperion_SmallAmmo_Open"
                | "Ak_Play_Hyperion_Misc_Locker_Open"
                | "Ak_Play_Locker_Open"
                | "Ak_Play_Toilet_Open"
                | "Ak_Play_Chest_Open_01"
        )
    }

    /// Fallback mesh archetype when only a [`LootContainerKind`] is known.
    pub const fn from_kind(kind: LootContainerKind) -> Self {
        match kind {
            LootContainerKind::CardboardBox => Self::CardboardBox,
            LootContainerKind::AmmoCrate => Self::HyperionAmmo,
            LootContainerKind::MoneyBox => Self::CashBox,
            LootContainerKind::Locker => Self::StorageLocker,
            LootContainerKind::RedWeaponChest | LootContainerKind::GoldenChest => Self::HyperionChest,
            LootContainerKind::WhiteWeaponChest => Self::TreasureChest,
            LootContainerKind::TrashPile => Self::BullymongPile,
        }
    }

    /// Classifies cooked property/path hints into the exact skeletal container archetype.
    pub fn from_hints(hints: &[String], fallback_kind: LootContainerKind) -> Self {
        let mut combined = String::new();
        for h in hints {
            if !combined.is_empty() {
                combined.push(' ');
            }
            combined.push_str(&h.to_ascii_lowercase());
        }
        if combined.contains("bullymong") || combined.contains("bonerfart") || combined.contains("skagpile") {
            Self::BullymongPile
        } else if combined.contains("toilet") || combined.contains("outhouse") {
            Self::Toilet
        } else if combined.contains("dumpster") {
            Self::Dumpster
        } else if combined.contains("mailbox") {
            Self::Mailbox
        } else if combined.contains("cashbox") || combined.contains("cash_box") {
            Self::CashBox
        } else if combined.contains("strongbox") || combined.contains("strong_box") {
            Self::StrongBox
        } else if combined.contains("dahlammo") || combined.contains("dahl_ammo") || combined.contains("dahlchest_ammo") {
            Self::DahlAmmo
        } else if combined.contains("hyperionammo") || combined.contains("hyperion_ammo") {
            Self::HyperionAmmo
        } else if combined.contains("hyperionminibox") || combined.contains("hyperion_misc2") {
            Self::HyperionMinibox
        } else if combined.contains("hyperionsmallbox") || combined.contains("hyperionmisclocker") {
            Self::HyperionSmallBox
        } else if combined.contains("storagelocker") || combined.contains("storage_locker") {
            Self::StorageLocker
        } else if combined.contains("hyperionchest") || combined.contains("redsnow1stchest") || combined.contains("epicchest") {
            Self::HyperionChest
        } else if combined.contains("cardboard") {
            Self::CardboardBox
        } else if combined.contains("treasurechest") {
            Self::TreasureChest
        } else {
            Self::from_kind(fallback_kind)
        }
    }
}

/// Per-frame animated 3D lid/door kinematics and emissive glow update for a [`LootContainer`]
/// (Lane WF5; AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LootContainerTransformUpdate {
    pub id: u32,
    pub kind: LootContainerKind,
    pub mesh_hint: LootContainerMeshHint,
    pub pos: [f32; 3],
    pub yaw_rad: f32,
    /// Smooth ease-out lid open fraction in `0.0..=1.0`.
    pub lid_open_fraction: f32,
    /// Lid/door swing pitch angle in radians (`0.0` closed .. `kind.max_lid_pitch_rad()` open).
    pub lid_pitch_rad: f32,
    /// Emissive interior/trim glow intensity in `0.0..=1.0` (nonzero for Golden/Red/White chests).
    pub glow_intensity: f32,
}

/// Smooth cubic ease-out (`1 - (1 - t)^3`), NaN-safe and clamped to `0.0..=1.0` (**UNVERIFIED** host stand-in).
fn ease_out_cubic(t: f32) -> f32 {
    if !t.is_finite() {
        return 0.0;
    }
    let u = 1.0 - t.clamp(0.0, 1.0);
    (1.0 - u * u * u).clamp(0.0, 1.0)
}

/// Extracted static placement data for one interactive loot container in a map package.
#[derive(Debug, Clone, PartialEq)]
pub struct LootContainerPlacement {
    pub object_path: String,
    pub kind: LootContainerKind,
    pub pos: [f32; 3],
    pub yaw_rad: f32,
}

/// One interactive loot container tracked by [`LootContainerRegistry`].
#[derive(Debug, Clone, PartialEq)]
pub struct LootContainer {
    pub id: u32,
    pub object_path: String,
    pub kind: LootContainerKind,
    pub mesh_hint: LootContainerMeshHint,
    pub pos: [f32; 3],
    pub yaw_rad: f32,
    pub state: LootContainerOpenState,
    pub loot_spawned: bool,
}

impl LootContainer {
    /// True while the container has not yet been opened.
    pub fn is_closed(&self) -> bool {
        matches!(self.state, LootContainerOpenState::Closed)
    }

    /// True once the container has finished opening.
    pub fn is_open(&self) -> bool {
        matches!(self.state, LootContainerOpenState::Open)
    }

    /// Interact prompt shown when aiming at this container.
    pub const fn open_prompt(&self) -> &'static str {
        self.kind.open_prompt()
    }

    /// Linear un-eased open progress in `0.0..=1.0`, NaN-safe and clamped.
    fn raw_open_fraction(&self, now_s: f64) -> f32 {
        match self.state {
            LootContainerOpenState::Closed => 0.0,
            LootContainerOpenState::Open => 1.0,
            LootContainerOpenState::Opening(elapsed_s) => {
                let dur = self.kind.open_duration_s();
                if !elapsed_s.is_finite() || !dur.is_finite() || dur <= 0.0 {
                    0.0
                } else {
                    (elapsed_s / dur).clamp(0.0, 1.0)
                }
            }
            LootContainerOpenState::OpeningSince(started_s) => {
                let dur = f64::from(self.kind.open_duration_s());
                if !now_s.is_finite() || !started_s.is_finite() || !dur.is_finite() || dur <= 0.0 {
                    0.0
                } else {
                    let elapsed = now_s - started_s;
                    if !elapsed.is_finite() || elapsed <= 0.0 {
                        0.0
                    } else {
                        (elapsed / dur).clamp(0.0, 1.0) as f32
                    }
                }
            }
        }
    }

    /// Backwards-compatible linear normalized lid open progress in `0.0..=1.0` (`0.0` closed -> `1.0` open).
    ///
    /// For containers opened via [`LootContainerRegistry::open_container_at`] (`OpeningSince`), prefer
    /// [`Self::lid_open_fraction_at`] with the current world timestamp `now_s`.
    pub fn lid_open_fraction(&self) -> f32 {
        self.raw_open_fraction(0.0)
    }

    /// Smooth ease-out lid/door open progress in `0.0..=1.0` (`0.0` closed -> `1.0` open over
    /// `kind.open_duration_s()`, NaN-safe and clamped; **UNVERIFIED** host stand-in).
    pub fn lid_open_fraction_at(&self, now_s: f64) -> f32 {
        ease_out_cubic(self.raw_open_fraction(now_s))
    }

    /// Smooth lid/door swing angle in radians at world time `now_s` (maps [`LootContainerKind`] to
    /// realistic lid/door swing angles; NaN-safe, **UNVERIFIED** host stand-in).
    pub fn lid_pitch_rad(&self, now_s: f64) -> f32 {
        self.lid_open_fraction_at(now_s) * self.kind.max_lid_pitch_rad()
    }

    /// Emissive interior/trim glow intensity in `0.0..=1.0` at world time `now_s` (nonzero for
    /// Golden/Red/White weapon chests; **UNVERIFIED** host stand-in).
    pub fn glow_intensity(&self, now_s: f64) -> f32 {
        self.kind.glow_intensity_at(self.lid_open_fraction_at(now_s))
    }

    /// Computes a [`LootContainerTransformUpdate`] snapshot for this container at `now_s`.
    pub fn transform_update(&self, now_s: f64) -> LootContainerTransformUpdate {
        let lid_open_fraction = self.lid_open_fraction_at(now_s);
        let lid_pitch_rad = lid_open_fraction * self.kind.max_lid_pitch_rad();
        let glow_intensity = self.kind.glow_intensity_at(lid_open_fraction);
        LootContainerTransformUpdate {
            id: self.id,
            kind: self.kind,
            mesh_hint: self.mesh_hint,
            pos: self.pos,
            yaw_rad: self.yaw_rad,
            lid_open_fraction,
            lid_pitch_rad,
            glow_intensity,
        }
    }

    /// Returns the static placement snapshot for this container.
    pub fn placement(&self) -> LootContainerPlacement {
        LootContainerPlacement {
            object_path: self.object_path.clone(),
            kind: self.kind,
            pos: self.pos,
            yaw_rad: self.yaw_rad,
        }
    }
}

/// Kind of 3D drop popped out of an opened [`LootContainer`] (**UNVERIFIED** host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ContainerDropItemKind {
    AmmoBox,
    GrenadePickup,
    HealthVial,
    MoneyStack(u32),
    EridiumBar(u32),
    RolledWeapon,
    RolledShield,
    RolledGrenadeMod,
}

/// One deterministic 3D pop-out loot drop produced by [`LootContainerRegistry::open_container`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContainerLootDropSpec {
    pub origin: [f32; 3],
    pub velocity: [f32; 3],
    pub item_kind: ContainerDropItemKind,
}

/// Registry of map-extracted interactive loot containers, aim targeting, lid open animation, and deterministic 3D
/// loot drop spawning (Lane WD2; **UNVERIFIED** host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct LootContainerRegistry {
    containers: Vec<LootContainer>,
    next_id: u32,
}

impl Default for LootContainerRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl LootContainerRegistry {
    /// Creates an empty registry with no containers.
    pub fn new() -> Self {
        Self {
            containers: Vec::new(),
            next_id: 1,
        }
    }

    /// Creates a registry from caller-supplied [`LootContainer`] entries (e.g. unit tests or merged multi-sublevel
    /// registries).
    pub fn from_containers(containers: Vec<LootContainer>) -> Self {
        let max_id = containers.iter().map(|c| c.id).max().unwrap_or(0);
        Self {
            containers,
            next_id: max_id.saturating_add(1).max(1),
        }
    }

    /// Creates a registry from [`LootContainerPlacement`] items, assigning sequential deterministic 1-based IDs.
    pub fn from_placements(placements: impl IntoIterator<Item = LootContainerPlacement>) -> Self {
        let mut reg = Self::new();
        for p in placements {
            if !p.pos.iter().all(|c| c.is_finite()) || !p.yaw_rad.is_finite() {
                continue;
            }
            let id = reg.next_id;
            reg.next_id = reg.next_id.saturating_add(1);
            reg.containers.push(LootContainer {
                id,
                object_path: p.object_path.clone(),
                kind: p.kind,
                mesh_hint: LootContainerMeshHint::from_hints(&[p.object_path], p.kind),
                pos: p.pos,
                yaw_rad: p.yaw_rad,
                state: LootContainerOpenState::Closed,
                loot_spawned: false,
            });
        }
        reg
    }

    /// Extracts interactive loot containers from a cooked UE3/BL2 [`Package`] (works on both synthetic packages and
    /// real installed BL2 maps).
    ///
    /// Scans `WillowInteractiveObject` / `InteractiveObject`, `WillowPopulationOpportunityPoint` /
    /// `PopulationOpportunityPoint`, `DynamicSMActor`, and placed `InteractiveObjectBalanceDefinition` exports whose
    /// object path, class, archetype, `PopulationDef`, `InteractiveObjectDefinition`, `BalanceDefinitionState` /
    /// `BalanceDefinition`, or component mesh path match Borderlands 2 loot container patterns, extracting finite
    /// `Location` and `Rotation` via `ow_package::props::read_tagged`.
    ///
    /// **UNVERIFIED** clean-room host classification and extraction heuristic.
    pub fn extract_from_package(pkg: &Package) -> Self {
        let mut reg = Self::new();

        for (zero_idx, entry) in pkg.exports.iter().enumerate() {
            let Ok(export_idx) = i32::try_from(zero_idx + 1) else {
                break;
            };
            if (entry.object_flags & RF_TEMPLATE_MASK) != 0 {
                continue;
            }
            let Ok(object_path) = pkg.path_of(export_idx) else {
                continue;
            };
            if object_path.split('.').any(|seg| seg.starts_with("Default__")) {
                continue;
            }
            let class_path = if entry.class == 0 {
                "Class".to_string()
            } else {
                pkg.path_of(entry.class).unwrap_or_default()
            };
            let Some(actor_kind) = classify_container_export_class(&class_path) else {
                continue;
            };

            let tagged = match actor_kind {
                ContainerExportClass::BalanceDef => {
                    read_export_props(pkg, export_idx, PropertyPrefix::Ordinary, PropertyPrefix::PlacedActor)
                }
                ContainerExportClass::InteractiveOrMesh | ContainerExportClass::OpportunityPoint => {
                    read_export_props(pkg, export_idx, PropertyPrefix::PlacedActor, PropertyPrefix::Ordinary)
                }
            };
            let Some(entries) = tagged else {
                continue;
            };

            // Skip hidden placed actors (opportunity points may carry editor-icon hidden defaults so only skip
            // explicit `bHidden = true` on placed interactive/mesh actors).
            if matches!(actor_kind, ContainerExportClass::InteractiveOrMesh)
                && prop_entry_bool(&entries, "bHidden") == Some(true)
            {
                continue;
            }

            // `InteractiveObjectBalanceDefinition` exports in cooked maps are data assets without world coordinates;
            // only accept them if they explicitly carry a finite `Location` property.
            let location_opt = prop_entry_vec3(&entries, "Location");
            let pos = match (actor_kind, location_opt) {
                (ContainerExportClass::BalanceDef, None) => continue,
                (_, Some(loc)) if loc.iter().all(|c| c.is_finite()) => loc,
                (_, Some(_)) => continue,
                (_, None) => [0.0, 0.0, 0.0],
            };

            let yaw_units = prop_entry_rotator_yaw(&entries, "Rotation").unwrap_or(0);
            let yaw_rad = ue3_yaw_to_radians(yaw_units);
            if !yaw_rad.is_finite() {
                continue;
            }

            let archetype_path = if entry.archetype != 0 {
                pkg.path_of(entry.archetype).ok()
            } else {
                None
            };

            let mut hints: Vec<String> = Vec::with_capacity(8);
            hints.push(object_path.clone());
            hints.push(class_path);
            if let Some(arch) = archetype_path {
                hints.push(arch);
            }
            collect_container_prop_hints(pkg, export_idx, &entries, &mut hints);

            let Some(kind) = classify_loot_container_hints(&hints) else {
                continue;
            };
            let mesh_hint = LootContainerMeshHint::from_hints(&hints, kind);

            let id = reg.next_id;
            reg.next_id = reg.next_id.saturating_add(1);
            reg.containers.push(LootContainer {
                id,
                object_path,
                kind,
                mesh_hint,
                pos,
                yaw_rad,
                state: LootContainerOpenState::Closed,
                loot_spawned: false,
            });
        }

        reg
    }

    /// **UNVERIFIED** host stand-in fallback: if `self` has 0 extracted containers (for example on an empty or
    /// synthetic map), places a reachable [`LootContainerKind::RedWeaponChest`] and [`LootContainerKind::AmmoCrate`]
    /// in front of `player_pos` facing back toward the player for deterministic playability.
    ///
    /// Leaves non-empty registries unchanged and ignores non-finite `player_pos`.
    pub fn with_fallback_sanctuary_and_map_containers(
        mut self,
        map_name: &str,
        player_pos: [f32; 3],
        player_yaw_rad: f32,
    ) -> Self {
        if !self.containers.is_empty() || !player_pos.iter().all(|c| c.is_finite()) {
            return self;
        }
        let yaw = if player_yaw_rad.is_finite() {
            f64::from(player_yaw_rad)
        } else {
            0.0
        };
        let fwd_x = cos_f64(yaw);
        let fwd_y = sin_f64(yaw);
        let right_x = -fwd_y;
        let right_y = fwd_x;
        let face_player_yaw = normalize_radians_f32(yaw + std::f64::consts::PI);

        let sanitized_map: String = map_name
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        let tag = if sanitized_map.is_empty() {
            "FallbackMap"
        } else {
            sanitized_map.as_str()
        };

        let specs = [
            (
                format!("Fallback.{tag}.RedWeaponChest_0"),
                LootContainerKind::RedWeaponChest,
                145.0_f64,
                -56.0_f64,
            ),
            (
                format!("Fallback.{tag}.AmmoCrate_0"),
                LootContainerKind::AmmoCrate,
                145.0_f64,
                56.0_f64,
            ),
        ];

        for (object_path, kind, fwd_off, right_off) in specs {
            let pos = [
                (f64::from(player_pos[0]) + fwd_x * fwd_off + right_x * right_off) as f32,
                (f64::from(player_pos[1]) + fwd_y * fwd_off + right_y * right_off) as f32,
                player_pos[2],
            ];
            if !pos.iter().all(|c| c.is_finite()) {
                continue;
            }
            let id = self.next_id;
            self.next_id = self.next_id.saturating_add(1);
            self.containers.push(LootContainer {
                id,
                object_path,
                kind,
                mesh_hint: LootContainerMeshHint::from_kind(kind),
                pos,
                yaw_rad: face_player_yaw,
                state: LootContainerOpenState::Closed,
                loot_spawned: false,
            });
        }
        self
    }

    /// All tracked containers in deterministic extraction/registration order.
    pub fn containers(&self) -> &[LootContainer] {
        &self.containers
    }

    /// Looks up a container by its registry `id`.
    pub fn get(&self, id: u32) -> Option<&LootContainer> {
        self.containers.iter().find(|c| c.id == id)
    }

    /// Total number of tracked containers.
    pub fn len(&self) -> usize {
        self.containers.len()
    }

    /// True when the registry tracks zero containers.
    pub fn is_empty(&self) -> bool {
        self.containers.is_empty()
    }

    /// Counts tracked containers of `kind`.
    pub fn count_by_kind(&self, kind: LootContainerKind) -> usize {
        self.containers.iter().filter(|c| c.kind == kind).count()
    }

    /// Finds the nearest [`LootContainerOpenState::Closed`] container within `max_dist_uu` whose world position lies
    /// within the player's forward aim cone (`dot >= LOOT_CONTAINER_AIM_CONE_MIN_DOT`), returning
    /// `(id, kind, distance_uu)`.
    ///
    /// Returns `None` on non-finite inputs, zero-length `forward`, or non-positive `max_dist_uu`.
    pub fn nearest_closed_in_range(
        &self,
        eye: [f32; 3],
        forward: [f32; 3],
        max_dist_uu: f32,
    ) -> Option<(u32, LootContainerKind, f32)> {
        if !eye.iter().all(|c| c.is_finite())
            || !forward.iter().all(|c| c.is_finite())
            || !max_dist_uu.is_finite()
            || max_dist_uu <= 0.0
        {
            return None;
        }
        let fwd_d = [f64::from(forward[0]), f64::from(forward[1]), f64::from(forward[2])];
        let fwd_len_sq = fwd_d[0] * fwd_d[0] + fwd_d[1] * fwd_d[1] + fwd_d[2] * fwd_d[2];
        if !fwd_len_sq.is_finite() || fwd_len_sq <= 1e-12 {
            return None;
        }
        let inv_fwd_len = 1.0 / sqrt_f64(fwd_len_sq);
        let fwd = [fwd_d[0] * inv_fwd_len, fwd_d[1] * inv_fwd_len, fwd_d[2] * inv_fwd_len];
        let max_dist = f64::from(max_dist_uu);
        let min_dot = f64::from(LOOT_CONTAINER_AIM_CONE_MIN_DOT);

        let mut best: Option<(u32, LootContainerKind, f64)> = None;
        for c in &self.containers {
            if !c.is_closed() || !c.pos.iter().all(|v| v.is_finite()) {
                continue;
            }
            let dx = f64::from(c.pos[0]) - f64::from(eye[0]);
            let dy = f64::from(c.pos[1]) - f64::from(eye[1]);
            let dz = f64::from(c.pos[2]) - f64::from(eye[2]);
            let dist_sq = dx * dx + dy * dy + dz * dz;
            if !dist_sq.is_finite() {
                continue;
            }
            let dist = sqrt_f64(dist_sq);
            if !dist.is_finite() || dist > max_dist {
                continue;
            }
            let cone_dot = if dist <= 1e-4 {
                1.0
            } else {
                let dot_base = (dx * fwd[0] + dy * fwd[1] + dz * fwd[2]) / dist;
                let dz_mid = dz + f64::from(LOOT_CONTAINER_AIM_CENTER_Z_UU);
                let mid_sq = dx * dx + dy * dy + dz_mid * dz_mid;
                let dot_mid = if mid_sq > 1e-8 && mid_sq.is_finite() {
                    (dx * fwd[0] + dy * fwd[1] + dz_mid * fwd[2]) / sqrt_f64(mid_sq)
                } else {
                    dot_base
                };
                dot_base.max(dot_mid)
            };
            if !cone_dot.is_finite() || cone_dot < min_dot {
                continue;
            }
            let better = match best {
                None => true,
                Some((best_id, _, best_dist)) => {
                    dist < best_dist || (dist == best_dist && c.id < best_id)
                }
            };
            if better {
                best = Some((c.id, c.kind, dist));
            }
        }
        best.map(|(id, kind, dist)| (id, kind, dist as f32))
    }

    /// Finds the nearest closed smashable container (e.g. [`LootContainerMeshHint::BullymongPile`])
    /// whose base or mid-height lies within `radius_uu` of `hit_pos`, returning its container ID.
    ///
    /// NaN/Inf-safe with deterministic tie-breaking by ascending `id` (**UNVERIFIED** host hitbox).
    pub fn nearest_closed_smashable_in_sphere(
        &self,
        hit_pos: [f32; 3],
        radius_uu: f32,
    ) -> Option<u32> {
        if !hit_pos.iter().all(|c| c.is_finite()) || !radius_uu.is_finite() || radius_uu <= 0.0 {
            return None;
        }
        let max_sq = f64::from(radius_uu) * f64::from(radius_uu);
        let mut best: Option<(u32, f64)> = None;
        for c in &self.containers {
            if !c.is_closed()
                || !c.mesh_hint.is_smashable()
                || !c.pos.iter().all(|v| v.is_finite())
            {
                continue;
            }
            let dx = f64::from(c.pos[0]) - f64::from(hit_pos[0]);
            let dy = f64::from(c.pos[1]) - f64::from(hit_pos[1]);
            let dz_base = f64::from(c.pos[2]) - f64::from(hit_pos[2]);
            let dz_mid =
                f64::from(c.pos[2]) + f64::from(LOOT_CONTAINER_AIM_CENTER_Z_UU) - f64::from(hit_pos[2]);
            let d_sq = (dx * dx + dy * dy + dz_base * dz_base)
                .min(dx * dx + dy * dy + dz_mid * dz_mid);
            if !d_sq.is_finite() || d_sq > max_sq {
                continue;
            }
            let better = match best {
                None => true,
                Some((best_id, best_sq)) => d_sq < best_sq || (d_sq == best_sq && c.id < best_id),
            };
            if better {
                best = Some((c.id, d_sq));
            }
        }
        best.map(|(id, _)| id)
    }

    /// Returns the id of the closest closed smashable container (`LootContainerMeshHint::is_smashable`)
    /// intersected by the forward ray segment `[ray_origin, ray_end]` within `hit_radius_uu`
    /// (**UNVERIFIED** host hitbox stand-in). Containers strictly behind `ray_origin` along a
    /// non-degenerate segment are rejected; among hits, the earliest hit along the ray (`t`) wins,
    /// tie-broken by perpendicular distance and container id.
    pub fn nearest_closed_smashable_on_segment(
        &self,
        ray_origin: [f32; 3],
        ray_end: [f32; 3],
        hit_radius_uu: f32,
    ) -> Option<u32> {
        if !ray_origin.iter().all(|c| c.is_finite())
            || !ray_end.iter().all(|c| c.is_finite())
            || !hit_radius_uu.is_finite()
            || hit_radius_uu <= 0.0
        {
            return None;
        }
        let seg = [
            f64::from(ray_end[0]) - f64::from(ray_origin[0]),
            f64::from(ray_end[1]) - f64::from(ray_origin[1]),
            f64::from(ray_end[2]) - f64::from(ray_origin[2]),
        ];
        let seg_len_sq = seg[0] * seg[0] + seg[1] * seg[1] + seg[2] * seg[2];
        let max_sq = f64::from(hit_radius_uu) * f64::from(hit_radius_uu);
        let mut best: Option<(u32, f64, f64)> = None;
        for c in &self.containers {
            if !c.is_closed() || !c.mesh_hint.is_smashable() || !c.pos.iter().all(|v| v.is_finite())
            {
                continue;
            }
            let targets = [
                [f64::from(c.pos[0]), f64::from(c.pos[1]), f64::from(c.pos[2])],
                [
                    f64::from(c.pos[0]),
                    f64::from(c.pos[1]),
                    f64::from(c.pos[2]) + f64::from(LOOT_CONTAINER_AIM_CENTER_Z_UU),
                ],
            ];
            let mut hit_for_c: Option<(f64, f64)> = None;
            for target in targets {
                let to_t = [
                    target[0] - f64::from(ray_origin[0]),
                    target[1] - f64::from(ray_origin[1]),
                    target[2] - f64::from(ray_origin[2]),
                ];
                let t = if seg_len_sq > 1e-6 {
                    let dot = to_t[0] * seg[0] + to_t[1] * seg[1] + to_t[2] * seg[2];
                    if dot < 0.0 {
                        continue;
                    }
                    (dot / seg_len_sq).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let cx = f64::from(ray_origin[0]) + seg[0] * t - target[0];
                let cy = f64::from(ray_origin[1]) + seg[1] * t - target[1];
                let cz = f64::from(ray_origin[2]) + seg[2] * t - target[2];
                let d_sq = cx * cx + cy * cy + cz * cz;
                if !d_sq.is_finite() || d_sq > max_sq {
                    continue;
                }
                if hit_for_c.is_none_or(|(bt, bd)| t < bt || (t == bt && d_sq < bd)) {
                    hit_for_c = Some((t, d_sq));
                }
            }
            let Some((t, d_sq)) = hit_for_c else {
                continue;
            };
            let better = match best {
                None => true,
                Some((best_id, best_t, best_sq)) => {
                    t < best_t
                        || (t == best_t && d_sq < best_sq)
                        || (t == best_t && d_sq == best_sq && c.id < best_id)
                }
            };
            if better {
                best = Some((c.id, t, d_sq));
            }
        }
        best.map(|(id, _, _)| id)
    }

    /// Opens closed container `id`, transitioning `Closed -> Opening(0.0)`, setting `loot_spawned = true`, and
    /// deterministically generating pop-out 3D [`ContainerLootDropSpec`] items.
    ///
    /// Returns `None` if `id` does not exist, the container is already opening/open or has already spawned loot
    /// (double-open refusal), or its coordinates are non-finite.
    ///
    /// **UNVERIFIED** host drop table and pop-out velocity stand-in.
    pub fn open_container(
        &mut self,
        id: u32,
        player_level: u8,
        rng_seed: u64,
    ) -> Option<Vec<ContainerLootDropSpec>> {
        let container = self.containers.iter_mut().find(|c| c.id == id)?;
        if !container.is_closed() || container.loot_spawned {
            return None;
        }
        if !container.pos.iter().all(|v| v.is_finite()) {
            return None;
        }
        let yaw = if container.yaw_rad.is_finite() {
            f64::from(container.yaw_rad)
        } else {
            0.0
        };
        let pos = container.pos;
        let kind = container.kind;
        let path_hash = container_fnv1a_64(container.object_path.as_bytes());

        container.state = LootContainerOpenState::Opening(0.0);
        container.loot_spawned = true;

        let mut rng = container_mix_u64(
            rng_seed
                ^ path_hash
                ^ (u64::from(id).wrapping_mul(0x9E37_79B9_7F4A_7C15))
                ^ (u64::from(player_level).wrapping_mul(0xBF58_476D_1CE4_E5B9)),
        );
        let item_kinds = roll_container_drop_kinds(kind, player_level, &mut rng);

        let fwd_x = cos_f64(yaw);
        let fwd_y = sin_f64(yaw);
        let right_x = -fwd_y;
        let right_y = fwd_x;
        let z_off = f64::from(kind.pop_origin_z_offset());
        let count = item_kinds.len();

        let mut drops = Vec::with_capacity(count);
        for (idx, item_kind) in item_kinds.into_iter().enumerate() {
            rng = container_mix_u64(rng);
            let r_fwd = ((rng & 0xFFFF) as f64) / 65535.0;
            let r_up = (((rng >> 16) & 0xFFFF) as f64) / 65535.0;
            let r_lat = (((rng >> 32) & 0xFFFF) as f64) / 65535.0 - 0.5;

            let spread_t = if count <= 1 {
                0.0
            } else {
                (idx as f64) / ((count - 1) as f64) * 2.0 - 1.0
            };
            let origin_lat = spread_t * 16.0;
            let origin = [
                (f64::from(pos[0]) + fwd_x * 10.0 + right_x * origin_lat) as f32,
                (f64::from(pos[1]) + fwd_y * 10.0 + right_y * origin_lat) as f32,
                (f64::from(pos[2]) + z_off) as f32,
            ];

            let fwd_speed = 75.0 + r_fwd * 55.0;
            let lat_speed = spread_t * 52.0 + r_lat * 18.0;
            let up_speed = 185.0 + r_up * 70.0;
            let velocity = [
                (fwd_x * fwd_speed + right_x * lat_speed) as f32,
                (fwd_y * fwd_speed + right_y * lat_speed) as f32,
                up_speed as f32,
            ];
            drops.push(ContainerLootDropSpec {
                origin,
                velocity,
                item_kind,
            });
        }
        Some(drops)
    }

    /// Opens closed container `id` at world timestamp `now_s`, transitioning
    /// `Closed -> OpeningSince(now_s)` (or `Opening(0.0)` when `now_s` is non-finite) and generating
    /// deterministic pop-out 3D [`ContainerLootDropSpec`] items (**UNVERIFIED** host stand-in).
    pub fn open_container_at(
        &mut self,
        id: u32,
        player_level: u8,
        rng_seed: u64,
        now_s: f64,
    ) -> Option<Vec<ContainerLootDropSpec>> {
        let drops = self.open_container(id, player_level, rng_seed)?;
        if now_s.is_finite()
            && let Some(c) = self.containers.iter_mut().find(|c| c.id == id)
        {
            c.state = LootContainerOpenState::OpeningSince(now_s);
        }
        Some(drops)
    }

    /// Advances all [`LootContainerOpenState::Opening`] animations smoothly by `dt` seconds, transitioning to
    /// [`LootContainerOpenState::Open`] once [`LootContainerKind::open_duration_s`] elapses.
    ///
    /// Ignores non-finite or non-positive `dt`.
    pub fn step(&mut self, dt: f32) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        for c in &mut self.containers {
            if let LootContainerOpenState::Opening(elapsed_s) = c.state {
                let dur = c.kind.open_duration_s();
                let base = if elapsed_s.is_finite() && elapsed_s >= 0.0 {
                    elapsed_s
                } else {
                    0.0
                };
                if !dur.is_finite() || dur <= 0.0 {
                    c.state = LootContainerOpenState::Open;
                    continue;
                }
                let next = f64::from(base) + f64::from(dt);
                if !next.is_finite() || next >= f64::from(dur) {
                    c.state = LootContainerOpenState::Open;
                } else {
                    c.state = LootContainerOpenState::Opening(next as f32);
                }
            }
        }
    }

    /// Advances all [`LootContainerOpenState::OpeningSince`] animations to world time `now_s`, transitioning
    /// completed containers to [`LootContainerOpenState::Open`]. Returns the number of containers that finished
    /// opening. Ignores non-finite `now_s`.
    pub fn step_at(&mut self, now_s: f64) -> usize {
        if !now_s.is_finite() {
            return 0;
        }
        let mut finished = 0usize;
        for c in &mut self.containers {
            if let LootContainerOpenState::OpeningSince(started_s) = c.state {
                let dur = f64::from(c.kind.open_duration_s());
                if !started_s.is_finite() || !dur.is_finite() || dur <= 0.0 {
                    c.state = LootContainerOpenState::Open;
                    finished += 1;
                    continue;
                }
                let elapsed = now_s - started_s;
                if elapsed.is_finite() && elapsed >= dur {
                    c.state = LootContainerOpenState::Open;
                    finished += 1;
                }
            }
        }
        finished
    }

    /// Returns linear normalized lid open progress (`0.0..=1.0`) for container `id` (`0.0` if unknown or closed).
    ///
    /// For containers opened via [`Self::open_container_at`], call [`Self::lid_open_fraction_at`] (or finalize
    /// via [`Self::step_at`]).
    pub fn lid_open_fraction(&self, id: u32) -> f32 {
        self.get(id).map_or(0.0, LootContainer::lid_open_fraction)
    }

    /// Returns smooth eased lid open progress (`0.0..=1.0`) for container `id` at world time `now_s`.
    pub fn lid_open_fraction_at(&self, id: u32, now_s: f64) -> f32 {
        self.get(id).map_or(0.0, |c| c.lid_open_fraction_at(now_s))
    }

    /// Collects smooth eased lid/door transform & glow updates for every tracked container at world time `now_s`
    /// (Lane WF5; **UNVERIFIED** host stand-in).
    pub fn collect_transform_updates(&self, now_s: f64) -> Vec<LootContainerTransformUpdate> {
        self.containers
            .iter()
            .map(|c| c.transform_update(now_s))
            .collect()
    }
}

/// Extracts interactive loot container placements across one or more cooked map `.upk` packages
/// (including streaming sublevels such as `Sanctuary_P.upk` + `Sanctuary_Dynamic.upk` + `Sanctuary_Combat.upk`),
/// reading `WillowInteractiveObject` / `InteractiveObjectDefinition` and opportunity-point placements and
/// classifying CardboardBox, StorageLocker (`Locker`), StrongBox (`MoneyBox`), `GoldenChest`, AmmoBox
/// (`AmmoCrate`), and `RedWeaponChest` / `WhiteWeaponChest` / `TrashPile`.
///
/// Missing, unreadable, or synthetic non-package paths are safely skipped (returning an empty `Vec` when none
/// load). Duplicate `(package_name, object_path)` entries are deduplicated deterministically.
///
/// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host extraction heuristic.
pub fn extract_map_loot_containers_from_packages(
    cooked_dir: &Path,
    map_upk_paths: &[PathBuf],
) -> Vec<LootContainerPlacement> {
    let mut out = Vec::new();
    let mut seen: DetSet<(String, String)> = DetSet::new();

    for raw_path in map_upk_paths {
        if raw_path.as_os_str().is_empty() {
            continue;
        }
        let resolved = if raw_path.is_absolute() {
            raw_path.clone()
        } else {
            let rel = raw_path.to_string_lossy();
            ow_core::install::resolve_or_join(cooked_dir, &rel)
                .unwrap_or_else(|_| cooked_dir.join(raw_path))
        };
        if !resolved.is_file() {
            continue;
        }
        let Ok(pkg) = Package::load(&resolved) else {
            continue;
        };
        let pkg_key = pkg.name.to_ascii_lowercase();
        let reg = LootContainerRegistry::extract_from_package(&pkg);
        for c in reg.containers() {
            if seen.insert((pkg_key.clone(), c.object_path.clone())) {
                out.push(c.placement());
            }
        }
    }
    out
}

/// Extracts a complete [`LootContainerRegistry`] across one or more cooked map `.upk` packages,
/// preserving exact per-container [`LootContainerMeshHint`] archetypes for 3D skeletal rendering
/// (AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host extraction heuristic).
pub fn extract_map_loot_container_registry_from_packages(
    cooked_dir: &Path,
    map_upk_paths: &[PathBuf],
) -> LootContainerRegistry {
    let mut merged = LootContainerRegistry::new();
    let mut seen: DetSet<(String, String)> = DetSet::new();

    for raw_path in map_upk_paths {
        if raw_path.as_os_str().is_empty() {
            continue;
        }
        let resolved = if raw_path.is_absolute() {
            raw_path.clone()
        } else {
            let rel = raw_path.to_string_lossy();
            ow_core::install::resolve_or_join(cooked_dir, &rel)
                .unwrap_or_else(|_| cooked_dir.join(raw_path))
        };
        if !resolved.is_file() {
            continue;
        }
        let Ok(pkg) = Package::load(&resolved) else {
            continue;
        };
        let pkg_key = pkg.name.to_ascii_lowercase();
        let reg = LootContainerRegistry::extract_from_package(&pkg);
        for c in reg.containers {
            if seen.insert((pkg_key.clone(), c.object_path.clone())) {
                let id = merged.next_id;
                merged.next_id = merged.next_id.saturating_add(1);
                merged.containers.push(LootContainer { id, ..c });
            }
        }
    }
    merged
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ContainerExportClass {
    InteractiveOrMesh,
    OpportunityPoint,
    BalanceDef,
}

fn classify_container_export_class(class_path: &str) -> Option<ContainerExportClass> {
    let leaf = class_path.rsplit('.').next().unwrap_or(class_path);
    match leaf {
        "WillowInteractiveObject" | "InteractiveObject" | "DynamicSMActor" => {
            Some(ContainerExportClass::InteractiveOrMesh)
        }
        "WillowPopulationOpportunityPoint" | "PopulationOpportunityPoint" => {
            Some(ContainerExportClass::OpportunityPoint)
        }
        "InteractiveObjectBalanceDefinition" => Some(ContainerExportClass::BalanceDef),
        _ => None,
    }
}

fn read_export_props(
    pkg: &Package,
    export_idx: i32,
    primary: PropertyPrefix,
    fallback: PropertyPrefix,
) -> Option<Vec<PropEntry>> {
    if let Ok(stream) = props::read_tagged(pkg, export_idx, primary.bytes(), &NoArrayTypes) {
        return Some(stream.entries);
    }
    if primary != fallback
        && let Ok(stream) = props::read_tagged(pkg, export_idx, fallback.bytes(), &NoArrayTypes)
    {
        return Some(stream.entries);
    }
    None
}

fn prop_entry_vec3(entries: &[PropEntry], name: &str) -> Option<[f32; 3]> {
    let PropValue::Struct { fields, .. } = &entries.iter().find(|e| e.name == name)?.value else {
        return None;
    };
    let axis = |k: &str| match fields.iter().find(|f| f.name == k).map(|f| &f.value) {
        Some(PropValue::Float(v)) if v.is_finite() => Some(*v),
        _ => None,
    };
    Some([axis("X")?, axis("Y")?, axis("Z")?])
}

fn prop_entry_rotator_yaw(entries: &[PropEntry], name: &str) -> Option<i32> {
    let PropValue::Struct { fields, .. } = &entries.iter().find(|e| e.name == name)?.value else {
        return None;
    };
    match fields.iter().find(|f| f.name == "Yaw").map(|f| &f.value) {
        Some(PropValue::Int(yaw)) => Some(*yaw),
        _ => None,
    }
}

fn prop_entry_bool(entries: &[PropEntry], name: &str) -> Option<bool> {
    match entries.iter().find(|e| e.name == name).map(|e| &e.value) {
        Some(PropValue::Bool(v)) => Some(*v),
        _ => None,
    }
}

fn prop_entry_object(entries: &[PropEntry], name: &str) -> Option<i32> {
    match entries.iter().find(|e| e.name == name).map(|e| &e.value) {
        Some(PropValue::Object(r)) if *r != 0 => Some(*r),
        _ => None,
    }
}

fn collect_container_prop_hints(
    pkg: &Package,
    export_idx: i32,
    entries: &[PropEntry],
    hints: &mut Vec<String>,
) {
    for field in [
        "PopulationDef",
        "InteractiveObjectDefinition",
        "BalanceDefinition",
        "StaticMesh",
        "SkeletalMesh",
    ] {
        if let Some(obj_ref) = prop_entry_object(entries, field)
            && let Ok(path) = pkg.path_of(obj_ref)
        {
            hints.push(path);
        }
    }

    if let Some(PropValue::Struct { fields, .. }) = entries
        .iter()
        .find(|e| e.name == "BalanceDefinitionState")
        .map(|e| &e.value)
    {
        for field in ["BalanceDefinition", "InteractiveObjectDefinition"] {
            if let Some(obj_ref) = prop_entry_object(fields, field)
                && let Ok(path) = pkg.path_of(obj_ref)
            {
                hints.push(path);
            }
        }
    }

    for comp_field in ["StaticMeshComponent", "SkeletalMeshComponent"] {
        if let Some(comp_ref) = prop_entry_object(entries, comp_field) {
            if let Ok(path) = pkg.path_of(comp_ref) {
                hints.push(path);
            }
            if comp_ref > 0 && comp_ref != export_idx {
                if let Ok(comp_stream) =
                    props::read_tagged(pkg, comp_ref, PropertyPrefix::Component.bytes(), &NoArrayTypes)
                {
                    for mesh_field in ["StaticMesh", "SkeletalMesh"] {
                        if let Some(mesh_ref) = prop_entry_object(&comp_stream.entries, mesh_field)
                            && let Ok(path) = pkg.path_of(mesh_ref)
                        {
                            hints.push(path);
                        }
                    }
                }
            }
        }
    }
}

/// Classifies combined BL2 object/class/archetype/balance/population/mesh hint strings into a [`LootContainerKind`],
/// explicitly excluding vending machines, explosives, doors, switches, travel stations, and mission props
/// (**UNVERIFIED** host heuristic).
fn classify_loot_container_hints(hints: &[String]) -> Option<LootContainerKind> {
    let mut combined = String::new();
    for h in hints {
        if !combined.is_empty() {
            combined.push(' ');
        }
        combined.push_str(&h.to_ascii_lowercase());
    }

    const EXCLUDE: [&str; 34] = [
        "vending",
        "shopping",
        "marcus",
        "zed",
        "earl",
        "blackmarket",
        "shop",
        "explosive",
        "gastank",
        "gas_tank",
        "firebarrel",
        "fire_barrel",
        "firecamp",
        "firetorch",
        "cactus",
        "steampump",
        "door",
        "gate",
        "shutter",
        "hatch",
        "switch",
        "button",
        "lever",
        "fasttravel",
        "travelstation",
        "customization",
        "vaultroy",
        "telescope",
        "speaker",
        "piano",
        "airraidsiren",
        "ep1_weaponlocker",
        "bank_igloo",
        "secretstash",
    ];
    if EXCLUDE.iter().any(|kw| combined.contains(kw)) {
        return None;
    }

    const GOLDEN_CHEST: [&str; 10] = [
        "goldenchest",
        "golden_chest",
        "goldchest",
        "gold_chest",
        "chest_gold",
        "chestgold",
        "goldenkey",
        "golden_key",
        "sanctuarychest",
        "epicchest_gold",
    ];
    if GOLDEN_CHEST.iter().any(|kw| combined.contains(kw)) {
        return Some(LootContainerKind::GoldenChest);
    }

    const WHITE_CHEST: [&str; 7] = [
        "whiteweaponchest",
        "white_weapon_chest",
        "weaponchest_white",
        "white_chest",
        "whitechest",
        "banditweaponchest",
        "weaponchest_bandit",
    ];
    if WHITE_CHEST.iter().any(|kw| combined.contains(kw)) {
        return Some(LootContainerKind::WhiteWeaponChest);
    }

    const RED_CHEST: [&str; 12] = [
        "redweaponchest",
        "red_weapon_chest",
        "redchest",
        "red_chest",
        "dahlchest",
        "dahl_chest",
        "hyperionchest",
        "hyperion_chest",
        "epicchest",
        "treasurechest",
        "weaponchest",
        "weapon_chest",
    ];
    if RED_CHEST.iter().any(|kw| combined.contains(kw)) {
        return Some(LootContainerKind::RedWeaponChest);
    }

    const AMMO_CRATE: [&str; 13] = [
        "ammocrate",
        "ammo_crate",
        "ammobox",
        "ammo_box",
        "dahl_ammo",
        "dahlammo",
        "banditammo",
        "bandit_ammo",
        "hyperionammo",
        "hyperion_ammo",
        "banditcooler",
        "bandit_cooler",
        "cooler",
    ];
    if AMMO_CRATE.iter().any(|kw| combined.contains(kw)) {
        return Some(LootContainerKind::AmmoCrate);
    }

    const LOCKER: [&str; 7] = [
        "locker",
        "storage_locker",
        "refrigerator",
        "minifridge",
        "fridge",
        "laundry",
        "washingmachine",
    ];
    if LOCKER.iter().any(|kw| combined.contains(kw)) {
        return Some(LootContainerKind::Locker);
    }

    const MONEY_BOX: [&str; 8] = [
        "moneybox",
        "money_box",
        "cashbox",
        "cash_box",
        "strongbox",
        "strong_box",
        "lockbox",
        "safe",
    ];
    if MONEY_BOX.iter().any(|kw| combined.contains(kw)) {
        return Some(LootContainerKind::MoneyBox);
    }

    const CARDBOARD_BOX: [&str; 6] = [
        "cardboard",
        "smallbox",
        "small_box",
        "dahl_smallbox",
        "mailbox",
        "lootbox",
    ];
    if CARDBOARD_BOX.iter().any(|kw| combined.contains(kw)) {
        return Some(LootContainerKind::CardboardBox);
    }

    const TRASH_PILE: [&str; 14] = [
        "trashpile",
        "trash_pile",
        "trash",
        "scrappile",
        "scrap_pile",
        "junkpile",
        "junk_pile",
        "bullymongpile",
        "skagpile",
        "stalkerpile",
        "dumpster",
        "toilet",
        "icepile",
        "bonepile",
    ];
    if TRASH_PILE.iter().any(|kw| combined.contains(kw)) {
        return Some(LootContainerKind::TrashPile);
    }

    None
}

fn ue3_yaw_to_radians(yaw_units: i32) -> f32 {
    let wrapped = normalize_axis(yaw_units);
    (f64::from(wrapped) * std::f64::consts::TAU / 65536.0) as f32
}

fn normalize_radians_f32(rad: f64) -> f32 {
    let mut r = rad.rem_euclid(std::f64::consts::TAU);
    if r >= std::f64::consts::PI {
        r -= std::f64::consts::TAU;
    }
    r as f32
}

fn container_mix_u64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

fn container_fnv1a_64(bytes: &[u8]) -> u64 {
    let mut h = 0xCBF2_9CE4_8422_2325_u64;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01B3);
    }
    h
}

fn next_container_rng(rng: &mut u64) -> u64 {
    *rng = container_mix_u64(*rng);
    *rng
}

fn roll_money_amount(player_level: u8, rng: &mut u64, base_min: u32, base_span: u32) -> u32 {
    let r = next_container_rng(rng);
    let lvl = u32::from(player_level.max(1));
    let raw = base_min + ((r as u32) % base_span.max(1));
    raw.saturating_mul(lvl.saturating_add(1)) / 2
}

fn roll_container_drop_kinds(
    kind: LootContainerKind,
    player_level: u8,
    rng: &mut u64,
) -> Vec<ContainerDropItemKind> {
    match kind {
        LootContainerKind::GoldenChest => {
            let second = match next_container_rng(rng) % 3 {
                0 => ContainerDropItemKind::RolledWeapon,
                1 => ContainerDropItemKind::RolledShield,
                _ => ContainerDropItemKind::RolledGrenadeMod,
            };
            vec![ContainerDropItemKind::RolledWeapon, second]
        }
        LootContainerKind::RedWeaponChest => {
            let second = match next_container_rng(rng) % 4 {
                0 | 1 => ContainerDropItemKind::RolledWeapon,
                2 => ContainerDropItemKind::RolledShield,
                _ => ContainerDropItemKind::RolledGrenadeMod,
            };
            vec![ContainerDropItemKind::RolledWeapon, second]
        }
        LootContainerKind::WhiteWeaponChest => {
            let first = match next_container_rng(rng) % 3 {
                0 | 1 => ContainerDropItemKind::RolledWeapon,
                _ => ContainerDropItemKind::RolledShield,
            };
            let second = match next_container_rng(rng) % 3 {
                0 => ContainerDropItemKind::RolledWeapon,
                1 => ContainerDropItemKind::RolledShield,
                _ => ContainerDropItemKind::RolledGrenadeMod,
            };
            vec![first, second]
        }
        LootContainerKind::AmmoCrate => {
            let ammo_count = 2 + (next_container_rng(rng) % 2) as usize;
            let mut out = Vec::with_capacity(ammo_count + 1);
            for _ in 0..ammo_count {
                out.push(ContainerDropItemKind::AmmoBox);
            }
            out.push(ContainerDropItemKind::GrenadePickup);
            out
        }
        LootContainerKind::Locker => {
            let cash = roll_money_amount(player_level, rng, 10, 26);
            vec![
                ContainerDropItemKind::HealthVial,
                ContainerDropItemKind::MoneyStack(cash),
                ContainerDropItemKind::AmmoBox,
            ]
        }
        LootContainerKind::MoneyBox => {
            let cash = roll_money_amount(player_level, rng, 20, 45);
            let mut out = vec![ContainerDropItemKind::MoneyStack(cash)];
            if (next_container_rng(rng) % 100) < 35 {
                let bars = 1 + (next_container_rng(rng) % 4) as u32;
                out.push(ContainerDropItemKind::EridiumBar(bars));
            } else {
                let bonus = roll_money_amount(player_level, rng, 12, 24);
                out.push(ContainerDropItemKind::MoneyStack(bonus));
            }
            out
        }
        LootContainerKind::CardboardBox => {
            let mut out = Vec::with_capacity(2);
            let first = match next_container_rng(rng) % 3 {
                0 => ContainerDropItemKind::AmmoBox,
                1 => ContainerDropItemKind::MoneyStack(roll_money_amount(player_level, rng, 6, 18)),
                _ => ContainerDropItemKind::HealthVial,
            };
            out.push(first);
            if (next_container_rng(rng) % 2) == 0 {
                out.push(ContainerDropItemKind::AmmoBox);
            }
            out
        }
        LootContainerKind::TrashPile => {
            let mut out = Vec::with_capacity(2);
            let first = match next_container_rng(rng) % 4 {
                0 => ContainerDropItemKind::HealthVial,
                1 => ContainerDropItemKind::AmmoBox,
                2 => ContainerDropItemKind::MoneyStack(roll_money_amount(player_level, rng, 5, 16)),
                _ => ContainerDropItemKind::GrenadePickup,
            };
            out.push(first);
            if (next_container_rng(rng) % 3) == 0 {
                out.push(ContainerDropItemKind::HealthVial);
            }
            out
        }
    }
}

#[cfg(test)]
mod loot_container_tests {
    use std::path::{Path, PathBuf};

    use ow_package::package::Package;
    use ow_package::tables::RF_CLASS_DEFAULT_OBJECT;
    use ow_package::testkit::{Export, PackageBuilder};

    use super::*;

    fn vec3_bytes(x: f32, y: f32, z: f32) -> [u8; 12] {
        let mut out = [0u8; 12];
        out[0..4].copy_from_slice(&x.to_le_bytes());
        out[4..8].copy_from_slice(&y.to_le_bytes());
        out[8..12].copy_from_slice(&z.to_le_bytes());
        out
    }

    fn rotator_bytes(pitch: i32, yaw: i32, roll: i32) -> [u8; 12] {
        let mut out = [0u8; 12];
        out[0..4].copy_from_slice(&pitch.to_le_bytes());
        out[4..8].copy_from_slice(&yaw.to_le_bytes());
        out[8..12].copy_from_slice(&roll.to_le_bytes());
        out
    }

    fn actor_payload(b: &mut PackageBuilder, loc: [f32; 3], yaw: i32, extra_tags: &[Vec<u8>]) -> Vec<u8> {
        let mut payload = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        payload.extend_from_slice(&b.struct_tag("Location", "Vector", &vec3_bytes(loc[0], loc[1], loc[2])));
        payload.extend_from_slice(&b.struct_tag("Rotation", "Rotator", &rotator_bytes(0, yaw, 0)));
        for tag in extra_tags {
            payload.extend_from_slice(tag);
        }
        payload.extend_from_slice(&b.none());
        payload
    }

    fn build_synthetic_container_package() -> Package {
        let mut b = PackageBuilder::new_empty();
        let pkg_willow = b.add_import("Core", "Package", 0, "WillowGame");
        let pkg_gbf = b.add_import("Core", "Package", 0, "GearboxFramework");
        let pkg_engine = b.add_import("Core", "Package", 0, "Engine");

        let cls_wio = b.add_import("Core", "Class", pkg_willow, "WillowInteractiveObject");
        let cls_wpop = b.add_import("Core", "Class", pkg_willow, "WillowPopulationOpportunityPoint");
        let cls_pop = b.add_import("Core", "Class", pkg_gbf, "PopulationOpportunityPoint");
        let cls_dsm = b.add_import("Core", "Class", pkg_engine, "DynamicSMActor");
        let cls_smc = b.add_import("Core", "Class", pkg_engine, "StaticMeshComponent");
        let cls_bal = b.add_import("Core", "Class", pkg_willow, "InteractiveObjectBalanceDefinition");

        // Synthetic definition/archetype imports (invented paths per AGENTS.md rule 9).
        let pkg_defs = b.add_import("Core", "Package", 0, "SynthTreasure");
        let def_red = b.add_import("WillowGame", "InteractiveObjectDefinition", pkg_defs, "SynthDahlChest");
        let def_white = b.add_import("WillowGame", "PopulationDefinition", pkg_defs, "SynthWeaponChest_White");
        let arch_ammo = b.add_import("WillowGame", "WillowInteractiveObject", pkg_defs, "SynthAmmoCrate_Arch");
        let def_locker = b.add_import("WillowGame", "PopulationDefinition", pkg_defs, "SynthStorage_Locker");
        let mesh_money = b.add_import("Engine", "StaticMesh", pkg_defs, "SynthMoneyBox_Mesh");
        let def_cardboard = b.add_import("WillowGame", "PopulationDefinition", pkg_defs, "SynthCardboardBox");
        let def_trash = b.add_import("WillowGame", "PopulationDefinition", pkg_defs, "SynthTrashPile");
        let def_vendor = b.add_import("WillowGame", "PopulationDefinition", pkg_defs, "SynthVendingMachine_Weapons");
        let def_barrel = b.add_import("WillowGame", "InteractiveObjectDefinition", pkg_defs, "SynthFireBarrel");

        // 1. RedWeaponChest via InteractiveObjectDefinition on WillowInteractiveObject.
        let t_red = b.object_tag("InteractiveObjectDefinition", def_red);
        let p_red = actor_payload(&mut b, [100.0, 200.0, 30.0], 16384, &[t_red]);
        b.add_export(cls_wio, "SynthRedChest_0", p_red);

        // 2. WhiteWeaponChest via PopulationDef on WillowPopulationOpportunityPoint.
        let t_white = b.object_tag("PopulationDef", def_white);
        let p_white = actor_payload(&mut b, [300.0, 0.0, 10.0], -16384, &[t_white]);
        b.add_export(cls_wpop, "SynthPopWhite_0", p_white);

        // 3. AmmoCrate via archetype on WillowInteractiveObject.
        let p_ammo = actor_payload(&mut b, [450.0, 50.0, 0.0], 0, &[]);
        let mut exp_ammo = Export::new(cls_wio, "SynthInteractive_Ammo", p_ammo);
        exp_ammo.archetype = arch_ammo;
        b.add_export_with(exp_ammo);

        // 4. Locker via PopulationDef on PopulationOpportunityPoint.
        let t_locker = b.object_tag("PopulationDef", def_locker);
        let p_locker = actor_payload(&mut b, [600.0, -100.0, 0.0], 32768, &[t_locker]);
        b.add_export(cls_pop, "SynthPopLocker_0", p_locker);

        // 5. MoneyBox via StaticMeshComponent on DynamicSMActor.
        let mut comp_payload = vec![0u8; PropertyPrefix::Component.bytes()];
        comp_payload.extend_from_slice(&b.object_tag("StaticMesh", mesh_money));
        comp_payload.extend_from_slice(&b.none());
        let comp_exp = b.add_export(cls_smc, "StaticMeshComponent_Money", comp_payload);
        let t_comp = b.object_tag("StaticMeshComponent", comp_exp);
        let p_money = actor_payload(&mut b, [750.0, 25.0, 5.0], 8192, &[t_comp]);
        b.add_export(cls_dsm, "SynthDynamic_0", p_money);

        // 6. CardboardBox via PopulationDef.
        let t_card = b.object_tag("PopulationDef", def_cardboard);
        let p_card = actor_payload(&mut b, [900.0, 0.0, 0.0], 0, &[t_card]);
        b.add_export(cls_wpop, "SynthPopCard_0", p_card);

        // 7. TrashPile via PopulationDef.
        let t_trash = b.object_tag("PopulationDef", def_trash);
        let p_trash = actor_payload(&mut b, [1050.0, -40.0, 0.0], 4096, &[t_trash]);
        b.add_export(cls_pop, "SynthPopTrash_0", p_trash);

        // Excluded 1: Vending machine opportunity point.
        let t_vend = b.object_tag("PopulationDef", def_vendor);
        let p_vend = actor_payload(&mut b, [1200.0, 0.0, 0.0], 0, &[t_vend]);
        b.add_export(cls_wpop, "SynthPopVendor_0", p_vend);

        // Excluded 2: Fire barrel interactive object.
        let t_barrel = b.object_tag("InteractiveObjectDefinition", def_barrel);
        let p_barrel = actor_payload(&mut b, [1300.0, 0.0, 0.0], 0, &[t_barrel]);
        b.add_export(cls_wio, "SynthInteractive_Barrel", p_barrel);

        // Excluded 3: Hidden chest.
        let t_hidden_def = b.object_tag("InteractiveObjectDefinition", def_red);
        let t_hidden = b.bool_tag("bHidden", true);
        let p_hidden = actor_payload(&mut b, [1400.0, 0.0, 0.0], 0, &[t_hidden_def, t_hidden]);
        b.add_export(cls_wio, "SynthHiddenChest", p_hidden);

        // Excluded 4: Class Default Object template chest.
        let t_cdo_def = b.object_tag("InteractiveObjectDefinition", def_red);
        let p_cdo = actor_payload(&mut b, [1500.0, 0.0, 0.0], 0, &[t_cdo_def]);
        let mut exp_cdo = Export::new(cls_wio, "Default__RedChest", p_cdo);
        exp_cdo.flags = RF_CLASS_DEFAULT_OBJECT;
        b.add_export_with(exp_cdo);

        // Excluded 5: Non-placed InteractiveObjectBalanceDefinition data asset (no Location).
        let mut p_bal = vec![0u8; PropertyPrefix::Ordinary.bytes()];
        p_bal.extend_from_slice(&b.none());
        b.add_export(cls_bal, "ObjectGrade_WeaponChest", p_bal);

        let bytes = b.build();
        Package::from_decoded(PathBuf::from("SynthMap.upk"), "SynthMap".into(), bytes)
            .expect("synthetic container package parses")
    }

    #[test]
    fn extracts_all_container_kinds_from_synthetic_package() {
        let pkg = build_synthetic_container_package();
        let reg = LootContainerRegistry::extract_from_package(&pkg);
        assert_eq!(reg.len(), 7);
        assert_eq!(reg.count_by_kind(LootContainerKind::RedWeaponChest), 1);
        assert_eq!(reg.count_by_kind(LootContainerKind::WhiteWeaponChest), 1);
        assert_eq!(reg.count_by_kind(LootContainerKind::AmmoCrate), 1);
        assert_eq!(reg.count_by_kind(LootContainerKind::Locker), 1);
        assert_eq!(reg.count_by_kind(LootContainerKind::MoneyBox), 1);
        assert_eq!(reg.count_by_kind(LootContainerKind::CardboardBox), 1);
        assert_eq!(reg.count_by_kind(LootContainerKind::TrashPile), 1);

        let red = &reg.containers()[0];
        assert_eq!(red.id, 1);
        assert_eq!(red.kind, LootContainerKind::RedWeaponChest);
        assert_eq!(red.pos, [100.0, 200.0, 30.0]);
        assert!((red.yaw_rad - std::f32::consts::FRAC_PI_2).abs() < 1e-4);
        assert_eq!(red.state, LootContainerOpenState::Closed);
        assert!(!red.loot_spawned);
        assert_eq!(red.kind.display_name(), "Red Weapon Chest");
        assert_eq!(red.kind.open_prompt(), "[E] OPEN WEAPON CHEST");
        assert_eq!(red.kind.open_duration_s(), 0.55);

        let ammo = &reg.containers()[2];
        assert_eq!(ammo.kind, LootContainerKind::AmmoCrate);
        assert_eq!(ammo.kind.open_prompt(), "[E] OPEN AMMO CRATE");
        assert_eq!(ammo.kind.open_duration_s(), 0.35);
    }

    #[test]
    fn fallback_populates_empty_registry_and_preserves_non_empty() {
        let empty = LootContainerRegistry::new().with_fallback_sanctuary_and_map_containers(
            "Sanctuary_P",
            [100.0, 200.0, 50.0],
            0.0,
        );
        assert_eq!(empty.len(), 2);
        assert_eq!(empty.count_by_kind(LootContainerKind::RedWeaponChest), 1);
        assert_eq!(empty.count_by_kind(LootContainerKind::AmmoCrate), 1);
        // Both fallback containers are reachable within standard 350 uu interaction range.
        for c in empty.containers() {
            let dx = c.pos[0] - 100.0;
            let dy = c.pos[1] - 200.0;
            let dist = sqrt_f64(f64::from(dx * dx + dy * dy)) as f32;
            assert!(dist < 220.0 && dist > 100.0, "unexpected fallback dist {dist}");
        }

        // Non-empty registry stays untouched.
        let pkg = build_synthetic_container_package();
        let populated = LootContainerRegistry::extract_from_package(&pkg)
            .with_fallback_sanctuary_and_map_containers("SynthMap", [0.0, 0.0, 0.0], 0.0);
        assert_eq!(populated.len(), 7);

        // Non-finite player position refuses fallback cleanly.
        let bad = LootContainerRegistry::new().with_fallback_sanctuary_and_map_containers(
            "Sanctuary_P",
            [f32::NAN, 0.0, 0.0],
            0.0,
        );
        assert!(bad.is_empty());
    }

    #[test]
    fn nearest_closed_in_range_cone_distance_and_open_filter() {
        let mut reg = LootContainerRegistry::from_placements([
            LootContainerPlacement {
                object_path: "Synth.ChestFar".into(),
                kind: LootContainerKind::RedWeaponChest,
                pos: [260.0, 0.0, 0.0],
                yaw_rad: 0.0,
            },
            LootContainerPlacement {
                object_path: "Synth.AmmoNear".into(),
                kind: LootContainerKind::AmmoCrate,
                pos: [120.0, 10.0, 0.0],
                yaw_rad: 0.0,
            },
            LootContainerPlacement {
                object_path: "Synth.LockerBehind".into(),
                kind: LootContainerKind::Locker,
                pos: [-80.0, 0.0, 0.0],
                yaw_rad: 0.0,
            },
            LootContainerPlacement {
                object_path: "Synth.MoneyOffAxis".into(),
                kind: LootContainerKind::MoneyBox,
                pos: [40.0, 140.0, 0.0],
                yaw_rad: 0.0,
            },
            LootContainerPlacement {
                object_path: "Synth.OutOfRange".into(),
                kind: LootContainerKind::WhiteWeaponChest,
                pos: [500.0, 0.0, 0.0],
                yaw_rad: 0.0,
            },
        ]);

        let eye = [0.0, 0.0, 24.0];
        let fwd = [1.0, 0.0, 0.0];
        let first = reg.nearest_closed_in_range(eye, fwd, 350.0).expect("ammo crate aimed");
        assert_eq!(first.0, 2);
        assert_eq!(first.1, LootContainerKind::AmmoCrate);
        assert!(first.2 > 110.0 && first.2 < 140.0);

        // Opening the nearest crate removes it from closed candidates; chest behind it becomes the target.
        assert!(reg.open_container(2, 8, 42).is_some());
        let second = reg.nearest_closed_in_range(eye, fwd, 350.0).expect("red chest aimed");
        assert_eq!(second.0, 1);
        assert_eq!(second.1, LootContainerKind::RedWeaponChest);

        // Turning around targets the locker behind us.
        let behind = reg
            .nearest_closed_in_range(eye, [-1.0, 0.0, 0.0], 350.0)
            .expect("locker behind");
        assert_eq!(behind.0, 3);
        assert_eq!(behind.1, LootContainerKind::Locker);
    }

    #[test]
    fn open_transition_lid_animation_and_double_open_refusal() {
        let mut reg = LootContainerRegistry::from_placements([
            LootContainerPlacement {
                object_path: "Synth.RedChest".into(),
                kind: LootContainerKind::RedWeaponChest,
                pos: [100.0, 0.0, 0.0],
                yaw_rad: 0.0,
            },
            LootContainerPlacement {
                object_path: "Synth.AmmoCrate".into(),
                kind: LootContainerKind::AmmoCrate,
                pos: [150.0, 0.0, 0.0],
                yaw_rad: 0.0,
            },
        ]);

        assert_eq!(reg.lid_open_fraction(1), 0.0);
        assert_eq!(reg.lid_open_fraction(999), 0.0);
        assert!(reg.open_container(999, 8, 7).is_none());

        let drops = reg.open_container(1, 8, 1234).expect("first open succeeds");
        assert_eq!(drops.len(), 2);
        assert_eq!(reg.get(1).unwrap().state, LootContainerOpenState::Opening(0.0));
        assert!(reg.get(1).unwrap().loot_spawned);
        assert_eq!(reg.lid_open_fraction(1), 0.0);

        // Double-open refusal does not reset progress or spawn duplicate drops.
        reg.step(0.275);
        assert!((reg.lid_open_fraction(1) - 0.5).abs() < 1e-4);
        assert!(reg.open_container(1, 8, 1234).is_none());
        assert!((reg.lid_open_fraction(1) - 0.5).abs() < 1e-4);

        // Open the ammo crate (0.35s) mid-way through chest opening and finish both.
        assert!(reg.open_container(2, 8, 1234).is_some());
        reg.step(0.275);
        assert_eq!(reg.get(1).unwrap().state, LootContainerOpenState::Open);
        assert_eq!(reg.lid_open_fraction(1), 1.0);
        assert!(matches!(reg.get(2).unwrap().state, LootContainerOpenState::Opening(_)));
        assert!((reg.lid_open_fraction(2) - (0.275 / 0.35)).abs() < 1e-3);

        reg.step(0.10);
        assert_eq!(reg.get(2).unwrap().state, LootContainerOpenState::Open);
        assert_eq!(reg.lid_open_fraction(2), 1.0);
        assert!(reg.open_container(2, 8, 1234).is_none());
    }

    #[test]
    fn deterministic_drop_generation_per_container_kind() {
        let all_kinds = [
            LootContainerKind::GoldenChest,
            LootContainerKind::RedWeaponChest,
            LootContainerKind::WhiteWeaponChest,
            LootContainerKind::AmmoCrate,
            LootContainerKind::Locker,
            LootContainerKind::MoneyBox,
            LootContainerKind::CardboardBox,
            LootContainerKind::TrashPile,
        ];

        let make_reg = || {
            LootContainerRegistry::from_placements(all_kinds.iter().enumerate().map(|(i, &kind)| {
                LootContainerPlacement {
                    object_path: format!("Synth.Container_{i}"),
                    kind,
                    pos: [(i as f32) * 100.0, 0.0, 0.0],
                    yaw_rad: 0.5,
                }
            }))
        };

        let mut a = make_reg();
        let mut b = make_reg();
        for (i, &kind) in all_kinds.iter().enumerate() {
            let id = (i + 1) as u32;
            let da = a.open_container(id, 12, 0xCAFE_BABE).expect("open a");
            let db = b.open_container(id, 12, 0xCAFE_BABE).expect("open b");
            assert_eq!(da, db, "drops must be deterministic for {kind:?}");
            assert!(!da.is_empty());
            for drop in &da {
                assert!(drop.origin.iter().all(|c| c.is_finite()));
                assert!(drop.velocity.iter().all(|c| c.is_finite()));
                assert!(drop.velocity[2] > 0.0, "drop must pop upward for {kind:?}");
            }
            match kind {
                LootContainerKind::GoldenChest
                | LootContainerKind::RedWeaponChest
                | LootContainerKind::WhiteWeaponChest => {
                    assert_eq!(da.len(), 2);
                    assert!(da.iter().all(|d| matches!(
                        d.item_kind,
                        ContainerDropItemKind::RolledWeapon
                            | ContainerDropItemKind::RolledShield
                            | ContainerDropItemKind::RolledGrenadeMod
                    )));
                    // Distinct spread origins for 2 popped items.
                    assert_ne!(da[0].origin, da[1].origin);
                }
                LootContainerKind::AmmoCrate => {
                    let ammo_n = da
                        .iter()
                        .filter(|d| matches!(d.item_kind, ContainerDropItemKind::AmmoBox))
                        .count();
                    let gren_n = da
                        .iter()
                        .filter(|d| matches!(d.item_kind, ContainerDropItemKind::GrenadePickup))
                        .count();
                    assert!((2..=3).contains(&ammo_n));
                    assert_eq!(gren_n, 1);
                }
                LootContainerKind::Locker => {
                    assert!(da.iter().any(|d| matches!(d.item_kind, ContainerDropItemKind::HealthVial)));
                    assert!(da.iter().any(|d| matches!(d.item_kind, ContainerDropItemKind::MoneyStack(v) if v > 0)));
                    assert!(da.iter().any(|d| matches!(d.item_kind, ContainerDropItemKind::AmmoBox)));
                }
                LootContainerKind::MoneyBox => {
                    assert!(da.iter().any(|d| matches!(d.item_kind, ContainerDropItemKind::MoneyStack(v) if v > 0)));
                }
                LootContainerKind::CardboardBox | LootContainerKind::TrashPile => {
                    assert!((1..=2).contains(&da.len()));
                }
            }
        }

        // Verify MoneyBox produces Eridium on at least some deterministic seeds.
        let mut saw_eridium = false;
        for seed in 0..64u64 {
            let mut m = LootContainerRegistry::from_placements([LootContainerPlacement {
                object_path: "Synth.MoneyBox".into(),
                kind: LootContainerKind::MoneyBox,
                pos: [0.0, 0.0, 0.0],
                yaw_rad: 0.0,
            }]);
            let drops = m.open_container(1, 10, seed).unwrap();
            if drops
                .iter()
                .any(|d| matches!(d.item_kind, ContainerDropItemKind::EridiumBar(n) if (1..=4).contains(&n)))
            {
                saw_eridium = true;
                break;
            }
        }
        assert!(saw_eridium, "MoneyBox should deterministically roll Eridium on some seeds");
    }

    #[test]
    fn nan_inf_and_invalid_input_guards() {
        let mut reg = LootContainerRegistry::from_containers(vec![
            LootContainer {
                id: 1,
                object_path: "Synth.Valid".into(),
                kind: LootContainerKind::RedWeaponChest,
                mesh_hint: LootContainerMeshHint::HyperionChest,
                pos: [100.0, 0.0, 0.0],
                yaw_rad: 0.0,
                state: LootContainerOpenState::Closed,
                loot_spawned: false,
            },
            LootContainer {
                id: 2,
                object_path: "Synth.CorruptPos".into(),
                kind: LootContainerKind::AmmoCrate,
                mesh_hint: LootContainerMeshHint::HyperionAmmo,
                pos: [f32::NAN, 0.0, 0.0],
                yaw_rad: 0.0,
                state: LootContainerOpenState::Closed,
                loot_spawned: false,
            },
            LootContainer {
                id: 3,
                object_path: "Synth.CorruptOpen".into(),
                kind: LootContainerKind::Locker,
                mesh_hint: LootContainerMeshHint::StorageLocker,
                pos: [120.0, 0.0, 0.0],
                yaw_rad: f32::INFINITY,
                state: LootContainerOpenState::Opening(f32::NAN),
                loot_spawned: true,
            },
        ]);

        assert!(reg.nearest_closed_in_range([f32::NAN, 0.0, 0.0], [1.0, 0.0, 0.0], 350.0).is_none());
        assert!(reg.nearest_closed_in_range([0.0, 0.0, 0.0], [f32::INFINITY, 0.0, 0.0], 350.0).is_none());
        assert!(reg.nearest_closed_in_range([0.0, 0.0, 0.0], [0.0, 0.0, 0.0], 350.0).is_none());
        assert!(reg.nearest_closed_in_range([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], f32::NAN).is_none());
        assert!(reg.nearest_closed_in_range([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], -50.0).is_none());
        assert!(reg.nearest_closed_in_range([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], 0.0).is_none());

        // Corrupt container 2 is refused on open; valid container 1 still opens.
        assert!(reg.open_container(2, 8, 1).is_none());
        assert!(reg.open_container(1, 8, 1).is_some());
        assert_eq!(reg.lid_open_fraction(3), 0.0);

        // Non-finite or non-positive dt does not corrupt Opening(0.0).
        for bad_dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0, 0.0] {
            reg.step(bad_dt);
            assert_eq!(reg.get(1).unwrap().state, LootContainerOpenState::Opening(0.0));
        }

        // Large finite dt finishes cleanly without NaN/Inf.
        reg.step(f32::MAX);
        assert_eq!(reg.get(1).unwrap().state, LootContainerOpenState::Open);
        assert_eq!(reg.lid_open_fraction(1), 1.0);
        assert_eq!(reg.get(3).unwrap().state, LootContainerOpenState::Open);

        // `Default` matches `new()` and assigns 1-based sequential IDs on fallback population.
        assert_eq!(LootContainerRegistry::default(), LootContainerRegistry::new());
        let fallback_default = LootContainerRegistry::default()
            .with_fallback_sanctuary_and_map_containers("Synth_P", [0.0, 0.0, 0.0], 0.0);
        assert_eq!(fallback_default.containers().first().map(|c| c.id), Some(1));
        assert_eq!(fallback_default.containers().get(1).map(|c| c.id), Some(2));
    }

    #[test]
    #[ignore = "reads installed Borderlands 2 map packages (Sanctuary_P, Ice_P, SouthernShelf_P)"]
    fn real_install_loot_container_census() {
        let root = std::env::var_os("OW_BL2_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
            });
        let install = crate::find_install(Path::new(&root)).expect("Borderlands 2 install");

        let maps = ["Sanctuary_P.upk", "Ice_P.upk", "SouthernShelf_P.upk"];
        for map_file in maps {
            let pkg_path = ow_core::install::resolve_or_join(&install.cooked, map_file)
                .expect("resolve map package path");
            let pkg = Package::load(&pkg_path).expect("load map package");
            let mut reg = LootContainerRegistry::extract_from_package(&pkg);
            println!(
                "{map_file}: total={} (RedWeaponChest={}, WhiteWeaponChest={}, AmmoCrate={}, Locker={}, MoneyBox={}, CardboardBox={}, TrashPile={})",
                reg.len(),
                reg.count_by_kind(LootContainerKind::RedWeaponChest),
                reg.count_by_kind(LootContainerKind::WhiteWeaponChest),
                reg.count_by_kind(LootContainerKind::AmmoCrate),
                reg.count_by_kind(LootContainerKind::Locker),
                reg.count_by_kind(LootContainerKind::MoneyBox),
                reg.count_by_kind(LootContainerKind::CardboardBox),
                reg.count_by_kind(LootContainerKind::TrashPile),
            );
            assert!(!reg.is_empty(), "{map_file} should contain extracted loot containers");

            let mut seen_ids = DetSet::new();
            for c in reg.containers() {
                assert!(seen_ids.insert(c.id), "duplicate container id in {map_file}");
                assert!(c.pos.iter().all(|v| v.is_finite()), "non-finite pos in {map_file}");
                assert!(c.yaw_rad.is_finite(), "non-finite yaw in {map_file}");
                assert_eq!(c.state, LootContainerOpenState::Closed);
                assert!(!c.loot_spawned);
            }

            // Exercise open + animation + double-open refusal on the first real container.
            let first_id = reg.containers()[0].id;
            let first_dur = reg.containers()[0].kind.open_duration_s();
            let drops = reg.open_container(first_id, 8, 2026).expect("open real container");
            assert!(!drops.is_empty());
            assert!(reg.open_container(first_id, 8, 2026).is_none());
            reg.step(first_dur + 0.05);
            assert_eq!(reg.lid_open_fraction(first_id), 1.0);
        }
    }

    #[test]
    fn wf5_animated_lid_kinematics_ease_out_pitch_glow_and_nan_safety() {
        let mut reg = LootContainerRegistry::from_placements([
            LootContainerPlacement {
                object_path: "Synth.GoldenChest_0".into(),
                kind: LootContainerKind::GoldenChest,
                pos: [100.0, 0.0, 0.0],
                yaw_rad: 0.0,
            },
            LootContainerPlacement {
                object_path: "Synth.RedChest_0".into(),
                kind: LootContainerKind::RedWeaponChest,
                pos: [200.0, 0.0, 0.0],
                yaw_rad: 0.0,
            },
            LootContainerPlacement {
                object_path: "Synth.AmmoCrate_0".into(),
                kind: LootContainerKind::AmmoCrate,
                pos: [300.0, 0.0, 0.0],
                yaw_rad: 0.0,
            },
            LootContainerPlacement {
                object_path: "Synth.StrongBox_0".into(),
                kind: LootContainerKind::MoneyBox,
                pos: [400.0, 0.0, 0.0],
                yaw_rad: 0.0,
            },
            LootContainerPlacement {
                object_path: "Synth.Locker_0".into(),
                kind: LootContainerKind::Locker,
                pos: [500.0, 0.0, 0.0],
                yaw_rad: 0.0,
            },
            LootContainerPlacement {
                object_path: "Synth.Cardboard_0".into(),
                kind: LootContainerKind::CardboardBox,
                pos: [600.0, 0.0, 0.0],
                yaw_rad: 0.0,
            },
        ]);

        // Closed state: 0.0 lid fraction and 0.0 pitch; Golden & Red chests keep subtle closed glow.
        let closed = reg.collect_transform_updates(10.0);
        assert_eq!(closed.len(), 6);
        for upd in &closed {
            assert_eq!(upd.lid_open_fraction, 0.0);
            assert_eq!(upd.lid_pitch_rad, 0.0);
            assert!((0.0..=1.0).contains(&upd.glow_intensity));
        }
        assert!(closed[0].glow_intensity > closed[1].glow_intensity);
        assert!(closed[1].glow_intensity > 0.0);
        assert_eq!(closed[2].glow_intensity, 0.0);
        assert_eq!(closed[3].glow_intensity, 0.0);
        assert_eq!(closed[4].glow_intensity, 0.0);
        assert_eq!(closed[5].glow_intensity, 0.0);

        // Open GoldenChest (id=1, dur=0.70s) at t=10.0 via timestamped open_container_at.
        let drops = reg.open_container_at(1, 8, 99, 10.0).expect("open golden chest");
        assert_eq!(drops.len(), 2);

        // Before start or NaN time -> safely clamped to 0.0, never NaN.
        let g = reg.get(1).unwrap();
        assert_eq!(g.lid_open_fraction_at(9.5), 0.0);
        assert_eq!(g.lid_open_fraction_at(f64::NAN), 0.0);
        assert_eq!(g.lid_open_fraction_at(f64::INFINITY), 0.0);
        assert_eq!(g.lid_pitch_rad(f64::NAN), 0.0);

        // Mid-open (50% linear = 0.35s elapsed): cubic ease-out is 1 - 0.5^3 = 0.875 (> 0.5 linear).
        let mid_frac = g.lid_open_fraction_at(10.35);
        assert!((mid_frac - 0.875).abs() < 1e-4, "expected 0.875 ease-out, got {mid_frac}");
        assert!((reg.lid_open_fraction_at(1, 10.35) - 0.875).abs() < 1e-4);
        let mid_pitch = g.lid_pitch_rad(10.35);
        assert!((mid_pitch - 0.875 * LootContainerKind::GoldenChest.max_lid_pitch_rad()).abs() < 1e-4);

        // Monotonic progression from 0.0 -> 1.0 over open_duration_s.
        let mut prev = -1.0_f32;
        for step in 0..=10 {
            let t = 10.0 + (step as f64) * 0.08;
            let f = g.lid_open_fraction_at(t);
            assert!(f.is_finite() && (0.0..=1.0).contains(&f));
            assert!(f >= prev, "ease-out must be monotonic: {prev} -> {f}");
            prev = f;
        }
        assert_eq!(g.lid_open_fraction_at(11.0), 1.0);
        assert!((g.lid_pitch_rad(11.0) - LootContainerKind::GoldenChest.max_lid_pitch_rad()).abs() < 1e-5);

        // step_at(now_s) transitions OpeningSince -> Open once open_duration_s elapses.
        assert_eq!(reg.step_at(10.35), 0);
        assert!(!reg.get(1).unwrap().is_open());
        assert_eq!(reg.step_at(11.0), 1);
        assert!(reg.get(1).unwrap().is_open());
        assert_eq!(reg.lid_open_fraction(1), 1.0);
        assert_eq!(reg.get(1).unwrap().lid_open_fraction(), 1.0);

        // Also test step()-driven Opening(elapsed) on RedWeaponChest + all other kinds.
        for id in 2..=6 {
            assert!(reg.open_container(id, 8, 77).is_some());
        }
        reg.step(0.275); // Red chest 50% linear -> 0.875 ease-out; AmmoCrate 78.6% -> ~0.99; Cardboard/Money/Locker >= 78%.
        let updates = reg.collect_transform_updates(11.0);
        assert_eq!(updates[0].lid_open_fraction, 1.0);
        assert_eq!(updates[0].glow_intensity, 1.0);
        assert!((updates[1].lid_open_fraction - 0.875).abs() < 1e-4);
        assert!(updates[1].glow_intensity > closed[1].glow_intensity);
        // Distinct realistic open angles across container kinds once fully open.
        reg.step(1.0);
        let full = reg.collect_transform_updates(12.0);
        for upd in &full {
            assert_eq!(upd.lid_open_fraction, 1.0);
            assert!(
                upd.lid_pitch_rad > 0.5 && upd.lid_pitch_rad < std::f32::consts::PI,
                "unrealistic lid pitch {} rad for {:?}",
                upd.lid_pitch_rad,
                upd.kind
            );
        }
        // Cardboard flaps open wider than StrongBox upright 90 deg lid.
        assert!(full[5].lid_pitch_rad > full[3].lid_pitch_rad);
    }

    #[test]
    fn wf5_extract_map_loot_containers_from_packages_handles_missing_and_synthetic_files() {
        let missing_dir = PathBuf::from("nonexistent_cooked_dir_wf5_synthetic");
        let empty = extract_map_loot_containers_from_packages(
            &missing_dir,
            &[
                PathBuf::from("MissingMap_P.upk"),
                PathBuf::from(""),
            ],
        );
        assert!(empty.is_empty());

        // Also verify GoldenChest hint classification directly on a synthetic package.
        let mut b = PackageBuilder::new_empty();
        let pkg_willow = b.add_import("Core", "Package", 0, "WillowGame");
        let cls_wio = b.add_import("Core", "Class", pkg_willow, "WillowInteractiveObject");
        let pkg_defs = b.add_import("Core", "Package", 0, "SynthTown");
        let def_gold = b.add_import("WillowGame", "InteractiveObjectDefinition", pkg_defs, "SynthGoldenChest");
        let t_gold = b.object_tag("InteractiveObjectDefinition", def_gold);
        let p_gold = actor_payload(&mut b, [10.0, 20.0, 30.0], 0, &[t_gold]);
        b.add_export(cls_wio, "WillowInteractiveObject_Golden_0", p_gold);
        let pkg = Package::from_decoded(PathBuf::from("SynthGold.upk"), "SynthGold".into(), b.build())
            .expect("synthetic golden package parses");
        let reg = LootContainerRegistry::extract_from_package(&pkg);
        assert_eq!(reg.len(), 1);
        assert_eq!(reg.containers()[0].kind, LootContainerKind::GoldenChest);
        assert_eq!(reg.containers()[0].open_prompt(), "[E] OPEN GOLDEN CHEST");
    }

    #[test]
    #[ignore = "reads installed Borderlands 2 Sanctuary map & sublevel packages"]
    fn real_install_sanctuary_loot_container_extraction() {
        let root = std::env::var_os("OW_BL2_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
            });
        let install = crate::find_install(Path::new(&root)).expect("Borderlands 2 install");

        let sanctuary_pkgs: Vec<PathBuf> = [
            "Sanctuary_P.upk",
            "Sanctuary_Dynamic.upk",
            "Sanctuary_Combat.upk",
            "Sanctuary_Side.upk",
            "Sanctuary_Land.upk",
            "Sanctuary_Outer.upk",
        ]
        .into_iter()
        .map(PathBuf::from)
        .collect();

        let placements = extract_map_loot_containers_from_packages(&install.cooked, &sanctuary_pkgs);
        let reg = LootContainerRegistry::from_placements(placements.clone());
        println!(
            "Sanctuary (P + sublevels): total={} (GoldenChest={}, RedWeaponChest={}, WhiteWeaponChest={}, AmmoCrate={}, Locker={}, MoneyBox={}, CardboardBox={}, TrashPile={})",
            reg.len(),
            reg.count_by_kind(LootContainerKind::GoldenChest),
            reg.count_by_kind(LootContainerKind::RedWeaponChest),
            reg.count_by_kind(LootContainerKind::WhiteWeaponChest),
            reg.count_by_kind(LootContainerKind::AmmoCrate),
            reg.count_by_kind(LootContainerKind::Locker),
            reg.count_by_kind(LootContainerKind::MoneyBox),
            reg.count_by_kind(LootContainerKind::CardboardBox),
            reg.count_by_kind(LootContainerKind::TrashPile),
        );
        // Verify smooth transform updates produce finite, clamped values for every extracted container.
        let updates = reg.collect_transform_updates(0.0);
        assert_eq!(updates.len(), reg.len());
        for u in &updates {
            assert!(u.lid_open_fraction.is_finite() && (0.0..=1.0).contains(&u.lid_open_fraction));
            assert!(u.lid_pitch_rad.is_finite() && u.lid_pitch_rad >= 0.0);
            assert!(u.glow_intensity.is_finite() && (0.0..=1.0).contains(&u.glow_intensity));
        }
        assert!(
            reg.len() >= 20,
            "expected Sanctuary extraction to find containers, got {}",
            reg.len()
        );
    }

    #[test]
    fn smashable_segment_query_hits_mid_ray_and_rejects_behind() {
        let reg = LootContainerRegistry::from_placements(vec![
            LootContainerPlacement {
                object_path: "Test.BullymongPile_Behind".into(),
                kind: LootContainerKind::TrashPile,
                pos: [-40.0, 0.0, 0.0],
                yaw_rad: 0.0,
            },
            LootContainerPlacement {
                object_path: "Test.BullymongPile_Near".into(),
                kind: LootContainerKind::TrashPile,
                pos: [300.0, 0.0, 0.0],
                yaw_rad: 0.0,
            },
            LootContainerPlacement {
                object_path: "Test.BullymongPile_Far".into(),
                kind: LootContainerKind::TrashPile,
                pos: [900.0, 0.0, 0.0],
                yaw_rad: 0.0,
            },
        ]);
        // Long open-air shot (end_point 4200 uu away behind both piles) must hit the near pile first.
        let near_id = reg
            .nearest_closed_smashable_on_segment([0.0, 0.0, 35.0], [4200.0, 0.0, 35.0], 55.0)
            .expect("mid-ray smashable hit");
        assert_eq!(reg.get(near_id).unwrap().object_path, "Test.BullymongPile_Near");

        // Short forward melee swing must NOT hit the pile sitting behind the player.
        assert_eq!(
            reg.nearest_closed_smashable_on_segment([0.0, 0.0, 35.0], [160.0, 0.0, 35.0], 85.0),
            None
        );
    }
}
