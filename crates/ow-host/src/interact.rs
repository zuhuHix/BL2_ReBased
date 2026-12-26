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

use ow_core::num::{acos_f64, cos_f64, sin_f64, sqrt_f64, tan_f64};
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
use crate::loadout::WeaponFamily;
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
            let denom = depth * tan_half_fov;
            let in_front = depth.is_finite() && depth > 0.0 && denom.is_finite() && denom > 1e-12;
            let (x, y) = if in_front {
                let px = dot(to, right) / denom;
                let py = dot(to, up) / denom;
                if px.is_finite() && py.is_finite() {
                    (px, py)
                } else {
                    (0.0, 0.0)
                }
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
        let usable = choice.usable.and_then(|i| raw_hits.get(i).and_then(|h| h.actor));
        let distance = choice.usable.and_then(|i| raw_hits.get(i).map(|h| h.distance));
        let trade_proxy = choice
            .trade_proxy
            .and_then(|i| raw_hits.get(i).and_then(|h| h.actor));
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
    if sq.is_finite() && sq > 1e-8 {
        let len = sqrt_f64(f64::from(sq)) as f32;
        if len.is_finite() && len > 1e-6 {
            let inv = 1.0 / len;
            let out = [a[0] * inv, a[1] * inv, a[2] * inv];
            if out.iter().all(|c| c.is_finite()) {
                return out;
            }
        }
    }
    a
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

/// Minimum forward-cone cosine for [`LootContainerRegistry::nearest_closed_in_range`] (~23.1 deg half-angle;
/// tight enough that looking down at an opened chest does not reach past it to closed wall lockers off-axis;
/// **UNVERIFIED** host stand-in).
pub const LOOT_CONTAINER_AIM_CONE_MIN_DOT: f32 = 0.92;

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
    /// True when this container is a smashable Bullymong/Bonerfart pile (`BullymongPile`).
    pub const fn is_bullymong_pile_hint(hint: LootContainerMeshHint) -> bool {
        matches!(hint, LootContainerMeshHint::BullymongPile)
    }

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

    /// Cooked Borderlands 2 `Open` `AnimSequence` duration in seconds for this container's primary
    /// archetype (`Glacial_P.upk` / `Glacial_Dynamic.upk` / `Startup.upk`; live-game playback
    /// rate overrides remain **UNVERIFIED**).
    ///
    /// Prefer [`LootContainer::open_duration_s`] or [`LootContainerMeshHint::open_duration_s`] when
    /// the exact skeletal archetype (`HyperionAmmo` vs `DahlAmmo`, `HyperionChest` vs
    /// `TreasureChest`, `Dumpster` vs `Toilet` vs `BullymongPile`, etc.) is known.
    pub const fn open_duration_s(&self) -> f32 {
        match self {
            // `Anim_TreasureChest` `Open`: 60 frames @ 16.35 fps (`SequenceLength = 3.6697s`, clip = 3.6086s).
            LootContainerKind::GoldenChest | LootContainerKind::WhiteWeaponChest => 3.6086,
            // `Anim_HyperionChest` `Open`: 73 frames @ 30.00 fps (`SequenceLength = 2.4333s`, clip = 2.4000s).
            LootContainerKind::RedWeaponChest => 2.40,
            // `Anim_HyperionAmmoLocker` `Open`: 50 frames @ 30.00 fps (`SequenceLength = 1.6667s`, clip = 1.6333s).
            LootContainerKind::AmmoCrate => 1.6333,
            // `Anim_StorageLocker` `Open`: 16 frames @ 30.00 fps (`SequenceLength = 0.5333s`, clip = 0.5000s).
            LootContainerKind::Locker => 0.50,
            // `Anim_StrongBox` `Open`: 27 frames @ 30.00 fps (`SequenceLength = 0.9000s`, clip = 0.8667s).
            LootContainerKind::MoneyBox => 0.8667,
            // `Anim_CardboardBox` `Open`: 26 frames @ 30.00 fps (`SequenceLength = 0.8667s`, clip = 0.8333s).
            LootContainerKind::CardboardBox => 0.8333,
            // `Anim_BullymongPile` `Open`: 151 frames @ 30.00 fps (`SequenceLength = 5.0333s`, clip = 5.0000s).
            LootContainerKind::TrashPile => 5.00,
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
            Self::HyperionMinibox => &["Skel_HyperionMiscLocker", "Skel_StorageLocker"],
            Self::HyperionSmallBox => &["Skel_Hyperion_Misc2", "Skel_CardboardBox"],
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
            Self::HyperionMinibox => &["Anim_HyperionMiscLocker"],
            Self::HyperionSmallBox => &["Anim_Hyperion_Misc2"],
            Self::Mailbox => &["Anim_Mailbox"],
            Self::StorageLocker => &["Anim_StorageLocker"],
            Self::StrongBox => &["Anim_StrongBox"],
            Self::Toilet => &["Anim_Toilet"],
            Self::TreasureChest => &["Anim_TreasureChest"],
        }
    }

    /// Exact cooked `Open` `AnimSequence` clip duration `(NumFrames - 1) / FrameRate` in seconds
    /// measured from `Glacial_P.upk` / `Glacial_Dynamic.upk` / `Startup.upk` (runtime playback
    /// rate overrides remain **UNVERIFIED**).
    pub const fn open_duration_s(self) -> f32 {
        match self {
            Self::BullymongPile => 5.00,
            Self::CardboardBox => 0.8333,
            Self::CashBox => 0.7667,
            Self::DahlAmmo => 1.20,
            Self::Dumpster => 0.80,
            Self::HyperionAmmo => 1.6333,
            Self::HyperionChest => 2.40,
            Self::HyperionMinibox => 1.2333,
            Self::HyperionSmallBox => 2.00,
            Self::Mailbox => 1.2667,
            Self::StorageLocker => 0.50,
            Self::StrongBox => 0.8667,
            Self::Toilet => 0.4667,
            Self::TreasureChest => 3.6086,
        }
    }

    /// Fallback local `(offset_uu, local_yaw_deg, pitch_deg)` on the fully-open container tray for
    /// `socket_name` when no live [`crate::loot_meshes::ContainerSocketPoseTable`] is loaded (such
    /// as in synthetic unit tests or before cooked skeletons finish loading).
    ///
    /// Coordinates match the cooked `open_fraction = 1.0` `SkeletalMeshSocket` poses audited from
    /// `Glacial_P.upk` / `Glacial_Dynamic.upk` / `Startup.upk` so perched drops always land cleanly
    /// on top of each unfolded tray rather than bunching inside the closed chassis (**UNVERIFIED**
    /// runtime parity).
    pub fn fallback_socket_local_pose(
        self,
        socket_name: Option<&str>,
        idx: usize,
        count: usize,
    ) -> ([f32; 3], f32, f32) {
        let sock = socket_name.unwrap_or("").trim();
        let eq = |name: &str| sock.eq_ignore_ascii_case(name);
        match self {
            // `Skel_HyperionAmmoLocker` (chassis z = 0..62.4 uu):
            // Trey02 (right wing, y ≈ +67), Trey01 (left wing, y ≈ -61.5), Trey03 (center raised).
            Self::HyperionAmmo => {
                if eq("Ammo3") {
                    ([20.2, 67.3, 60.8], 90.0, 0.0)
                } else if eq("Ammo4") {
                    ([-11.0, 66.8, 60.8], 90.0, 0.0)
                } else if eq("Ammo5") {
                    ([-7.5, -61.7, 60.8], 270.0, 0.0)
                } else if eq("Ammo6") {
                    ([21.2, -61.2, 60.8], 270.0, 0.0)
                } else if eq("health1") {
                    ([-11.7, 0.7, 58.1], 270.0, 0.0)
                } else if eq("Health2") {
                    ([12.0, 2.2, 52.6], 270.0, 0.0)
                } else {
                    const SLOTS: [([f32; 3], f32); 6] = [
                        ([20.2, 67.3, 60.8], 90.0),
                        ([-11.0, 66.8, 60.8], 90.0),
                        ([-7.5, -61.7, 60.8], 270.0),
                        ([21.2, -61.2, 60.8], 270.0),
                        ([-11.7, 0.7, 58.1], 270.0),
                        ([12.0, 2.2, 52.6], 270.0),
                    ];
                    let (p, y) = SLOTS[idx % SLOTS.len()];
                    (p, y, 0.0)
                }
            }
            // `Skel_DahlChest_Ammo`: 2x3 ammo tray at z = 44.0 uu.
            Self::DahlAmmo => {
                if eq("Ammo1") {
                    ([-13.1, 0.0, 44.0], 270.6, 0.0)
                } else if eq("Ammo2") {
                    ([16.0, 43.1, 44.0], 270.6, 0.0)
                } else if eq("Ammo3") {
                    ([16.8, -40.9, 44.0], 270.6, 0.0)
                } else if eq("Ammo4") {
                    ([16.5, 0.1, 44.0], 270.6, 0.0)
                } else if eq("Ammo5") {
                    ([-13.3, -42.3, 44.0], 270.6, 0.0)
                } else if eq("Ammo6") {
                    ([-14.2, 42.2, 44.0], 270.6, 0.0)
                } else {
                    const SLOTS: [[f32; 3]; 6] = [
                        [-13.1, 0.0, 44.0],
                        [16.0, 43.1, 44.0],
                        [16.8, -40.9, 44.0],
                        [16.5, 0.1, 44.0],
                        [-13.3, -42.3, 44.0],
                        [-14.2, 42.2, 44.0],
                    ];
                    (SLOTS[idx % SLOTS.len()], 270.6, 0.0)
                }
            }
            // `Skel_StorageLocker` (tall locker z = 0..184.4 uu): shelf sockets at z = 61..98 uu.
            Self::StorageLocker => {
                if eq("Ammo1") {
                    ([1.2, 5.8, 61.5], 3.5, 0.0)
                } else if eq("Gun1") {
                    ([1.2, -4.6, 97.7], 90.0, 0.0)
                } else if eq("Shield") {
                    ([6.4, -4.6, 97.7], 90.0, 0.0)
                } else if eq("Grenade") {
                    ([-5.7, -7.6, 66.7], 329.6, 0.0)
                } else {
                    let z = if idx % 2 == 0 { 61.5 } else { 97.7 };
                    ([1.2, 0.0, z], 0.0, 0.0)
                }
            }
            // `Skel_HyperionMiscLocker` (chassis z = 0..36 uu; `Table` bone rises to z = 49.35 uu).
            Self::HyperionMinibox => ([0.2, 0.0, 49.3], 0.0, 0.0),
            // `Skel_Hyperion_Misc2`: `Shelf` slides forward to x ≈ +37.2 uu across 3 shelf levels.
            Self::HyperionSmallBox => {
                if eq("Ammo1") {
                    ([37.2, 1.2, 38.3], 90.0, 0.0)
                } else if eq("Ammo2") {
                    ([37.2, -0.8, 61.1], 270.9, 0.0)
                } else if eq("Ammo3") {
                    ([37.2, -1.0, 16.6], 271.2, 0.0)
                } else {
                    const SLOTS: [[f32; 3]; 3] = [
                        [37.2, 1.2, 38.3],
                        [37.2, -0.8, 61.1],
                        [37.2, -1.0, 16.6],
                    ];
                    (SLOTS[idx % SLOTS.len()], 90.0, 0.0)
                }
            }
            // `Skel_HyperionChest` (chassis z = 0..87.1 uu; unfolded panels at z = 94..164 uu).
            Self::HyperionChest => {
                if eq("Gun1") {
                    ([34.3, -15.3, 94.4], 163.6, 0.0)
                } else if eq("Gun2") {
                    ([-19.6, 76.1, 109.7], 359.8, 0.0)
                } else if eq("Ammo1") {
                    ([-12.6, -95.4, 106.2], 282.5, 0.0)
                } else if eq("Ammo2") {
                    ([-5.3, -128.1, 105.5], 282.5, 0.0)
                } else if eq("Ammo3") {
                    ([-0.4, 159.4, 120.3], 96.7, 0.0)
                } else if eq("Ammo4") {
                    ([-1.0, 164.6, 163.9], 96.7, 0.0)
                } else if eq("Grenade1") {
                    ([-16.6, -147.6, 119.1], 291.3, 0.0)
                } else if eq("Grenade2") {
                    ([-30.2, -86.2, 119.5], 282.5, 0.0)
                } else {
                    let spread = spread_centered(idx, count, 48.0);
                    ([0.0, spread, 96.0], 0.0, 0.0)
                }
            }
            // `Skel_TreasureChest` (chassis z = 0..71.9 uu; raised bottom + left/right side shelves).
            Self::TreasureChest => {
                if eq("Gun1") {
                    ([40.0, -5.6, 85.6], 269.9, 0.0)
                } else if eq("Gun2") {
                    ([-40.0, 20.3, 70.7], 89.9, 0.0)
                } else if eq("Ammo1") {
                    ([-166.5, -11.2, 96.1], 0.0, 0.0)
                } else if eq("Ammo2") {
                    ([-128.6, -8.2, 94.3], 0.0, 0.0)
                } else if eq("Ammo3") {
                    ([-166.1, 16.8, 79.9], 0.0, 0.0)
                } else if eq("Ammo4") {
                    ([-129.0, 23.2, 76.2], 0.0, 0.0)
                } else if eq("Grenade1") {
                    ([127.1, -8.8, 94.3], 0.0, 0.0)
                } else if eq("Grenade2") {
                    ([164.5, -10.1, 95.0], 0.0, 0.0)
                } else if eq("Grenade3") {
                    ([127.0, 20.6, 77.3], 1.5, 0.0)
                } else if eq("Grenade4") {
                    ([164.5, 19.3, 78.0], 0.0, 0.0)
                } else {
                    let spread = spread_centered(idx, count, 64.0);
                    ([spread, 0.0, 82.0], 0.0, 0.0)
                }
            }
            // `Skel_Dumpster` (chassis z = 0..110.4 uu; interior rim shelf at z = 83..94 uu).
            Self::Dumpster => {
                if eq("Ammo1") {
                    ([-70.2, -24.2, 83.6], 132.0, 0.0)
                } else if eq("Ammo2") {
                    ([61.6, 16.3, 90.0], 1.3, 0.0)
                } else if eq("Gun1") {
                    ([-25.2, 9.1, 93.1], 69.4, 0.0)
                } else if eq("Gun2") {
                    ([24.8, 7.1, 93.8], 286.0, 0.0)
                } else {
                    let spread = spread_centered(idx, count, 50.0);
                    ([spread, 0.0, 88.0], 0.0, 0.0)
                }
            }
            // `Skel_Mailbox` (post + box z = -16.3..138.3 uu; compartment floor at z = 96.8 uu).
            Self::Mailbox => ([5.1, 2.5, 96.8], 91.1, 0.0),
            // `Skel_Toilet` (z = 0..68.6 uu; seat/bowl socket at z = 19.6 uu).
            Self::Toilet => ([0.5, 4.7, 19.6], 156.3, 0.0),
            // `Skel_StrongBox` (z = -0.1..46.2 uu; interior base socket at z ≈ 3.75..4.0 uu).
            Self::StrongBox => ([0.0, 0.0, 4.0], 0.0, 0.0),
            // `Skel_CashBox` (z = 0..23.4 uu; interior tray socket at z ≈ 2.5 uu).
            Self::CashBox => ([0.0, 0.0, 2.5], 0.0, 0.0),
            // `Skel_CardboardBox` (z = 0..20.4 uu; hollow box floor at z = 1.0..5.2 uu).
            Self::CardboardBox => {
                if eq("Gun") {
                    ([-0.2, 0.1, 5.2], 1.6, 0.0)
                } else {
                    ([0.3, 0.1, 1.0], 1.6, 0.0)
                }
            }
            // `Skel_BullymongPile` ejects drops rather than perching; fallback stays above ground.
            Self::BullymongPile => ([0.0, 0.0, 20.0], 0.0, 0.0),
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
            Self::HyperionMinibox => "Ak_Play_Hyperion_Misc_Locker_Open",
            Self::HyperionSmallBox => "Ak_Play_Hyperion_SmallAmmo_Open",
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
        } else if combined.contains("hyperionminibox")
            || combined.contains("hyperion_minibox")
            || combined.contains("hyperionmisclocker")
        {
            Self::HyperionMinibox
        } else if combined.contains("hyperionsmallbox")
            || combined.contains("hyperion_smallbox")
            || combined.contains("hyperion_misc2")
        {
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

fn spread_centered(idx: usize, count: usize, half_span: f32) -> f32 {
    if count <= 1 {
        0.0
    } else {
        let t = (idx as f32) / ((count - 1) as f32) * 2.0 - 1.0;
        t * half_span
    }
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

    /// Exact cooked `Open` `AnimSequence` duration in seconds for this container's skeletal
    /// archetype (uses [`LootContainerKind::GoldenChest`] `3.6086 s` for the Sanctuary Golden
    /// Chest and [`LootContainerMeshHint::open_duration_s`] for every other archetype).
    pub const fn open_duration_s(&self) -> f32 {
        if matches!(self.kind, LootContainerKind::GoldenChest) {
            LootContainerKind::GoldenChest.open_duration_s()
        } else {
            self.mesh_hint.open_duration_s()
        }
    }

    /// Linear un-eased open progress in `0.0..=1.0`, NaN-safe and clamped.
    fn raw_open_fraction(&self, now_s: f64) -> f32 {
        match self.state {
            LootContainerOpenState::Closed => 0.0,
            LootContainerOpenState::Open => 1.0,
            LootContainerOpenState::Opening(elapsed_s) => {
                let dur = self.open_duration_s();
                if !elapsed_s.is_finite() || !dur.is_finite() || dur <= 0.0 {
                    0.0
                } else {
                    (elapsed_s / dur).clamp(0.0, 1.0)
                }
            }
            LootContainerOpenState::OpeningSince(started_s) => {
                let dur = f64::from(self.open_duration_s());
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
    /// [`Self::linear_open_fraction_at`] (for cooked skeletal `Open` clips) or
    /// [`Self::lid_open_fraction_at`] (for eased procedural lid pitch) with the current world
    /// timestamp `now_s`.
    pub fn lid_open_fraction(&self) -> f32 {
        self.raw_open_fraction(0.0)
    }

    /// Exact linear cooked animation open progress in `0.0..=1.0` (`0.0` closed -> `1.0` open over
    /// [`Self::open_duration_s`], NaN-safe and clamped).
    ///
    /// Cooked UE3 `Open` `AnimSequence` clips already bake artist easing into their keyframes, so
    /// skeletal container playback and socket tracking advance linearly with world time.
    pub fn linear_open_fraction_at(&self, now_s: f64) -> f32 {
        self.raw_open_fraction(now_s)
    }

    /// Smooth ease-out lid/door open progress in `0.0..=1.0` (`0.0` closed -> `1.0` open over
    /// [`Self::open_duration_s`], NaN-safe and clamped; **UNVERIFIED** host stand-in).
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
    ///
    /// Emits exact 1:1 linear `lid_open_fraction` so GPU skeletal `Open` clips play at their
    /// authentic cooked `SequenceLength` speed (without triple-speed cubic easing), while keeping
    /// `lid_pitch_rad` and `glow_intensity` smooth-eased.
    pub fn transform_update(&self, now_s: f64) -> LootContainerTransformUpdate {
        let linear_frac = self.raw_open_fraction(now_s);
        let eased_frac = ease_out_cubic(linear_frac);
        let lid_pitch_rad = eased_frac * self.kind.max_lid_pitch_rad();
        let glow_intensity = self.kind.glow_intensity_at(eased_frac);
        LootContainerTransformUpdate {
            id: self.id,
            kind: self.kind,
            mesh_hint: self.mesh_hint,
            pos: self.pos,
            yaw_rad: self.yaw_rad,
            lid_open_fraction: linear_frac,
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

/// One deterministic 3D loot drop produced by [`LootContainerRegistry::open_container`].
///
/// For cabinets, lockers, safes, boxes, ammo crates, dumpsters, mailboxes, toilets, and weapon
/// chests, `is_perched` is `true`, `velocity` is `[0.0; 3]`, and `attachment_socket` names the
/// cooked `SkeletalMeshSocket` on the container's skeleton (`Ammo1`, `Gun1`, `Shield`, `Grenade`,
/// etc.). Only `BullymongPile` sets `is_perched = false`, `attachment_socket = None`, and a
/// non-zero parabolic ejection `velocity`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContainerLootDropSpec {
    pub origin: [f32; 3],
    pub velocity: [f32; 3],
    pub item_kind: ContainerDropItemKind,
    /// Cooked `SkeletalMeshSocket` name on the container's skeleton, or `None` for floor-ejected
    /// drops (`BullymongPile`).
    pub attachment_socket: Option<&'static str>,
    /// `true` when this drop rests stationary inside the container (never auto-vacuumed on
    /// walk-over); `false` only for parabolic-ejected drops (`BullymongPile`).
    pub is_perched: bool,
}

impl ContainerLootDropSpec {
    /// Returns the cooked `SkeletalMeshSocket` name where this drop perches, or `None` when
    /// floor-ejected (`BullymongPile`).
    pub const fn attachment_socket(&self) -> Option<&'static str> {
        self.attachment_socket
    }

    /// Returns `true` when this drop rests stationary on an interior container shelf/socket.
    pub const fn is_perched(&self) -> bool {
        self.is_perched
    }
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
        let mesh_hint = container.mesh_hint;
        let object_path = container.object_path.clone();
        let path_hash = container_fnv1a_64(object_path.as_bytes());

        container.state = LootContainerOpenState::Opening(0.0);
        container.loot_spawned = true;

        let mut rng = container_mix_u64(
            rng_seed
                ^ path_hash
                ^ (u64::from(id).wrapping_mul(0x9E37_79B9_7F4A_7C15))
                ^ (u64::from(player_level).wrapping_mul(0xBF58_476D_1CE4_E5B9)),
        );
        let rolled = roll_container_drop_kinds(kind, mesh_hint, &object_path, player_level, &mut rng);

        let fwd_x = cos_f64(yaw);
        let fwd_y = sin_f64(yaw);
        let right_x = -fwd_y;
        let right_y = fwd_x;
        let z_off = f64::from(kind.pop_origin_z_offset());
        let count = rolled.len();
        let is_ejected = mesh_hint == LootContainerMeshHint::BullymongPile;

        let mut drops = Vec::with_capacity(count);
        for (idx, (item_kind, attachment_socket)) in rolled.into_iter().enumerate() {
            let spread_t = if count <= 1 {
                0.0
            } else {
                (idx as f64) / ((count - 1) as f64) * 2.0 - 1.0
            };

            if is_ejected {
                rng = container_mix_u64(rng);
                let r_fwd = ((rng & 0xFFFF) as f64) / 65535.0;
                let r_up = (((rng >> 16) & 0xFFFF) as f64) / 65535.0;
                let r_lat = (((rng >> 32) & 0xFFFF) as f64) / 65535.0 - 0.5;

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
                    attachment_socket: None,
                    is_perched: false,
                });
            } else {
                // Stationary container shelf placement: zero launch velocity, perched on the
                // container's cooked `attachment_socket` tray pose (`open_fraction = 1.0` fallback
                // when no live skeletal `ContainerSocketPoseTable` overrides the pose).
                let (local_off, _local_yaw_deg, _local_pitch_deg) =
                    mesh_hint.fallback_socket_local_pose(attachment_socket, idx, count);
                let lx = f64::from(local_off[0]);
                let ly = f64::from(local_off[1]);
                let lz = f64::from(local_off[2]);
                let origin = [
                    (f64::from(pos[0]) + fwd_x * lx + right_x * ly) as f32,
                    (f64::from(pos[1]) + fwd_y * lx + right_y * ly) as f32,
                    (f64::from(pos[2]) + lz) as f32,
                ];
                drops.push(ContainerLootDropSpec {
                    origin,
                    velocity: [0.0, 0.0, 0.0],
                    item_kind,
                    attachment_socket,
                    is_perched: true,
                });
            }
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

    /// Opens closed container `id` at world timestamp `now_s` and overrides each perched drop's
    /// `origin` with the exact world position returned by `eval_socket(mesh_hint, pos, yaw_rad,
    /// socket_name)` (e.g. backed by [`crate::loot_meshes::ContainerSocketPoseTable`]).
    ///
    /// Falls back cleanly to [`LootContainerMeshHint::fallback_socket_local_pose`] whenever
    /// `eval_socket` returns `None` or a non-finite coordinate.
    pub fn open_container_at_with_socket_pose<F>(
        &mut self,
        id: u32,
        player_level: u8,
        rng_seed: u64,
        now_s: f64,
        mut eval_socket: F,
    ) -> Option<Vec<ContainerLootDropSpec>>
    where
        F: FnMut(LootContainerMeshHint, [f32; 3], f32, &str) -> Option<[f32; 3]>,
    {
        let (mesh_hint, pos, yaw_rad) = {
            let c = self.get(id)?;
            (c.mesh_hint, c.pos, c.yaw_rad)
        };
        let mut drops = self.open_container_at(id, player_level, rng_seed, now_s)?;
        for drop in &mut drops {
            if drop.is_perched
                && let Some(sock) = drop.attachment_socket
                && let Some(sock_pos) = eval_socket(mesh_hint, pos, yaw_rad, sock)
                && sock_pos.iter().all(|v| v.is_finite())
            {
                drop.origin = sock_pos;
            }
        }
        Some(drops)
    }

    /// Advances all [`LootContainerOpenState::Opening`] animations smoothly by `dt` seconds, transitioning to
    /// [`LootContainerOpenState::Open`] once [`LootContainer::open_duration_s`] elapses.
    ///
    /// Ignores non-finite or non-positive `dt`.
    pub fn step(&mut self, dt: f32) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        for c in &mut self.containers {
            if let LootContainerOpenState::Opening(elapsed_s) = c.state {
                let dur = c.open_duration_s();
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
                let dur = f64::from(c.open_duration_s());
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
    /// For containers opened via [`Self::open_container_at`], call [`Self::linear_open_fraction_at`]
    /// or [`Self::lid_open_fraction_at`] (or finalize via [`Self::step_at`]).
    pub fn lid_open_fraction(&self, id: u32) -> f32 {
        self.get(id).map_or(0.0, LootContainer::lid_open_fraction)
    }

    /// Returns exact linear cooked animation open progress (`0.0..=1.0`) for container `id` at
    /// world time `now_s`.
    pub fn linear_open_fraction_at(&self, id: u32, now_s: f64) -> f32 {
        self.get(id).map_or(0.0, |c| c.linear_open_fraction_at(now_s))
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

    // Explicit Hyperion mini/small box matching BEFORE `CARDBOARD_BOX` so `HyperionMinibox` is
    // never dropped and `HyperionSmallbox` is never misclassified as `CardboardBox`.
    if combined.contains("hyperionminibox")
        || combined.contains("hyperion_minibox")
        || combined.contains("hyperionmisclocker")
    {
        return Some(LootContainerKind::MoneyBox);
    }
    if combined.contains("hyperionsmallbox")
        || combined.contains("hyperion_smallbox")
        || combined.contains("hyperion_misc2")
    {
        return Some(LootContainerKind::Locker);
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
    if !rad.is_finite() {
        return 0.0;
    }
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

/// Rolls cooked `Startup.upk` / `Glacial_P.upk` container loot configurations and exact
/// `SkeletalMeshSocket` attachment names (`None` only for floor-ejected `BullymongPile`;
/// **UNVERIFIED** runtime parity).
fn roll_container_drop_kinds(
    kind: LootContainerKind,
    mesh_hint: LootContainerMeshHint,
    object_path: &str,
    player_level: u8,
    rng: &mut u64,
) -> Vec<(ContainerDropItemKind, Option<&'static str>)> {
    let lower_path = object_path.to_ascii_lowercase();
    match mesh_hint {
        // Cooked `ObjectGrade_BullyMongPile` (`StandardPileLoot`): ONLY container with
        // `AttachmentPointName = "None"` (floor-ejected in a parabolic arc).
        LootContainerMeshHint::BullymongPile => {
            let mut out = Vec::with_capacity(3);
            if (next_container_rng(rng) % 2) == 0 {
                out.push((ContainerDropItemKind::AmmoBox, None));
            }
            let nest = next_container_rng(rng) % 100;
            let main_drop = if nest < 38 {
                ContainerDropItemKind::MoneyStack(roll_money_amount(player_level, rng, 5, 16))
            } else if nest < 74 {
                ContainerDropItemKind::AmmoBox
            } else if nest < 90 {
                ContainerDropItemKind::HealthVial
            } else if nest < 96 {
                ContainerDropItemKind::GrenadePickup
            } else if nest < 99 {
                ContainerDropItemKind::RolledShield
            } else {
                ContainerDropItemKind::RolledWeapon
            };
            out.push((main_drop, None));
            if (next_container_rng(rng) % 4) == 0 {
                out.push((ContainerDropItemKind::HealthVial, None));
            }
            out
        }

        // Cooked `ObjectGrade_StorageLocker` (`StorageLockerLoot`): rolls 1 weighted config
        // (VeryCommon: 1 item at `Ammo1`; Uncommon*1.5: 1 Pistol/SMG at `Gun1`;
        //  Uncommon*1.2: 1 Shield at `Shield`; Uncommon*0.8: 1 Grenade Mod at `Grenade`;
        //  Uncommoner/Rare: 1 Eridium at `Ammo1`; Rare: 1 Gun at `Gun1` + 1 Grenade Mod at `Grenade`).
        LootContainerMeshHint::StorageLocker => {
            let roll = next_container_rng(rng) % 100;
            if roll < 62 {
                let sub = next_container_rng(rng) % 100;
                let item = if sub < 42 {
                    ContainerDropItemKind::MoneyStack(roll_money_amount(player_level, rng, 10, 26))
                } else if sub < 82 {
                    ContainerDropItemKind::AmmoBox
                } else if sub < 95 {
                    ContainerDropItemKind::HealthVial
                } else {
                    let bars = if sub >= 99 { 4 } else { 1 };
                    ContainerDropItemKind::EridiumBar(bars)
                };
                vec![(item, Some("Ammo1"))]
            } else if roll < 76 {
                vec![(ContainerDropItemKind::RolledWeapon, Some("Gun1"))]
            } else if roll < 87 {
                vec![(ContainerDropItemKind::RolledShield, Some("Shield"))]
            } else if roll < 94 {
                vec![(ContainerDropItemKind::RolledGrenadeMod, Some("Grenade"))]
            } else if roll < 98 {
                let bars = if roll == 97 { 4 } else { 1 };
                vec![(ContainerDropItemKind::EridiumBar(bars), Some("Ammo1"))]
            } else {
                vec![
                    (ContainerDropItemKind::RolledWeapon, Some("Gun1")),
                    (ContainerDropItemKind::RolledGrenadeMod, Some("Grenade")),
                ]
            }
        }

        // Cooked `ObjectGrade_StrongBox` & `ObjectGrade_Cashbox`: 1 item at `Ammo1` (Cash, rare Eridium).
        LootContainerMeshHint::StrongBox | LootContainerMeshHint::CashBox => {
            let r = next_container_rng(rng) % 100;
            let item = if r < 8 {
                let bars = if r < 2 { 4 } else { 1 };
                ContainerDropItemKind::EridiumBar(bars)
            } else {
                ContainerDropItemKind::MoneyStack(roll_money_amount(player_level, rng, 18, 42))
            };
            vec![(item, Some("Ammo1"))]
        }

        // Cooked `ObjectGrade_Mailbox` & `ObjectGrade_Toilet`: 1 item at `Ammo1` (Ammo, rare Eridium).
        LootContainerMeshHint::Mailbox | LootContainerMeshHint::Toilet => {
            let r = next_container_rng(rng) % 100;
            let item = if r < 8 {
                ContainerDropItemKind::EridiumBar(1)
            } else {
                ContainerDropItemKind::AmmoBox
            };
            vec![(item, Some("Ammo1"))]
        }

        // Cooked `ObjectGrade_HyperionMinibox` (`Skel_HyperionMiscLocker`): 1 item at `Ammo1`
        // (Cash, rare Eridium, or Health).
        LootContainerMeshHint::HyperionMinibox => {
            let r = next_container_rng(rng) % 100;
            let item = if r < 72 {
                ContainerDropItemKind::MoneyStack(roll_money_amount(player_level, rng, 12, 28))
            } else if r < 92 {
                ContainerDropItemKind::HealthVial
            } else {
                ContainerDropItemKind::EridiumBar(1)
            };
            vec![(item, Some("Ammo1"))]
        }

        // Cooked `ObjectGrade_Cardboard_Box`: 1 item at `Ammo1` (Ammo/Health/rare Eridium) or
        // Uncommon Pistol at `Gun`.
        LootContainerMeshHint::CardboardBox => {
            let r = next_container_rng(rng) % 100;
            if r < 10 {
                vec![(ContainerDropItemKind::RolledWeapon, Some("Gun"))]
            } else if r < 14 {
                vec![(ContainerDropItemKind::EridiumBar(1), Some("Ammo1"))]
            } else if r < 34 {
                vec![(ContainerDropItemKind::HealthVial, Some("Ammo1"))]
            } else {
                vec![(ContainerDropItemKind::AmmoBox, Some("Ammo1"))]
            }
        }

        // Cooked `ObjectGrade_DahlAmmo` (`AmmoCrateLoot`): up to 6 ammo boxes at `Ammo1..Ammo6`.
        LootContainerMeshHint::DahlAmmo => {
            const SOCKETS: [&str; 6] = ["Ammo1", "Ammo2", "Ammo3", "Ammo4", "Ammo5", "Ammo6"];
            let count = 4 + (next_container_rng(rng) % 3) as usize;
            SOCKETS[..count]
                .iter()
                .map(|&sock| (ContainerDropItemKind::AmmoBox, Some(sock)))
                .collect()
        }

        // Cooked `ObjectGrade_HyperionAmmo` (`AmmoCrateLoot_Hyp`): 4 ammo (`Ammo3..6`) +
        // 1-2 health/ammo (`health1`, `Health2`; `AlwaysHealth` guarantees health on both).
        LootContainerMeshHint::HyperionAmmo => {
            let always_health = lower_path.contains("alwayshealth") || lower_path.contains("always_health");
            let mut out = vec![
                (ContainerDropItemKind::AmmoBox, Some("Ammo3")),
                (ContainerDropItemKind::AmmoBox, Some("Ammo4")),
                (ContainerDropItemKind::AmmoBox, Some("Ammo5")),
                (ContainerDropItemKind::AmmoBox, Some("Ammo6")),
            ];
            if always_health {
                out.push((ContainerDropItemKind::HealthVial, Some("health1")));
                out.push((ContainerDropItemKind::HealthVial, Some("Health2")));
            } else {
                let first = if (next_container_rng(rng) % 2) == 0 {
                    ContainerDropItemKind::HealthVial
                } else {
                    ContainerDropItemKind::AmmoBox
                };
                out.push((first, Some("health1")));
                if (next_container_rng(rng) % 2) == 0 {
                    let second = if (next_container_rng(rng) % 2) == 0 {
                        ContainerDropItemKind::HealthVial
                    } else {
                        ContainerDropItemKind::AmmoBox
                    };
                    out.push((second, Some("Health2")));
                }
            }
            out
        }

        // Cooked `ObjectGrade_HyperionSmallbox` (`Skel_Hyperion_Misc2`): 1-3 items at `Ammo1..3`.
        LootContainerMeshHint::HyperionSmallBox => {
            const SOCKETS: [&str; 3] = ["Ammo1", "Ammo2", "Ammo3"];
            let cfg = next_container_rng(rng) % 100;
            if cfg < 50 {
                // 3x ammo (VeryCommon)
                SOCKETS
                    .iter()
                    .map(|&sock| (ContainerDropItemKind::AmmoBox, Some(sock)))
                    .collect()
            } else if cfg < 80 {
                // 1-3x cash (Common)
                let count = 1 + (next_container_rng(rng) % 3) as usize;
                SOCKETS[..count]
                    .iter()
                    .map(|&sock| {
                        (
                            ContainerDropItemKind::MoneyStack(roll_money_amount(player_level, rng, 10, 24)),
                            Some(sock),
                        )
                    })
                    .collect()
            } else if cfg < 95 {
                // Health + Cash
                vec![
                    (ContainerDropItemKind::HealthVial, Some("Ammo1")),
                    (
                        ContainerDropItemKind::MoneyStack(roll_money_amount(player_level, rng, 10, 24)),
                        Some("Ammo2"),
                    ),
                ]
            } else {
                // Very rare Eridium
                vec![(ContainerDropItemKind::EridiumBar(1), Some("Ammo1"))]
            }
        }

        // Cooked `ObjectGrade_Dumpster`: 2-3 items at `Ammo1`, `Ammo2`, rare 10% `Gun1`/`Gun2`.
        LootContainerMeshHint::Dumpster => {
            let first = if (next_container_rng(rng) % 2) == 0 {
                ContainerDropItemKind::AmmoBox
            } else {
                ContainerDropItemKind::MoneyStack(roll_money_amount(player_level, rng, 8, 22))
            };
            let second = if (next_container_rng(rng) % 2) == 0 {
                ContainerDropItemKind::HealthVial
            } else {
                ContainerDropItemKind::AmmoBox
            };
            let mut out = vec![(first, Some("Ammo1")), (second, Some("Ammo2"))];
            if (next_container_rng(rng) % 10) == 0 {
                let gun_sock = if (next_container_rng(rng) % 2) == 0 { "Gun1" } else { "Gun2" };
                out.push((ContainerDropItemKind::RolledWeapon, Some(gun_sock)));
            }
            out
        }

        // Cooked `HyperionChest` / `TreasureChest` (`EpicChest_RedSnow1stChest` / weapon chests / Golden Chest).
        LootContainerMeshHint::HyperionChest | LootContainerMeshHint::TreasureChest => {
            if kind == LootContainerKind::GoldenChest {
                let second = match next_container_rng(rng) % 3 {
                    0 => ContainerDropItemKind::RolledWeapon,
                    1 => ContainerDropItemKind::RolledShield,
                    _ => ContainerDropItemKind::RolledGrenadeMod,
                };
                vec![
                    (ContainerDropItemKind::RolledWeapon, Some("Gun1")),
                    (second, Some("Gun2")),
                ]
            } else if lower_path.contains("1stchest") || lower_path.contains("redsnow1stchest") {
                // Cooked `ObjectGrade_TreasureChest_1stChest` (`EpicChest_RedSnow1stChest`):
                // Gun2 = Shotgun, Ammo1..4 = 4x Shotgun Ammo, Grenade1..2 = 2x Chest Ammo.
                vec![
                    (ContainerDropItemKind::RolledWeapon, Some("Gun2")),
                    (ContainerDropItemKind::AmmoBox, Some("Ammo1")),
                    (ContainerDropItemKind::AmmoBox, Some("Ammo2")),
                    (ContainerDropItemKind::AmmoBox, Some("Ammo3")),
                    (ContainerDropItemKind::AmmoBox, Some("Ammo4")),
                    (ContainerDropItemKind::AmmoBox, Some("Grenade1")),
                    (ContainerDropItemKind::AmmoBox, Some("Grenade2")),
                ]
            } else {
                let second = match next_container_rng(rng) % 4 {
                    0 | 1 => ContainerDropItemKind::RolledWeapon,
                    2 => ContainerDropItemKind::RolledShield,
                    _ => ContainerDropItemKind::RolledGrenadeMod,
                };
                vec![
                    (ContainerDropItemKind::RolledWeapon, Some("Gun1")),
                    (second, Some("Gun2")),
                    (ContainerDropItemKind::AmmoBox, Some("Ammo1")),
                    (ContainerDropItemKind::AmmoBox, Some("Ammo2")),
                    (ContainerDropItemKind::AmmoBox, Some("Ammo3")),
                    (ContainerDropItemKind::AmmoBox, Some("Ammo4")),
                ]
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Lane W2-HUD-INTERACT: Multi-Category Interactable Prompt Arbiter (UNVERIFIED host stand-in)
//
// AI-assisted (Antigravity / Gemini 4 Neon).
//
// **UNVERIFIED host stand-in scope (AGENTS.md rules 4 & 7):**
// - Category scoring weights, default interaction ranges, cone thresholds, priority tie-biases, and
//   crosshair-angle / distance hysteresis margins are clean-room host stand-ins designed to disambiguate
//   clustered Sanctuary and Southern Shelf interactables (NPC + vending machine + loot chest + ground
//   loot) without frame-to-frame prompt flicker. None of these constants have been confirmed in the
//   running `Borderlands2.exe`.
// ---------------------------------------------------------------------------------------------------------------

/// Default crosshair-angle weight for [`InteractPromptArbiter`] scoring (**UNVERIFIED** host stand-in).
pub const DEFAULT_INTERACT_ANGLE_WEIGHT: f32 = 1.0;

/// Default proximity weight for [`InteractPromptArbiter`] scoring (**UNVERIFIED** host stand-in).
pub const DEFAULT_INTERACT_DISTANCE_WEIGHT: f32 = 0.35;

/// Default score stickiness bonus awarded to the previously active candidate while it stays valid,
/// preventing frame-to-frame prompt flicker on overlapping boundaries (**UNVERIFIED** host stand-in).
pub const DEFAULT_INTERACT_HYSTERESIS_SCORE_BONUS: f32 = 0.06;

/// Default range grace margin (uu) keeping the active prompt alive when hovering on the range edge
/// (**UNVERIFIED** host stand-in).
pub const DEFAULT_INTERACT_HYSTERESIS_RANGE_GRACE_UU: f32 = 18.0;

/// Default aim-cone cosine grace margin keeping the active prompt alive when hovering on the cone rim
/// (**UNVERIFIED** host stand-in).
pub const DEFAULT_INTERACT_HYSTERESIS_CONE_GRACE_DOT: f32 = 0.035;

/// Default global hard cap on multi-category interactable arbitration range (uu; **UNVERIFIED**).
pub const DEFAULT_INTERACT_GLOBAL_MAX_RANGE_UU: f32 = 450.0;

/// Default secondary hold duration (seconds) for hold-to-equip / secondary hold actions (**UNVERIFIED**).
pub const DEFAULT_INTERACT_HOLD_DURATION_SEC: f32 = 0.45;

/// Category of a world interactable arbitrated by [`InteractPromptArbiter`] (**UNVERIFIED** host model).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum InteractCandidateKind {
    NpcTalk,
    FastTravel,
    QuickChange,
    Vendor,
    VendingMachine,
    BlackMarket,
    CatchARide,
    VehicleEnter,
    PowerCoreSocket,
    ElevatorSwitch,
    MapTravel,
    BountyBoard,
    LootContainer,
    LootPickup,
    DoorSwitch,
    SwitchOrLever,
    Door,
    ReviveAlly,
}

impl InteractCandidateKind {
    /// Own-words default action label shown after `[E]` when a candidate leaves `action_label` empty
    /// (**UNVERIFIED** host stand-in).
    pub const fn default_action_label(self) -> &'static str {
        match self {
            Self::NpcTalk => "Talk",
            Self::FastTravel => "Travel",
            Self::QuickChange => "Customize",
            Self::Vendor | Self::VendingMachine => "Shop",
            Self::BlackMarket => "Black Market",
            Self::CatchARide => "Catch-A-Ride",
            Self::VehicleEnter => "Drive",
            Self::PowerCoreSocket => "Insert Power Core",
            Self::ElevatorSwitch => "Activate Lift",
            Self::MapTravel => "Travel",
            Self::BountyBoard => "View Missions",
            Self::LootContainer => "Open",
            Self::LootPickup => "Pick Up",
            Self::DoorSwitch | Self::SwitchOrLever => "Use",
            Self::Door => "Open",
            Self::ReviveAlly => "Revive",
        }
    }

    /// Default interaction reach in Unreal units (**UNVERIFIED** host stand-in).
    pub const fn default_max_range_uu(self) -> f32 {
        match self {
            Self::LootPickup => DEFAULT_PICKUP_RANGE,
            Self::NpcTalk => 260.0,
            Self::FastTravel => 260.0,
            Self::QuickChange => 260.0,
            Self::Vendor | Self::VendingMachine => 260.0,
            Self::BlackMarket => 260.0,
            Self::CatchARide => 350.0,
            Self::VehicleEnter => 320.0,
            Self::PowerCoreSocket => 260.0,
            Self::ElevatorSwitch => 240.0,
            Self::MapTravel => 280.0,
            Self::BountyBoard => 260.0,
            Self::LootContainer => 220.0,
            Self::DoorSwitch | Self::SwitchOrLever => 240.0,
            Self::Door => 240.0,
            Self::ReviveAlly => 250.0,
        }
    }

    /// Default minimum forward-cone dot product required to highlight this category (**UNVERIFIED**).
    pub const fn default_aim_cone_min_dot(self) -> f32 {
        match self {
            Self::LootPickup => 0.84,
            Self::LootContainer => LOOT_CONTAINER_AIM_CONE_MIN_DOT,
            Self::NpcTalk
            | Self::FastTravel
            | Self::QuickChange
            | Self::Vendor
            | Self::VendingMachine
            | Self::BlackMarket
            | Self::CatchARide
            | Self::VehicleEnter
            | Self::PowerCoreSocket
            | Self::ElevatorSwitch
            | Self::MapTravel
            | Self::BountyBoard
            | Self::DoorSwitch
            | Self::SwitchOrLever
            | Self::Door
            | Self::ReviveAlly => 0.80,
        }
    }

    /// Small deterministic tie-bias when two clustered interactables sit at nearly identical distance
    /// and crosshair angle (**UNVERIFIED** host stand-in). Kept intentionally small (`<= 0.06`) so
    /// aiming directly at any other interactable cleanly overrides the bias.
    pub const fn priority_bonus(self) -> f32 {
        match self {
            Self::ReviveAlly => 0.06,
            Self::PowerCoreSocket => 0.035,
            Self::NpcTalk => 0.03,
            Self::BountyBoard => 0.028,
            Self::FastTravel | Self::QuickChange | Self::MapTravel => 0.025,
            Self::CatchARide => 0.023,
            Self::VehicleEnter => 0.022,
            Self::Vendor | Self::VendingMachine | Self::BlackMarket => 0.02,
            Self::DoorSwitch | Self::SwitchOrLever | Self::ElevatorSwitch | Self::Door => 0.015,
            Self::LootContainer => 0.01,
            Self::LootPickup => 0.0,
        }
    }

    /// Returns `true` for critical mission/survival interactables that should not be shadowed on
    /// overlaps by lower-priority clutter (**UNVERIFIED** host stand-in).
    pub const fn is_critical_quest_or_revive(self) -> bool {
        matches!(self, Self::ReviveAlly | Self::PowerCoreSocket | Self::NpcTalk)
    }

    /// Suggested `p1.tools` frame label hint for [`crate::hud_movie::UsePromptState`] (**UNVERIFIED**).
    pub const fn hud_frame_hint(self) -> &'static str {
        match self {
            Self::NpcTalk => "talk",
            Self::FastTravel | Self::MapTravel => "computer",
            Self::QuickChange | Self::CatchARide | Self::VehicleEnter | Self::PowerCoreSocket => "use",
            Self::BountyBoard => "use",
            Self::Vendor | Self::VendingMachine | Self::BlackMarket => "shop",
            Self::LootContainer | Self::Door => "open",
            Self::LootPickup => "pickup",
            Self::DoorSwitch | Self::SwitchOrLever | Self::ElevatorSwitch => "use",
            Self::ReviveAlly => "heal",
        }
    }
}

/// Optional secondary hold-action prompt attached to an [`InteractCandidate`]
/// (e.g., `[Hold E] Equip` alongside primary `[E] Pick Up`; **UNVERIFIED** host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct InteractHoldHint {
    pub key_label: String,
    pub action_label: String,
    pub hold_duration_sec: f32,
}

impl InteractHoldHint {
    /// Constructs a secondary hold-action hint, sanitizing non-finite or non-positive durations.
    pub fn new(
        key_label: impl Into<String>,
        action_label: impl Into<String>,
        hold_duration_sec: f32,
    ) -> Self {
        let dur = if hold_duration_sec.is_finite() && hold_duration_sec > 0.0 {
            hold_duration_sec.clamp(0.1, 5.0)
        } else {
            DEFAULT_INTERACT_HOLD_DURATION_SEC
        };
        Self {
            key_label: key_label.into(),
            action_label: action_label.into(),
            hold_duration_sec: dur,
        }
    }

    /// Standard ground-gear secondary hold hint (`[Hold E] Equip`; **UNVERIFIED**).
    pub fn equip_weapon() -> Self {
        Self::new("Hold E", "Equip", DEFAULT_INTERACT_HOLD_DURATION_SEC)
    }

    /// Formats the hold hint as `"[Hold E] Equip"` (or sanitized custom key/action text).
    pub fn format_prompt(&self) -> String {
        let key = self.key_label.trim();
        let action = self.action_label.trim();
        let key = if key.is_empty() { "Hold E" } else { key };
        let action = if action.is_empty() { "Equip" } else { action };
        format!("[{key}] {action}")
    }
}

/// One candidate interactable passed into [`InteractPromptArbiter::select`] (**UNVERIFIED** host model).
#[derive(Debug, Clone, PartialEq)]
pub struct InteractCandidate {
    /// Caller-assigned stable identifier used for frame-to-frame hysteresis tracking.
    pub id: u64,
    pub kind: InteractCandidateKind,
    pub world_pos: [f32; 3],
    /// Optional vertical aim offset (uu) above `world_pos` (for example chest center or NPC torso).
    pub aim_height_offset_uu: f32,
    /// Optional bounding radius (uu) extending reach slightly from `world_pos` center.
    pub interact_radius_uu: f32,
    /// Optional per-candidate range override (uu); `None` uses [`InteractCandidateKind::default_max_range_uu`].
    pub max_range_uu: Option<f32>,
    /// Optional per-candidate aim-cone cosine override; `None` uses [`InteractCandidateKind::default_aim_cone_min_dot`].
    pub min_cone_dot: Option<f32>,
    /// Primary keycap label (default `"E"`).
    pub key_label: String,
    /// Primary action verb (default from [`InteractCandidateKind::default_action_label`]).
    pub action_label: String,
    /// Optional subject name (e.g., NPC or station name) carried alongside the formatted prompt.
    pub subject_label: Option<String>,
    /// Optional secondary hold-action hint (e.g., `[Hold E] Equip` on ground gear).
    pub secondary_hold: Option<InteractHoldHint>,
    /// Disabled candidates are skipped without clearing hysteresis on other valid candidates.
    pub enabled: bool,
}

impl InteractCandidate {
    /// Constructs an enabled candidate with category defaults.
    pub fn new(id: u64, kind: InteractCandidateKind, world_pos: [f32; 3]) -> Self {
        Self {
            id,
            kind,
            world_pos,
            aim_height_offset_uu: 0.0,
            interact_radius_uu: 0.0,
            max_range_uu: None,
            min_cone_dot: None,
            key_label: "E".to_string(),
            action_label: kind.default_action_label().to_string(),
            subject_label: None,
            secondary_hold: None,
            enabled: true,
        }
    }

    pub fn with_action_label(mut self, action_label: impl Into<String>) -> Self {
        self.action_label = action_label.into();
        self
    }

    pub fn with_key_label(mut self, key_label: impl Into<String>) -> Self {
        self.key_label = key_label.into();
        self
    }

    pub fn with_subject_label(mut self, subject_label: impl Into<String>) -> Self {
        let trimmed = subject_label.into();
        self.subject_label = (!trimmed.trim().is_empty()).then_some(trimmed);
        self
    }

    pub fn with_secondary_hold(mut self, hold: InteractHoldHint) -> Self {
        self.secondary_hold = Some(hold);
        self
    }

    pub fn with_aim_height_offset(mut self, offset_uu: f32) -> Self {
        self.aim_height_offset_uu = offset_uu;
        self
    }

    pub fn with_interact_radius(mut self, radius_uu: f32) -> Self {
        self.interact_radius_uu = radius_uu;
        self
    }

    pub fn with_max_range(mut self, max_range_uu: f32) -> Self {
        self.max_range_uu = Some(max_range_uu);
        self
    }

    pub fn with_min_cone_dot(mut self, min_cone_dot: f32) -> Self {
        self.min_cone_dot = Some(min_cone_dot);
        self
    }

    pub fn with_enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Formats the primary prompt string (e.g., `"[E] Pick Up"` or `"[E] Talk"`).
    pub fn format_primary_prompt(&self) -> String {
        let key = self.key_label.trim();
        let key = if key.is_empty() { "E" } else { key };
        let action = self.action_label.trim();
        let action = if action.is_empty() {
            self.kind.default_action_label()
        } else {
            action
        };
        format!("[{key}] {action}")
    }

    /// Formats the optional secondary hold-action prompt (e.g., `Some("[Hold E] Equip")`).
    pub fn format_secondary_prompt(&self) -> Option<String> {
        self.secondary_hold.as_ref().map(InteractHoldHint::format_prompt)
    }

    /// Formats the combined primary + optional secondary hold prompt
    /// (e.g., `"[E] Pick Up / [Hold E] Equip"` when a secondary hold hint is present).
    pub fn format_combined_prompt(&self) -> String {
        let primary = self.format_primary_prompt();
        match self.format_secondary_prompt() {
            Some(sec) => format!("{primary} / {sec}"),
            None => primary,
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Wave 23 #3: Unified reticle focus disambiguator & Tap-[E] / Hold-[E] prompt mode (UNVERIFIED)
// ---------------------------------------------------------------------------------------------------------------

/// Tap-`[E]` vs Hold-`[E]` prompt state for a focused interactable (**UNVERIFIED** host model).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum InteractPromptMode {
    /// Single tap press executes the primary action (e.g. `[E] Open`, `[E] Shop`, `[E] Talk`).
    Tap {
        key_label: String,
        action_label: String,
    },
    /// Tap executes `tap_action_label`, while holding for `hold_duration_sec` executes
    /// `hold_action_label` (e.g. ground gear `[E] Pick Up / [Hold E] Equip`).
    TapOrHold {
        key_label: String,
        tap_action_label: String,
        hold_action_label: String,
        hold_duration_sec: f32,
        /// Clamped finite hold progress in `0.0..=1.0`.
        hold_progress: f32,
    },
    /// Only holding the key for `hold_duration_sec` executes the action (e.g. ally revive).
    HoldOnly {
        key_label: String,
        action_label: String,
        hold_duration_sec: f32,
        /// Clamped finite hold progress in `0.0..=1.0`.
        hold_progress: f32,
    },
}

fn sanitize_hold_progress(elapsed_sec: f32, duration_sec: f32) -> f32 {
    if !elapsed_sec.is_finite() || !duration_sec.is_finite() || elapsed_sec <= 0.0 || duration_sec <= 0.0 {
        return 0.0;
    }
    let ratio = elapsed_sec / duration_sec;
    if ratio.is_finite() {
        ratio.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

impl InteractPromptMode {
    /// Derives the prompt mode for `cand` at `hold_elapsed_sec` (non-finite / `<= 0.0` yields `0.0`).
    pub fn from_candidate(cand: &InteractCandidate, hold_elapsed_sec: f32) -> Self {
        let key_trimmed = cand.key_label.trim();
        let key_label = if key_trimmed.is_empty() {
            "E".to_string()
        } else {
            key_trimmed.to_string()
        };
        let action_trimmed = cand.action_label.trim();
        let tap_action_label = if action_trimmed.is_empty() {
            cand.kind.default_action_label().to_string()
        } else {
            action_trimmed.to_string()
        };
        if let Some(hold) = &cand.secondary_hold {
            let hold_action_trimmed = hold.action_label.trim();
            let hold_action_label = if hold_action_trimmed.is_empty() {
                "Equip".to_string()
            } else {
                hold_action_trimmed.to_string()
            };
            let dur = if hold.hold_duration_sec.is_finite() && hold.hold_duration_sec > 0.0 {
                hold.hold_duration_sec
            } else {
                DEFAULT_INTERACT_HOLD_DURATION_SEC
            };
            Self::TapOrHold {
                key_label,
                tap_action_label,
                hold_action_label,
                hold_duration_sec: dur,
                hold_progress: sanitize_hold_progress(hold_elapsed_sec, dur),
            }
        } else {
            Self::Tap {
                key_label,
                action_label: tap_action_label,
            }
        }
    }

    /// Constructs a [`Self::HoldOnly`] prompt mode with sanitized duration and progress.
    pub fn hold_only(
        key_label: impl Into<String>,
        action_label: impl Into<String>,
        hold_duration_sec: f32,
        hold_elapsed_sec: f32,
    ) -> Self {
        let key_raw = key_label.into();
        let key_label = if key_raw.trim().is_empty() {
            "E".to_string()
        } else {
            key_raw.trim().to_string()
        };
        let act_raw = action_label.into();
        let action_label = if act_raw.trim().is_empty() {
            "Use".to_string()
        } else {
            act_raw.trim().to_string()
        };
        let dur = if hold_duration_sec.is_finite() && hold_duration_sec > 0.0 {
            hold_duration_sec.clamp(0.05, 10.0)
        } else {
            DEFAULT_INTERACT_HOLD_DURATION_SEC
        };
        Self::HoldOnly {
            key_label,
            action_label,
            hold_duration_sec: dur,
            hold_progress: sanitize_hold_progress(hold_elapsed_sec, dur),
        }
    }

    /// Returns a copy with updated `hold_elapsed_sec` progress (no-op for [`Self::Tap`]).
    pub fn with_hold_elapsed(&self, hold_elapsed_sec: f32) -> Self {
        match self {
            Self::Tap { .. } => self.clone(),
            Self::TapOrHold {
                key_label,
                tap_action_label,
                hold_action_label,
                hold_duration_sec,
                ..
            } => Self::TapOrHold {
                key_label: key_label.clone(),
                tap_action_label: tap_action_label.clone(),
                hold_action_label: hold_action_label.clone(),
                hold_duration_sec: *hold_duration_sec,
                hold_progress: sanitize_hold_progress(hold_elapsed_sec, *hold_duration_sec),
            },
            Self::HoldOnly {
                key_label,
                action_label,
                hold_duration_sec,
                ..
            } => Self::HoldOnly {
                key_label: key_label.clone(),
                action_label: action_label.clone(),
                hold_duration_sec: *hold_duration_sec,
                hold_progress: sanitize_hold_progress(hold_elapsed_sec, *hold_duration_sec),
            },
        }
    }

    /// True when holding the interact key triggers an action.
    pub const fn is_hold_available(&self) -> bool {
        !matches!(self, Self::Tap { .. })
    }

    /// Current finite normalized hold progress (`0.0` for [`Self::Tap`]).
    pub const fn hold_progress(&self) -> f32 {
        match self {
            Self::Tap { .. } => 0.0,
            Self::TapOrHold { hold_progress, .. } | Self::HoldOnly { hold_progress, .. } => {
                *hold_progress
            }
        }
    }

    /// True once hold progress has reached completion (`>= 1.0`).
    pub fn is_hold_complete(&self) -> bool {
        self.is_hold_available() && self.hold_progress() >= 1.0
    }

    /// Formats the user-visible prompt text for this mode.
    pub fn format_prompt(&self) -> String {
        match self {
            Self::Tap {
                key_label,
                action_label,
            } => format!("[{key_label}] {action_label}"),
            Self::TapOrHold {
                key_label,
                tap_action_label,
                hold_action_label,
                ..
            } => format!("[{key_label}] {tap_action_label} / [Hold {key_label}] {hold_action_label}"),
            Self::HoldOnly {
                key_label,
                action_label,
                ..
            } => format!("[Hold {key_label}] {action_label}"),
        }
    }
}

/// Winning interactable selected by [`select_best_interact_target`] (**UNVERIFIED** host disambiguator).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct InteractFocusSelection {
    /// Index of the winning candidate inside the input slice.
    pub candidate_index: usize,
    pub id: u64,
    pub kind: InteractCandidateKind,
    /// Distance (uu) from player eye to the best aim anchor.
    pub distance_uu: f32,
    /// Forward reticle cone cosine (`-1.0..=1.0`).
    pub aim_dot: f32,
    /// Reticle cone angle (radians, `0.0..=PI`).
    pub cone_angle_rad: f32,
    /// Deterministic category tie-break bonus applied during scoring.
    pub category_tie_break: f32,
    /// Total disambiguation score (higher wins).
    pub score: f32,
    /// Tap-`[E]` vs Hold-`[E]` prompt state derived from the winner.
    pub prompt_mode: InteractPromptMode,
    /// Formatted prompt string ready for HUD display.
    pub prompt_text: String,
    /// Optional subject name carried from the winning candidate.
    pub subject_label: Option<String>,
    /// Suggested HUD icon/frame hint.
    pub hud_frame_hint: &'static str,
}

/// Unified stateless reticle focus disambiguator scoring overlapping nearby interactables
/// (`LootPickup`, `LootContainer`, `Vendor`, `NpcTalk`, `DoorSwitch`, `CatchARide`, `FastTravel`,
/// `BountyBoard`, `QuickChange`, etc.) by reticle cone angle, distance, and category tie-break,
/// returning the best target along with its [`InteractPromptMode`] (**UNVERIFIED** host model).
///
/// Strictly rejects NaN/Inf rays, zero-length `forward`, disabled candidates, and non-finite
/// candidate geometry. Tie-breaking is deterministic and slice-order independent:
/// `score DESC`, `aim_dot DESC`, `distance_uu ASC`, `category_tie_break DESC`, `id ASC`.
pub fn select_best_interact_target(
    eye: [f32; 3],
    forward: [f32; 3],
    candidates: &[InteractCandidate],
    config: &InteractArbiterConfig,
) -> Option<InteractFocusSelection> {
    let fwd = normalize_valid_aim_ray(eye, forward)?;
    let cfg = config.sanitize();
    let global_max = f64::from(cfg.global_max_range_uu);

    #[derive(Clone, Copy)]
    struct CandidateScore {
        index: usize,
        id: u64,
        distance: f64,
        aim_dot: f64,
        angle_rad: f64,
        tie_break: f64,
        score: f64,
    }

    let mut best: Option<CandidateScore> = None;

    for (index, cand) in candidates.iter().enumerate() {
        if !cand.enabled
            || !cand.world_pos.iter().all(|c| c.is_finite())
            || !cand.aim_height_offset_uu.is_finite()
            || !cand.interact_radius_uu.is_finite()
            || cand.interact_radius_uu < 0.0
        {
            continue;
        }
        let raw_max_range = cand
            .max_range_uu
            .unwrap_or_else(|| cand.kind.default_max_range_uu());
        if !raw_max_range.is_finite() || raw_max_range <= 0.0 {
            continue;
        }
        let max_range = f64::from(raw_max_range).min(global_max);
        let radius = f64::from(cand.interact_radius_uu).min(global_max);
        let raw_min_dot = cand
            .min_cone_dot
            .unwrap_or_else(|| cand.kind.default_aim_cone_min_dot());
        if !raw_min_dot.is_finite() {
            continue;
        }
        let min_dot = f64::from(raw_min_dot).clamp(-1.0, 1.0);

        let dx = f64::from(cand.world_pos[0]) - f64::from(eye[0]);
        let dy = f64::from(cand.world_pos[1]) - f64::from(eye[1]);
        let dz = f64::from(cand.world_pos[2]) - f64::from(eye[2]);
        let dist_sq = dx * dx + dy * dy + dz * dz;
        if !dist_sq.is_finite() {
            continue;
        }
        let dist_base = sqrt_f64(dist_sq);
        if !dist_base.is_finite() {
            continue;
        }

        let (aim_dot, best_dist) = if dist_base <= 1e-4 {
            (1.0_f64, dist_base)
        } else {
            let dot_base = ((dx * fwd[0] + dy * fwd[1] + dz * fwd[2]) / dist_base).clamp(-1.0, 1.0);
            let aim_offset_z = f64::from(cand.aim_height_offset_uu);
            if aim_offset_z != 0.0 {
                let dz_aim = dz + aim_offset_z;
                let aim_sq = dx * dx + dy * dy + dz_aim * dz_aim;
                if aim_sq <= 1e-8 {
                    (1.0_f64, sqrt_f64(aim_sq.max(0.0)))
                } else if aim_sq.is_finite() {
                    let dist_aim = sqrt_f64(aim_sq);
                    if dist_aim.is_finite() && dist_aim > 0.0 {
                        let dot_aim = ((dx * fwd[0] + dy * fwd[1] + dz_aim * fwd[2]) / dist_aim)
                            .clamp(-1.0, 1.0);
                        if dot_aim > dot_base {
                            (dot_aim, dist_aim)
                        } else {
                            (dot_base, dist_base)
                        }
                    } else {
                        (dot_base, dist_base)
                    }
                } else {
                    (dot_base, dist_base)
                }
            } else {
                (dot_base, dist_base)
            }
        };

        let effective_dist = best_dist.min(dist_base);
        if !effective_dist.is_finite() || effective_dist > max_range + radius {
            continue;
        }
        if !aim_dot.is_finite() || aim_dot < min_dot {
            continue;
        }

        let angle_rad = acos_f64(aim_dot.clamp(-1.0, 1.0));
        let angle_term = (1.0 - angle_rad / std::f64::consts::FRAC_PI_2).clamp(0.0, 1.0);
        let surface_dist = (effective_dist - radius).max(0.0);
        let dist_term = 1.0 - (surface_dist / global_max).clamp(0.0, 1.0);
        let tie_break = f64::from(cand.kind.priority_bonus());
        let score = f64::from(cfg.angle_weight) * angle_term
            + f64::from(cfg.distance_weight) * dist_term
            + tie_break;
        if !score.is_finite()
            || !angle_rad.is_finite()
            || !(best_dist as f32).is_finite()
            || !(aim_dot as f32).is_finite()
            || !(angle_rad as f32).is_finite()
            || !(tie_break as f32).is_finite()
            || !(score as f32).is_finite()
        {
            continue;
        }

        let scored = CandidateScore {
            index,
            id: cand.id,
            distance: best_dist,
            aim_dot,
            angle_rad,
            tie_break,
            score,
        };

        // Strict transitive total order so winner selection is independent of candidate slice order.
        let replace = match best {
            None => true,
            Some(prev) => {
                scored.score > prev.score
                    || (scored.score == prev.score
                        && (scored.aim_dot > prev.aim_dot
                            || (scored.aim_dot == prev.aim_dot
                                && (scored.distance < prev.distance
                                    || (scored.distance == prev.distance
                                        && (scored.tie_break > prev.tie_break
                                            || (scored.tie_break == prev.tie_break
                                                && scored.id < prev.id)))))))
            }
        };
        if replace {
            best = Some(scored);
        }
    }

    let winner = best?;
    let cand = candidates.get(winner.index)?;
    let prompt_mode = InteractPromptMode::from_candidate(cand, 0.0);
    let prompt_text = prompt_mode.format_prompt();

    Some(InteractFocusSelection {
        candidate_index: winner.index,
        id: winner.id,
        kind: cand.kind,
        distance_uu: winner.distance as f32,
        aim_dot: winner.aim_dot as f32,
        cone_angle_rad: winner.angle_rad as f32,
        category_tie_break: winner.tie_break as f32,
        score: winner.score as f32,
        prompt_mode,
        prompt_text,
        subject_label: cand.subject_label.clone(),
        hud_frame_hint: cand.kind.hud_frame_hint(),
    })
}

const _: fn() = || {
    fn is_send_sync<T: Send + Sync>() {}
    is_send_sync::<InteractCandidateKind>();
    is_send_sync::<InteractHoldHint>();
    is_send_sync::<InteractCandidate>();
    is_send_sync::<InteractArbiterConfig>();
    is_send_sync::<InteractPromptMode>();
    is_send_sync::<InteractFocusSelection>();
};

/// Tuning parameters for [`InteractPromptArbiter`] (**UNVERIFIED** host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InteractArbiterConfig {
    pub angle_weight: f32,
    pub distance_weight: f32,
    pub hysteresis_score_bonus: f32,
    pub hysteresis_range_grace_uu: f32,
    pub hysteresis_cone_grace_dot: f32,
    pub global_max_range_uu: f32,
}

impl Default for InteractArbiterConfig {
    fn default() -> Self {
        Self {
            angle_weight: DEFAULT_INTERACT_ANGLE_WEIGHT,
            distance_weight: DEFAULT_INTERACT_DISTANCE_WEIGHT,
            hysteresis_score_bonus: DEFAULT_INTERACT_HYSTERESIS_SCORE_BONUS,
            hysteresis_range_grace_uu: DEFAULT_INTERACT_HYSTERESIS_RANGE_GRACE_UU,
            hysteresis_cone_grace_dot: DEFAULT_INTERACT_HYSTERESIS_CONE_GRACE_DOT,
            global_max_range_uu: DEFAULT_INTERACT_GLOBAL_MAX_RANGE_UU,
        }
    }
}

impl InteractArbiterConfig {
    /// Replaces any non-finite or out-of-range parameter with its safe finite default.
    pub fn sanitize(&self) -> Self {
        let def = Self::default();
        Self {
            angle_weight: if self.angle_weight.is_finite() && self.angle_weight >= 0.0 {
                self.angle_weight
            } else {
                def.angle_weight
            },
            distance_weight: if self.distance_weight.is_finite() && self.distance_weight >= 0.0 {
                self.distance_weight
            } else {
                def.distance_weight
            },
            hysteresis_score_bonus: if self.hysteresis_score_bonus.is_finite()
                && self.hysteresis_score_bonus >= 0.0
            {
                self.hysteresis_score_bonus
            } else {
                def.hysteresis_score_bonus
            },
            hysteresis_range_grace_uu: if self.hysteresis_range_grace_uu.is_finite()
                && self.hysteresis_range_grace_uu >= 0.0
            {
                self.hysteresis_range_grace_uu
            } else {
                def.hysteresis_range_grace_uu
            },
            hysteresis_cone_grace_dot: if self.hysteresis_cone_grace_dot.is_finite()
                && self.hysteresis_cone_grace_dot >= 0.0
            {
                self.hysteresis_cone_grace_dot.min(0.5)
            } else {
                def.hysteresis_cone_grace_dot
            },
            global_max_range_uu: if self.global_max_range_uu.is_finite()
                && self.global_max_range_uu > 0.0
            {
                self.global_max_range_uu
            } else {
                def.global_max_range_uu
            },
        }
    }
}

/// Winning interactable selected by [`InteractPromptArbiter::select`] (**UNVERIFIED** host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct InteractArbitrationResult {
    pub id: u64,
    pub kind: InteractCandidateKind,
    pub distance_uu: f32,
    pub aim_dot: f32,
    pub score: f32,
    /// `true` when this candidate kept focus specifically due to hysteresis over a higher raw-score rival.
    pub retained_via_hysteresis: bool,
    pub primary_prompt: String,
    pub secondary_prompt: Option<String>,
    pub combined_prompt: String,
    pub subject_label: Option<String>,
    pub hud_frame_hint: &'static str,
}

/// Stateful multi-category interactable prompt arbiter with crosshair-angle and distance hysteresis
/// (**UNVERIFIED** host stand-in).
#[derive(Debug, Clone, Default)]
pub struct InteractPromptArbiter {
    config: InteractArbiterConfig,
    active_id: Option<u64>,
    active_kind: Option<InteractCandidateKind>,
}

impl InteractPromptArbiter {
    /// Creates an arbiter with default [`InteractArbiterConfig`] (**UNVERIFIED**).
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates an arbiter with sanitized custom [`InteractArbiterConfig`] (**UNVERIFIED**).
    pub fn with_config(config: InteractArbiterConfig) -> Self {
        Self {
            config: config.sanitize(),
            active_id: None,
            active_kind: None,
        }
    }

    /// Current sanitized arbiter configuration.
    pub fn config(&self) -> InteractArbiterConfig {
        self.config
    }

    /// Previously selected candidate id currently holding hysteresis focus, if any.
    pub fn active_id(&self) -> Option<u64> {
        self.active_id
    }

    /// Previously selected candidate category currently holding hysteresis focus, if any.
    pub fn active_kind(&self) -> Option<InteractCandidateKind> {
        self.active_kind
    }

    /// Clears stored hysteresis focus (e.g., on map transition or menu open).
    pub fn reset(&mut self) {
        self.active_id = None;
        self.active_kind = None;
    }

    /// Convenience wrapper accepting a validated [`AimPose`].
    pub fn select_from_aim_pose(
        &mut self,
        pose: AimPose,
        candidates: &[InteractCandidate],
    ) -> Option<InteractArbitrationResult> {
        if pose.validate().is_err() {
            self.reset();
            return None;
        }
        let fwd = pose.forward();
        self.select(
            [pose.eye[0] as f32, pose.eye[1] as f32, pose.eye[2] as f32],
            [fwd[0] as f32, fwd[1] as f32, fwd[2] as f32],
            candidates,
        )
    }

    /// Arbitrates `candidates` against `(eye, forward)` using crosshair alignment, distance, category
    /// priority tie-bias, and frame-to-frame hysteresis on the previously selected candidate.
    ///
    /// Returns `None` and clears active focus on non-finite `eye`/`forward`, zero-length `forward`, or
    /// when no enabled candidate with finite coordinates falls within range and aim cone.
    pub fn select(
        &mut self,
        eye: [f32; 3],
        forward: [f32; 3],
        candidates: &[InteractCandidate],
    ) -> Option<InteractArbitrationResult> {
        if !eye.iter().all(|c| c.is_finite()) || !forward.iter().all(|c| c.is_finite()) {
            self.reset();
            return None;
        }
        let fwd_d = [f64::from(forward[0]), f64::from(forward[1]), f64::from(forward[2])];
        let fwd_len_sq = fwd_d[0] * fwd_d[0] + fwd_d[1] * fwd_d[1] + fwd_d[2] * fwd_d[2];
        if !fwd_len_sq.is_finite() || fwd_len_sq <= 1e-12 {
            self.reset();
            return None;
        }
        let inv_fwd = 1.0 / sqrt_f64(fwd_len_sq);
        let fwd = [fwd_d[0] * inv_fwd, fwd_d[1] * inv_fwd, fwd_d[2] * inv_fwd];

        let cfg = self.config.sanitize();
        let global_max = f64::from(cfg.global_max_range_uu);

        #[derive(Clone, Copy)]
        struct ScoredCandidate<'a> {
            cand: &'a InteractCandidate,
            distance: f64,
            aim_dot: f64,
            raw_score: f64,
            total_score: f64,
            is_prev: bool,
        }

        let mut best: Option<ScoredCandidate<'_>> = None;
        let mut best_raw_non_prev: Option<f64> = None;

        for cand in candidates {
            if !cand.enabled
                || !cand.world_pos.iter().all(|c| c.is_finite())
                || !cand.aim_height_offset_uu.is_finite()
                || !cand.interact_radius_uu.is_finite()
                || cand.interact_radius_uu < 0.0
            {
                continue;
            }
            let raw_max_range = cand
                .max_range_uu
                .unwrap_or_else(|| cand.kind.default_max_range_uu());
            if !raw_max_range.is_finite() || raw_max_range <= 0.0 {
                continue;
            }
            let max_range = f64::from(raw_max_range).min(global_max);
            let radius = f64::from(cand.interact_radius_uu).min(global_max);
            let aim_offset_z = f64::from(cand.aim_height_offset_uu);

            let raw_min_dot = cand
                .min_cone_dot
                .unwrap_or_else(|| cand.kind.default_aim_cone_min_dot());
            if !raw_min_dot.is_finite() {
                continue;
            }
            let min_dot = f64::from(raw_min_dot).clamp(-1.0, 1.0);

            let is_prev = self.active_id == Some(cand.id)
                && self.active_kind.is_none_or(|k| k == cand.kind);
            let range_limit =
                max_range + radius + if is_prev { f64::from(cfg.hysteresis_range_grace_uu) } else { 0.0 };
            let min_dot_eff = (min_dot
                - if is_prev {
                    f64::from(cfg.hysteresis_cone_grace_dot)
                } else {
                    0.0
                })
            .clamp(-1.0, 1.0);

            let dx = f64::from(cand.world_pos[0]) - f64::from(eye[0]);
            let dy = f64::from(cand.world_pos[1]) - f64::from(eye[1]);
            let dz = f64::from(cand.world_pos[2]) - f64::from(eye[2]);
            let dist_sq = dx * dx + dy * dy + dz * dz;
            if !dist_sq.is_finite() {
                continue;
            }
            let dist_base = sqrt_f64(dist_sq);
            if !dist_base.is_finite() {
                continue;
            }

            let (aim_dot, dist) = if dist_base <= 1e-4 {
                (1.0, dist_base)
            } else {
                let dot_base =
                    ((dx * fwd[0] + dy * fwd[1] + dz * fwd[2]) / dist_base).clamp(-1.0, 1.0);
                if aim_offset_z != 0.0 {
                    let dz_aim = dz + aim_offset_z;
                    let aim_sq = dx * dx + dy * dy + dz_aim * dz_aim;
                    if aim_sq <= 1e-8 {
                        (1.0, sqrt_f64(aim_sq.max(0.0)))
                    } else if aim_sq.is_finite() {
                        let dist_aim = sqrt_f64(aim_sq);
                        if dist_aim.is_finite() && dist_aim > 0.0 {
                            let dot_aim = ((dx * fwd[0] + dy * fwd[1] + dz_aim * fwd[2]) / dist_aim)
                                .clamp(-1.0, 1.0);
                            if dot_aim > dot_base {
                                (dot_aim, dist_aim)
                            } else {
                                (dot_base, dist_base)
                            }
                        } else {
                            (dot_base, dist_base)
                        }
                    } else {
                        (dot_base, dist_base)
                    }
                } else {
                    (dot_base, dist_base)
                }
            };
            let effective_dist = dist.min(dist_base);
            if !effective_dist.is_finite() || effective_dist > range_limit {
                continue;
            }
            if !aim_dot.is_finite() || aim_dot < min_dot_eff {
                continue;
            }

            let surface_dist = (effective_dist - radius).max(0.0);
            let dist_term = 1.0 - (surface_dist / global_max).clamp(0.0, 1.0);
            // Linear angular alignment (1.0 at 0 deg .. 0.0 at 90 deg) avoids cosine compression near
            // crosshair center so turning deliberately onto an adjacent interactable breaks hysteresis cleanly.
            let angle_rad = acos_f64(aim_dot.clamp(-1.0, 1.0));
            let angle_term = (1.0 - angle_rad / std::f64::consts::FRAC_PI_2).clamp(0.0, 1.0);
            let raw_score = f64::from(cfg.angle_weight) * angle_term
                + f64::from(cfg.distance_weight) * dist_term
                + f64::from(cand.kind.priority_bonus());
            let total_score = raw_score
                + if is_prev {
                    f64::from(cfg.hysteresis_score_bonus)
                } else {
                    0.0
                };
            if !raw_score.is_finite()
                || !total_score.is_finite()
                || !(dist as f32).is_finite()
                || !(aim_dot as f32).is_finite()
                || !(total_score as f32).is_finite()
            {
                continue;
            }

            if !is_prev {
                best_raw_non_prev = Some(match best_raw_non_prev {
                    Some(prev_best) => prev_best.max(raw_score),
                    None => raw_score,
                });
            }

            let scored = ScoredCandidate {
                cand,
                distance: dist,
                aim_dot,
                raw_score,
                total_score,
                is_prev,
            };

            let better = match best {
                None => true,
                Some(cur) => {
                    scored.total_score > cur.total_score
                        || (scored.total_score == cur.total_score
                            && (scored.aim_dot > cur.aim_dot
                                || (scored.aim_dot == cur.aim_dot
                                    && (scored.distance < cur.distance
                                        || (scored.distance == cur.distance
                                            && (scored.cand.kind.priority_bonus()
                                                > cur.cand.kind.priority_bonus()
                                                || (scored.cand.kind.priority_bonus()
                                                    == cur.cand.kind.priority_bonus()
                                                    && scored.cand.id < cur.cand.id)))))))
                }
            };
            if better {
                best = Some(scored);
            }
        }

        let Some(winner) = best else {
            self.reset();
            return None;
        };

        self.active_id = Some(winner.cand.id);
        self.active_kind = Some(winner.cand.kind);
        let retained_via_hysteresis = winner.is_prev
            && best_raw_non_prev.is_some_and(|rival_raw| rival_raw > winner.raw_score);

        Some(InteractArbitrationResult {
            id: winner.cand.id,
            kind: winner.cand.kind,
            distance_uu: winner.distance as f32,
            aim_dot: winner.aim_dot as f32,
            score: winner.total_score as f32,
            retained_via_hysteresis,
            primary_prompt: winner.cand.format_primary_prompt(),
            secondary_prompt: winner.cand.format_secondary_prompt(),
            combined_prompt: winner.cand.format_combined_prompt(),
            subject_label: winner.cand.subject_label.clone(),
            hud_frame_hint: winner.cand.kind.hud_frame_hint(),
        })
    }

    /// Zero-allocation variant of [`Self::select`] operating over lightweight `Copy`
    /// [`InteractTargetCandidate`] entries (Lane W4-8; **UNVERIFIED** host stand-in).
    ///
    /// Updates stored hysteresis focus (`active_id` / `active_kind`) identically to [`Self::select`]
    /// without allocating any `Vec` or `String` on the hot path.
    pub fn select_target_copy(
        &mut self,
        eye: [f32; 3],
        forward: [f32; 3],
        candidates: &[InteractTargetCandidate],
    ) -> Option<InteractTargetPick> {
        let pick = pick_best_interact_target(eye, forward, candidates, &self.config, self.active_id);
        match pick {
            Some(w) => {
                self.active_id = Some(w.scored.id);
                self.active_kind = Some(w.scored.kind);
                Some(w)
            }
            None => {
                self.reset();
                None
            }
        }
    }

    /// Zero-allocation [`AimPose`] wrapper around [`Self::select_target_copy`] (Lane W4-8; **UNVERIFIED**).
    pub fn select_target_from_aim_pose_copy(
        &mut self,
        pose: AimPose,
        candidates: &[InteractTargetCandidate],
    ) -> Option<InteractTargetPick> {
        if pose.validate().is_err() {
            self.reset();
            return None;
        }
        let fwd = pose.forward();
        self.select_target_copy(
            [pose.eye[0] as f32, pose.eye[1] as f32, pose.eye[2] as f32],
            [fwd[0] as f32, fwd[1] as f32, fwd[2] as f32],
            candidates,
        )
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Lane W4-8: Hold-[E] Auto-Pickup Vacuum, Hold-[E] Direct Equip, Overlap Disambiguation & Zero-Alloc Focus Cache
//
// AI-assisted (Antigravity / Gemini 4 Neon).
//
// **UNVERIFIED host stand-in scope (AGENTS.md rules 4 & 7):**
// - Tap/hold thresholds (`TAP_INTERACT_MAX_SEC = 0.25 s`, `HOLD_VACUUM_THRESHOLD_SEC = 0.28 s`),
//   hold-`[E]` consumable vacuum radius (`VACUUM_PICKUP_RADIUS_UU = 380.0 uu`), health-full tolerance
//   (`VACUUM_HEALTH_FULL_EPSILON = 0.5`), and overlapping-target scoring weights (`ray_tightness`,
//   actionability, perched-tray, and equippable-gear biases) are clean-room host gameplay feel stand-ins
//   and remain **UNVERIFIED** in the running `Borderlands2.exe`.
// ---------------------------------------------------------------------------------------------------------------

/// Maximum `[E]` press duration (seconds) classified as a quick tap (`< 0.25 s`) to pick up the aimed
/// item or open/use the aimed container/interactable (**UNVERIFIED** host stand-in).
pub const TAP_INTERACT_MAX_SEC: f32 = 0.25;

/// Minimum `[E]` hold duration (seconds) (`>= 0.28 s`) required to trigger hold-`[E]` consumable loot
/// vacuum or hold-`[E]` direct weapon/gear equip (**UNVERIFIED** host stand-in).
pub const HOLD_VACUUM_THRESHOLD_SEC: f32 = 0.28;

/// Hold-`[E]` consumable loot vacuum radius in Unreal units (**UNVERIFIED** host stand-in).
pub const VACUUM_PICKUP_RADIUS_UU: f32 = 380.0;

/// Minimum missing HP required before a health vial is considered eligible for hold-`[E]` vacuum
/// (matches `PlayWorld` walk-over auto-pickup guard; **UNVERIFIED** host stand-in).
pub const VACUUM_HEALTH_FULL_EPSILON: f32 = 0.5;

/// Ceiling (seconds) clamping runaway tracked `[E]` hold time (**UNVERIFIED** host safety bound).
const HOLD_INTERACT_MAX_TRACKED_SEC: f64 = 3600.0;

/// Floating-point comparison tolerance (seconds) preventing accumulated `f32` frame steps such as
/// `28 * 0.01_f32` from missing [`HOLD_VACUUM_THRESHOLD_SEC`] by `1e-7` (**UNVERIFIED**).
const HOLD_DURATION_EPSILON_SEC: f64 = 1e-6;

/// Default weight applied to perpendicular ray-tightness alignment in [`score_interact_candidate`]
/// (**UNVERIFIED** host stand-in).
pub const DEFAULT_INTERACT_RAY_TIGHTNESS_WEIGHT: f32 = 0.30;

/// Score bonus awarded to [`InteractActionability::High`] candidates in [`score_interact_candidate`]
/// (**UNVERIFIED** host stand-in).
pub const INTERACT_ACTIONABILITY_HIGH_BONUS: f32 = 0.10;

/// Score penalty applied to [`InteractActionability::Low`] candidates in [`score_interact_candidate`]
/// (**UNVERIFIED** host stand-in).
pub const INTERACT_ACTIONABILITY_LOW_PENALTY: f32 = 0.08;

/// Priority bonus awarded to loot perched inside an open container tray so it cleanly beats
/// overlapping container/door geometry (**UNVERIFIED** host stand-in).
pub const INTERACT_PERCHED_LOOT_BONUS: f32 = 0.08;

/// Small tie-break bonus awarded to equippable weapons/gear over co-located consumables (which can
/// be auto-vacuumed via hold-`[E]`; **UNVERIFIED** host stand-in).
pub const INTERACT_EQUIPPABLE_GEAR_BONUS: f32 = 0.025;

/// Maps a [`WeaponFamily`] to its canonical 6-pool index matching `PlayWorld::ammo_reserves`
/// (`[Pistol, Smg, AssaultRifle, Shotgun, SniperRifle, Launcher]`).
pub const fn weapon_family_pool_index(family: WeaponFamily) -> usize {
    match family {
        WeaponFamily::Pistol => 0,
        WeaponFamily::Smg => 1,
        WeaponFamily::AssaultRifle => 2,
        WeaponFamily::Shotgun => 3,
        WeaponFamily::SniperRifle => 4,
        WeaponFamily::Launcher => 5,
    }
}

/// Category of the currently aimed interactable fed to [`HoldInteractTracker::update`]
/// (**UNVERIFIED** host stand-in).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HoldAimedTarget {
    /// No actionable interactable currently under the player's crosshair.
    None,
    /// Aimed directly at a ground or perched weapon pickup.
    GroundWeapon { id: u64 },
    /// Aimed directly at a ground or perched equippable gear item (shield, grenade mod, class mod, relic).
    GroundGear { id: u64 },
    /// Aimed directly at a consumable pickup (ammo, cash, Eridium, health vial, grenade pickup).
    Consumable { id: u64 },
    /// Aimed directly at a closed loot container (chest, crate, locker, safe, pile, etc.).
    ClosedContainer { id: u64 },
    /// Aimed directly at another world interactable (door, NPC, vendor, switch, station, revive).
    InteractiveObject { id: u64 },
}

/// Action emitted by [`HoldInteractTracker::update`] for the current frame (**UNVERIFIED** host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum HoldInteractOutcome {
    /// No tap or hold action triggered this frame.
    None,
    /// Quick tap (`< 0.25 s`) on an aimed pickup: pick up into inventory/pools normally.
    PickUp { target_id: u64 },
    /// Hold-`[E]` (`>= 0.28 s`) on an aimed ground/perched weapon or gear: equip directly into active slot.
    EquipDirectly { target_id: u64 },
    /// Quick tap (`< 0.25 s`) on an aimed closed loot container: open the container.
    OpenContainer { target_id: u64 },
    /// Quick tap (`< 0.25 s`) on an aimed non-container interactive object (door, NPC, vendor, switch).
    Interact { target_id: u64 },
    /// Hold-`[E]` (`>= 0.28 s`) while not equipping aimed gear: vacuum eligible nearby consumables within `radius_uu`.
    VacuumConsumables { radius_uu: f32 },
}

/// Summary of one live `PlayWorld` hold-`[E]` ground-loot interaction step
/// (Wave 8A; **UNVERIFIED** host stand-in).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HoldInteractExecutionReport {
    /// Raw [`HoldInteractOutcome`] emitted by [`HoldInteractTracker::update`] this step.
    pub outcome: Option<HoldInteractOutcome>,
    /// Currently aimed ground-loot category tracked by the hold state machine.
    pub aimed_target: Option<HoldAimedTarget>,
    /// Finite normalized hold progress in `0.0..=1.0` after this step.
    pub hold_progress: f32,
    /// Dynamic HUD prompt hint for the currently aimed ground pickup, if any.
    pub prompt_text: Option<String>,
    /// ID of the ground pickup collected via quick tap (`< 0.25 s`), if any.
    pub picked_up_id: Option<u64>,
    /// ID of the ground weapon or gear direct-equipped via hold (`>= 0.28 s`), if any.
    pub direct_equipped_id: Option<u64>,
    /// True when direct-equip swapped the previously equipped item safely into the backpack.
    pub swapped_to_backpack: bool,
    /// True when direct-equip swapped the previously equipped item safely to the ground (backpack full).
    pub swapped_dropped_to_ground: bool,
    /// IDs of nearby consumables vacuumed during a hold-`[E]` area vacuum sweep.
    pub vacuumed_ids: Vec<u64>,
    /// True when a tap pickup was blocked by a full backpack (ground item preserved).
    pub backpack_full_denied: bool,
    /// True when full-backpack denied audio (`VendorDenied`) fired (false if throttled).
    pub denied_audio_emitted: bool,
}

/// Timing and radius tuning for [`HoldInteractTracker`] (**UNVERIFIED** host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HoldInteractConfig {
    /// Maximum press duration (seconds) treated as a quick tap (`< tap_max_sec`; default `0.25 s`).
    pub tap_max_sec: f32,
    /// Minimum hold duration (seconds) triggering vacuum or direct equip (`>= hold_threshold_sec`; default `0.28 s`).
    pub hold_threshold_sec: f32,
    /// Vacuum collection radius in uu (default [`VACUUM_PICKUP_RADIUS_UU`] = `380.0`).
    pub vacuum_radius_uu: f32,
}

impl Default for HoldInteractConfig {
    fn default() -> Self {
        Self {
            tap_max_sec: TAP_INTERACT_MAX_SEC,
            hold_threshold_sec: HOLD_VACUUM_THRESHOLD_SEC,
            vacuum_radius_uu: VACUUM_PICKUP_RADIUS_UU,
        }
    }
}

impl HoldInteractConfig {
    /// Replaces non-finite or inverted timing/radius parameters with safe finite defaults.
    pub fn sanitize(&self) -> Self {
        let def = Self::default();
        let tap_max_sec = if self.tap_max_sec.is_finite() && self.tap_max_sec > 0.0 {
            self.tap_max_sec.clamp(0.05, 2.0)
        } else {
            def.tap_max_sec
        };
        let hold_threshold_sec = if self.hold_threshold_sec.is_finite()
            && self.hold_threshold_sec >= tap_max_sec
        {
            self.hold_threshold_sec.clamp(tap_max_sec, 5.0)
        } else {
            def.hold_threshold_sec.max(tap_max_sec)
        };
        let vacuum_radius_uu = if self.vacuum_radius_uu.is_finite() && self.vacuum_radius_uu > 0.0 {
            self.vacuum_radius_uu.clamp(16.0, 2000.0)
        } else {
            def.vacuum_radius_uu
        };
        Self {
            tap_max_sec,
            hold_threshold_sec,
            vacuum_radius_uu,
        }
    }
}

/// Stateful per-frame `[E]` press/hold tracker implementing BL2-style quick-tap pickup/open,
/// hold-`[E]` (`>= 0.28 s`) consumable loot vacuum, and hold-`[E]` direct weapon/gear equip
/// (Lane W4-8; **UNVERIFIED** host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HoldInteractTracker {
    config: HoldInteractConfig,
    is_down: bool,
    held_sec: f64,
    hold_fired: bool,
    last_aimed: HoldAimedTarget,
}

impl Default for HoldInteractTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl HoldInteractTracker {
    /// Creates a new tracker with default [`HoldInteractConfig`] (**UNVERIFIED**).
    pub fn new() -> Self {
        Self::with_config(HoldInteractConfig::default())
    }

    /// Creates a new tracker with sanitized custom [`HoldInteractConfig`] (**UNVERIFIED**).
    pub fn with_config(config: HoldInteractConfig) -> Self {
        Self {
            config: config.sanitize(),
            is_down: false,
            held_sec: 0.0,
            hold_fired: false,
            last_aimed: HoldAimedTarget::None,
        }
    }

    /// Current sanitized hold/tap configuration.
    pub const fn config(&self) -> HoldInteractConfig {
        self.config
    }

    /// Clears any in-progress `[E]` hold state (call on modal menu open, FFYL entry, vehicle entry, or map change).
    pub fn reset(&mut self) {
        self.is_down = false;
        self.held_sec = 0.0;
        self.hold_fired = false;
        self.last_aimed = HoldAimedTarget::None;
    }

    /// True while `[E]` is currently tracked as held down.
    pub const fn is_down(&self) -> bool {
        self.is_down
    }

    /// Elapsed `[E]` hold duration in seconds (`0.0` when released).
    pub fn held_sec(&self) -> f32 {
        self.held_sec as f32
    }

    /// True once the current `[E]` press has already fired its hold action (vacuum or direct equip).
    pub const fn hold_fired(&self) -> bool {
        self.hold_fired
    }

    /// Most recently tracked aimed target while `[E]` is held (`HoldAimedTarget::None` when idle).
    pub const fn aimed_target(&self) -> HoldAimedTarget {
        self.last_aimed
    }

    /// Normalized `[E]` hold progress in `0.0..=1.0` toward [`HoldInteractConfig::hold_threshold_sec`]
    /// (for driving HUD hold-ring fills; **UNVERIFIED**).
    pub fn hold_progress(&self) -> f32 {
        if !self.is_down || !self.held_sec.is_finite() {
            return 0.0;
        }
        let thresh = f64::from(self.config.hold_threshold_sec);
        if !thresh.is_finite() || thresh <= 0.0 {
            return 1.0;
        }
        (self.held_sec / thresh).clamp(0.0, 1.0) as f32
    }

    /// Returns a dynamic BL2-style interact hint for ground loot targets (**UNVERIFIED** host stand-in).
    pub const fn prompt_hint_for_target(aimed: HoldAimedTarget) -> Option<&'static str> {
        match aimed {
            HoldAimedTarget::GroundWeapon { .. } | HoldAimedTarget::GroundGear { .. } => {
                Some("[E] Pick Up | Hold [E] Equip")
            }
            HoldAimedTarget::Consumable { .. } => Some("[E] Pick Up | Hold [E] Take All"),
            HoldAimedTarget::None
            | HoldAimedTarget::ClosedContainer { .. }
            | HoldAimedTarget::InteractiveObject { .. } => None,
        }
    }

    /// Returns `true` when the HUD should display a secondary `[Hold E] Equip` prompt alongside `[E] Pick Up`
    /// (**UNVERIFIED** host stand-in).
    pub const fn should_show_hold_equip_hint(aimed: HoldAimedTarget, backpack_non_empty: bool) -> bool {
        match aimed {
            HoldAimedTarget::GroundWeapon { .. } => true,
            HoldAimedTarget::GroundGear { .. } => backpack_non_empty,
            HoldAimedTarget::None
            | HoldAimedTarget::Consumable { .. }
            | HoldAimedTarget::ClosedContainer { .. }
            | HoldAimedTarget::InteractiveObject { .. } => false,
        }
    }

    /// Steps the `[E]` hold state machine by `dt_sec` seconds (zero allocation).
    ///
    /// - Releasing `[E]` after `< tap_max_sec` (`0.25 s`) emits [`HoldInteractOutcome::PickUp`],
    ///   [`HoldInteractOutcome::OpenContainer`], or [`HoldInteractOutcome::Interact`] for `aimed`.
    /// - Holding `[E]` for `>= hold_threshold_sec` (`0.28 s`) emits once per press:
    ///   - [`HoldInteractOutcome::EquipDirectly`] when aiming at a [`HoldAimedTarget::GroundWeapon`]
    ///     (always) or [`HoldAimedTarget::GroundGear`] (when `backpack_non_empty` or explicitly held),
    ///   - [`HoldInteractOutcome::VacuumConsumables`] otherwise (for consumables, empty space, or
    ///     non-gear targets).
    /// - Releasing `[E]` in the narrow guard band `tap_max_sec <= held < hold_threshold_sec` cancels
    ///   cleanly (`HoldInteractOutcome::None`).
    /// - Non-finite or negative `dt_sec` is sanitized to `0.0`.
    pub fn update(
        &mut self,
        dt_sec: f32,
        interact_down: bool,
        aimed: HoldAimedTarget,
        backpack_non_empty: bool,
    ) -> HoldInteractOutcome {
        let dt = if dt_sec.is_finite() && dt_sec > 0.0 {
            f64::from(dt_sec)
        } else {
            0.0
        };

        if interact_down {
            if !self.is_down {
                self.is_down = true;
                self.held_sec = 0.0;
                self.hold_fired = false;
                self.last_aimed = aimed;
            } else if aimed != self.last_aimed {
                // Target changed mid-hold: reset hold progress cleanly so partial hold
                // duration on one item never carries over onto another target.
                self.held_sec = 0.0;
                self.hold_fired = false;
                self.last_aimed = aimed;
                return HoldInteractOutcome::None;
            }
            self.held_sec = (self.held_sec + dt).min(HOLD_INTERACT_MAX_TRACKED_SEC);
            if !self.hold_fired
                && self.held_sec + HOLD_DURATION_EPSILON_SEC >= f64::from(self.config.hold_threshold_sec)
            {
                self.hold_fired = true;
                return match aimed {
                    HoldAimedTarget::GroundWeapon { id } | HoldAimedTarget::GroundGear { id } => {
                        // Holding [E] directly on an aimed ground weapon or gear piece requests
                        // direct equip/swap (both when backpack is non-empty and on explicit hold).
                        let _ = backpack_non_empty;
                        HoldInteractOutcome::EquipDirectly { target_id: id }
                    }
                    HoldAimedTarget::None
                    | HoldAimedTarget::Consumable { .. }
                    | HoldAimedTarget::ClosedContainer { .. }
                    | HoldAimedTarget::InteractiveObject { .. } => {
                        HoldInteractOutcome::VacuumConsumables {
                            radius_uu: self.config.vacuum_radius_uu,
                        }
                    }
                };
            }
            return HoldInteractOutcome::None;
        }

        // Key released (or remained up).
        if !self.is_down {
            return HoldInteractOutcome::None;
        }
        let was_fired = self.hold_fired;
        let held = self.held_sec;
        let prev_aimed = self.last_aimed;
        self.reset();

        if was_fired
            || aimed != prev_aimed
            || held + HOLD_DURATION_EPSILON_SEC >= f64::from(self.config.tap_max_sec)
        {
            return HoldInteractOutcome::None;
        }

        match aimed {
            HoldAimedTarget::GroundWeapon { id }
            | HoldAimedTarget::GroundGear { id }
            | HoldAimedTarget::Consumable { id } => HoldInteractOutcome::PickUp { target_id: id },
            HoldAimedTarget::ClosedContainer { id } => {
                HoldInteractOutcome::OpenContainer { target_id: id }
            }
            HoldAimedTarget::InteractiveObject { id } => {
                HoldInteractOutcome::Interact { target_id: id }
            }
            HoldAimedTarget::None => HoldInteractOutcome::None,
        }
    }

    /// Convenience zero-allocation step that pairs [`Self::update`] with [`VacuumLootCandidates::collect`]
    /// so `play.rs` can resolve tap/hold-equip/hold-vacuum in one call (**UNVERIFIED** host stand-in).
    #[allow(clippy::too_many_arguments)]
    pub fn update_with_vacuum<'a>(
        &mut self,
        dt_sec: f32,
        interact_down: bool,
        aimed: HoldAimedTarget,
        backpack_non_empty: bool,
        player_pos: [f32; 3],
        pools: &VacuumPoolState,
        items: &[VacuumLootItem],
        vacuum: &'a mut VacuumLootCandidates,
    ) -> (HoldInteractOutcome, &'a [u64]) {
        let outcome = self.update(dt_sec, interact_down, aimed, backpack_non_empty);
        if let HoldInteractOutcome::VacuumConsumables { radius_uu } = outcome {
            let ids = vacuum.collect(player_pos, radius_uu, pools, items);
            (outcome, ids)
        } else {
            vacuum.clear();
            (outcome, &[])
        }
    }
}

/// Kind of loot item evaluated for hold-`[E]` consumable vacuuming (**UNVERIFIED** host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum VacuumLootKind {
    /// Cash stack (always eligible for hold-`[E]` vacuum).
    Cash { amount: u32 },
    /// Eridium bar or container (eligible while `eridium < eridium_cap`).
    Eridium { amount: u32 },
    /// Weapon ammo box for `family` (eligible while `ammo_reserves[family] < ammo_caps[family]`).
    Ammo { family: WeaponFamily, amount: i32 },
    /// Grenade pickup (eligible while `grenade_count < grenade_max`).
    Grenade { amount: u32 },
    /// Health vial (eligible while `health + VACUUM_HEALTH_FULL_EPSILON < max_health`).
    Health { amount: f32 },
    /// Ground or perched weapon: NEVER auto-vacuumed by hold-`[E]`.
    Weapon,
    /// Ground or perched equippable gear (shield, grenade mod, class mod, relic): NEVER auto-vacuumed.
    Gear,
}

/// Lightweight `Copy` descriptor of one world loot pickup passed into [`VacuumLootCandidates::collect`]
/// (**UNVERIFIED** host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VacuumLootItem {
    pub id: u64,
    pub world_pos: [f32; 3],
    pub kind: VacuumLootKind,
    /// Set to `false` for unrevealed/gated items (e.g. inside a closed container) so vacuum skips them.
    pub collectible: bool,
}

impl VacuumLootItem {
    /// Constructs a collectible world loot item descriptor.
    pub const fn new(id: u64, world_pos: [f32; 3], kind: VacuumLootKind) -> Self {
        Self {
            id,
            world_pos,
            kind,
            collectible: true,
        }
    }

    pub const fn with_collectible(mut self, collectible: bool) -> Self {
        self.collectible = collectible;
        self
    }
}

/// Snapshot of player consumable pool capacities checked by [`VacuumLootCandidates::collect`] so
/// already-full ammo, grenade, health, or Eridium pools are cleanly skipped (**UNVERIFIED** host stand-in).
///
/// Array ordering matches `PlayWorld::ammo_reserves` / `PlayWorld::ammo_caps`
/// (`[Pistol, Smg, AssaultRifle, Shotgun, SniperRifle, Launcher]`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VacuumPoolState {
    pub ammo_reserves: [i32; 6],
    pub ammo_caps: [i32; 6],
    pub grenade_count: u32,
    pub grenade_max: u32,
    pub health: f32,
    pub max_health: f32,
    pub eridium: u32,
    pub eridium_cap: u32,
}

impl Default for VacuumPoolState {
    fn default() -> Self {
        Self {
            ammo_reserves: [0; 6],
            ammo_caps: [210, 360, 280, 80, 72, 12],
            grenade_count: 0,
            grenade_max: 3,
            health: 100.0,
            max_health: 100.0,
            eridium: 0,
            eridium_cap: 500,
        }
    }
}

impl VacuumPoolState {
    /// True when the player's reserve for `family` is strictly below its cap.
    pub const fn needs_ammo(&self, family: WeaponFamily) -> bool {
        let idx = weapon_family_pool_index(family);
        self.ammo_caps[idx] > 0 && self.ammo_reserves[idx] < self.ammo_caps[idx]
    }

    /// True when the player can carry additional grenades.
    pub const fn needs_grenade(&self) -> bool {
        self.grenade_count < self.grenade_max
    }

    /// True when the player's finite health is below `max_health - VACUUM_HEALTH_FULL_EPSILON`.
    pub fn needs_health(&self) -> bool {
        self.health.is_finite()
            && self.max_health.is_finite()
            && self.max_health > 0.0
            && self.health + VACUUM_HEALTH_FULL_EPSILON < self.max_health
    }

    /// True when the player's Eridium count is strictly below `eridium_cap`.
    pub const fn needs_eridium(&self) -> bool {
        self.eridium < self.eridium_cap
    }
}

/// Reusable zero-allocation collector for hold-`[E]` consumable loot vacuuming
/// (Lane W4-8; **UNVERIFIED** host stand-in).
///
/// Evaluates all [`VacuumLootItem`] entries within `radius_uu` (default [`VACUUM_PICKUP_RADIUS_UU`] = `380.0` uu)
/// in deterministic nearest-first order `(dist_sq ASC, id ASC)`, skipping:
/// - weapons and equippable gear (`VacuumLootKind::Weapon`, `VacuumLootKind::Gear`),
/// - non-collectible/gated items,
/// - items with non-finite positions or invalid payloads,
/// - consumables whose target ammo/grenade/health/Eridium pool is already full (including pools
///   that become full mid-sweep as nearer boxes are accepted).
#[derive(Debug, Clone, Default)]
pub struct VacuumLootCandidates {
    scratch: Vec<(f64, u64, usize)>,
    selected_ids: Vec<u64>,
    selected_indices: Vec<usize>,
    max_vertical_delta_uu: Option<f32>,
}

impl VacuumLootCandidates {
    /// Creates a new reusable vacuum collector with empty buffers.
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a reusable vacuum collector pre-sized for `capacity` items (avoiding first-sweep allocs).
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            scratch: Vec::with_capacity(capacity),
            selected_ids: Vec::with_capacity(capacity),
            selected_indices: Vec::with_capacity(capacity),
            max_vertical_delta_uu: None,
        }
    }

    /// Optional vertical slab cap (uu) filtering out consumables far above/below the player's floor.
    pub fn with_max_vertical_delta_uu(mut self, max_dz_uu: Option<f32>) -> Self {
        self.max_vertical_delta_uu = max_dz_uu.filter(|v| v.is_finite() && *v > 0.0);
        self
    }

    /// Clears results while retaining heap capacity for zero-allocation reuse.
    pub fn clear(&mut self) {
        self.scratch.clear();
        self.selected_ids.clear();
        self.selected_indices.clear();
    }

    /// Selected pickup IDs from the most recent [`Self::collect`] call (nearest-first deterministic order).
    pub fn selected_ids(&self) -> &[u64] {
        &self.selected_ids
    }

    /// Indices into the caller's `items` slice corresponding 1:1 with [`Self::selected_ids`].
    pub fn selected_indices(&self) -> &[usize] {
        &self.selected_indices
    }

    /// Collects eligible consumable pickups within [`VACUUM_PICKUP_RADIUS_UU`] (`380.0` uu).
    pub fn collect_default_radius(
        &mut self,
        player_pos: [f32; 3],
        pools: &VacuumPoolState,
        items: &[VacuumLootItem],
    ) -> &[u64] {
        self.collect(player_pos, VACUUM_PICKUP_RADIUS_UU, pools, items)
    }

    /// Collects eligible consumable pickups within `radius_uu` of `player_pos`, respecting `pools`
    /// and never selecting weapons/gear or corrupt NaN/Inf positions.
    pub fn collect(
        &mut self,
        player_pos: [f32; 3],
        radius_uu: f32,
        pools: &VacuumPoolState,
        items: &[VacuumLootItem],
    ) -> &[u64] {
        self.clear();
        if !player_pos.iter().all(|c| c.is_finite())
            || !radius_uu.is_finite()
            || radius_uu <= 0.0
        {
            return &self.selected_ids;
        }
        let max_dist_sq = f64::from(radius_uu) * f64::from(radius_uu);
        let max_dz = self.max_vertical_delta_uu.map(f64::from);

        for (idx, item) in items.iter().enumerate() {
            if !item.collectible || !item.world_pos.iter().all(|c| c.is_finite()) {
                continue;
            }
            if matches!(item.kind, VacuumLootKind::Weapon | VacuumLootKind::Gear) {
                continue;
            }
            let dx = f64::from(item.world_pos[0]) - f64::from(player_pos[0]);
            let dy = f64::from(item.world_pos[1]) - f64::from(player_pos[1]);
            let dz = f64::from(item.world_pos[2]) - f64::from(player_pos[2]);
            if let Some(limit_dz) = max_dz
                && dz.abs() > limit_dz
            {
                continue;
            }
            let dist_sq = dx * dx + dy * dy + dz * dz;
            if !dist_sq.is_finite() || dist_sq > max_dist_sq {
                continue;
            }
            self.scratch.push((dist_sq, item.id, idx));
        }

        // Deterministic nearest-first order: distance_sq ASC, then id ASC, then slice index ASC.
        self.scratch.sort_by(|a, b| {
            a.0.total_cmp(&b.0)
                .then_with(|| a.1.cmp(&b.1))
                .then_with(|| a.2.cmp(&b.2))
        });

        let mut sim = *pools;
        for &(_, id, idx) in &self.scratch {
            let item = items[idx];
            let eligible = match item.kind {
                VacuumLootKind::Cash { .. } => true,
                VacuumLootKind::Eridium { amount } => {
                    if sim.needs_eridium() {
                        sim.eridium = sim.eridium.saturating_add(amount).min(sim.eridium_cap);
                        true
                    } else {
                        false
                    }
                }
                VacuumLootKind::Ammo { family, amount } => {
                    if amount >= 0 && sim.needs_ammo(family) {
                        let pool_idx = weapon_family_pool_index(family);
                        sim.ammo_reserves[pool_idx] = sim.ammo_reserves[pool_idx]
                            .saturating_add(amount)
                            .min(sim.ammo_caps[pool_idx]);
                        true
                    } else {
                        false
                    }
                }
                VacuumLootKind::Grenade { amount } => {
                    if sim.needs_grenade() {
                        sim.grenade_count = sim
                            .grenade_count
                            .saturating_add(amount)
                            .min(sim.grenade_max);
                        true
                    } else {
                        false
                    }
                }
                VacuumLootKind::Health { amount } => {
                    if amount.is_finite() && amount >= 0.0 && sim.needs_health() {
                        sim.health = (sim.health + amount).min(sim.max_health);
                        true
                    } else {
                        false
                    }
                }
                VacuumLootKind::Weapon | VacuumLootKind::Gear => false,
            };
            if eligible {
                self.selected_ids.push(id);
                self.selected_indices.push(idx);
            }
        }
        &self.selected_ids
    }
}

/// Actionability tier of a candidate world interactable (**UNVERIFIED** host stand-in).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum InteractActionability {
    /// Not currently actionable (already-opened/empty chest, disabled or hidden object). Strictly rejected.
    Ineligible,
    /// Low-urgency interactable (e.g. background door or secondary prop).
    Low,
    /// Normal actionable target (closed chest, vending machine, switch, door, ground consumable).
    Normal,
    /// High-priority actionable target (perched loot in an open chest, quest NPC, downed ally revive).
    High,
}

/// Zero-allocation (`Copy`) world interactable candidate for [`score_interact_candidate`] and
/// [`pick_best_interact_target`] (Lane W4-8; **UNVERIFIED** host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InteractTargetCandidate {
    /// Caller-assigned stable identifier for deterministic tie-breaking and focus-change detection.
    pub id: u64,
    pub kind: InteractCandidateKind,
    /// World-space anchor position in uu (`[x, y, z]`). Non-finite coordinates are strictly rejected.
    pub world_pos: [f32; 3],
    /// Vertical aim offset (uu) above `world_pos` (for example chest mid-height or NPC torso).
    pub aim_height_offset_uu: f32,
    /// Optional bounding radius (uu) extending surface reach and ray-tightness envelope.
    pub interact_radius_uu: f32,
    /// Optional per-candidate interaction reach override (uu); `None` uses category default.
    pub max_range_uu: Option<f32>,
    /// Optional per-candidate forward-cone cosine override; `None` uses category default.
    pub min_cone_dot: Option<f32>,
    /// Actionability tier; [`InteractActionability::Ineligible`] is strictly rejected.
    pub actionability: InteractActionability,
    /// `true` when this loot pickup sits perched inside an open container tray (**UNVERIFIED**).
    pub perched_in_container: bool,
    /// `true` when this pickup is an equippable ground/perched weapon or gear piece (**UNVERIFIED**).
    pub is_equippable_gear: bool,
    /// `true` when this candidate is an already-opened or opening container (hard-rejected so an
    /// open/empty chest can NEVER steal `[E]` focus from loot inside its tray or adjacent props).
    pub container_already_open: bool,
}

impl InteractTargetCandidate {
    /// Constructs a normal actionable candidate with category defaults (zero allocation).
    pub const fn new(id: u64, kind: InteractCandidateKind, world_pos: [f32; 3]) -> Self {
        Self {
            id,
            kind,
            world_pos,
            aim_height_offset_uu: 0.0,
            interact_radius_uu: 0.0,
            max_range_uu: None,
            min_cone_dot: None,
            actionability: InteractActionability::Normal,
            perched_in_container: false,
            is_equippable_gear: false,
            container_already_open: false,
        }
    }

    pub const fn with_aim_height_offset(mut self, offset_uu: f32) -> Self {
        self.aim_height_offset_uu = offset_uu;
        self
    }

    pub const fn with_interact_radius(mut self, radius_uu: f32) -> Self {
        self.interact_radius_uu = radius_uu;
        self
    }

    pub const fn with_max_range(mut self, max_range_uu: f32) -> Self {
        self.max_range_uu = Some(max_range_uu);
        self
    }

    pub const fn with_min_cone_dot(mut self, min_cone_dot: f32) -> Self {
        self.min_cone_dot = Some(min_cone_dot);
        self
    }

    pub const fn with_actionability(mut self, actionability: InteractActionability) -> Self {
        self.actionability = actionability;
        self
    }

    pub const fn with_perched_in_container(mut self, perched: bool) -> Self {
        self.perched_in_container = perched;
        self
    }

    pub const fn with_equippable_gear(mut self, equippable: bool) -> Self {
        self.is_equippable_gear = equippable;
        self
    }

    pub const fn with_container_already_open(mut self, already_open: bool) -> Self {
        self.container_already_open = already_open;
        if already_open {
            self.actionability = InteractActionability::Ineligible;
        }
        self
    }

    /// Maps a [`LootContainerOpenState`] directly onto `container_already_open` and `actionability`
    /// (`Closed` remains actionable; `Opening` / `OpeningSince` / `Open` become strictly ineligible).
    pub const fn with_container_open_state(self, state: LootContainerOpenState) -> Self {
        let already_open = !matches!(state, LootContainerOpenState::Closed);
        self.with_container_already_open(already_open)
    }
}

/// Score breakdown returned by [`score_interact_candidate`] (zero allocation; **UNVERIFIED** host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InteractCandidateScore {
    pub id: u64,
    pub kind: InteractCandidateKind,
    /// Distance (uu) from player eye to the candidate's best anchor point.
    pub distance_uu: f32,
    /// Perpendicular distance (uu) from the aim ray to the candidate's best anchor point.
    pub ray_perp_distance_uu: f32,
    /// Forward-cone cosine (`-1.0..=1.0`) between aim ray and best anchor point.
    pub aim_dot: f32,
    /// Raw disambiguation score prior to any frame-to-frame hysteresis bonus.
    pub raw_score: f32,
    /// Total disambiguation score including hysteresis when `is_previous_active == true`.
    pub total_score: f32,
    /// `true` when this candidate matched `previous_active_id`.
    pub is_previous_active: bool,
}

/// Zero-allocation winning interactable returned by [`pick_best_interact_target`] (**UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InteractTargetPick {
    /// Index of the winner inside the caller's candidate slice.
    pub candidate_index: usize,
    /// Evaluated score metrics for the winning candidate.
    pub scored: InteractCandidateScore,
    /// `true` when this candidate kept focus due to hysteresis over a higher raw-score rival.
    pub retained_via_hysteresis: bool,
}

/// Validates `(eye, forward)` and returns the normalized `f64` aim direction, or `None` on
/// NaN/Inf or degenerate zero-length `forward`.
fn normalize_valid_aim_ray(eye: [f32; 3], forward: [f32; 3]) -> Option<[f64; 3]> {
    if !eye.iter().all(|c| c.is_finite()) || !forward.iter().all(|c| c.is_finite()) {
        return None;
    }
    let fwd_d = [f64::from(forward[0]), f64::from(forward[1]), f64::from(forward[2])];
    let fwd_len_sq = fwd_d[0] * fwd_d[0] + fwd_d[1] * fwd_d[1] + fwd_d[2] * fwd_d[2];
    if !fwd_len_sq.is_finite() || fwd_len_sq <= 1e-12 {
        return None;
    }
    let inv_fwd = 1.0 / sqrt_f64(fwd_len_sq);
    let unit = [fwd_d[0] * inv_fwd, fwd_d[1] * inv_fwd, fwd_d[2] * inv_fwd];
    if !unit.iter().all(|c| c.is_finite()) {
        return None;
    }
    Some(unit)
}

fn score_interact_candidate_with_unit_ray(
    eye: [f32; 3],
    fwd: [f64; 3],
    candidate: &InteractTargetCandidate,
    cfg: &InteractArbiterConfig,
    previous_active_id: Option<u64>,
) -> Option<InteractCandidateScore> {
    if candidate.container_already_open
        || candidate.actionability == InteractActionability::Ineligible
        || !candidate.world_pos.iter().all(|c| c.is_finite())
        || !candidate.aim_height_offset_uu.is_finite()
        || !candidate.interact_radius_uu.is_finite()
        || candidate.interact_radius_uu < 0.0
    {
        return None;
    }

    let global_max = f64::from(cfg.global_max_range_uu);
    let raw_max_range = candidate
        .max_range_uu
        .unwrap_or_else(|| candidate.kind.default_max_range_uu());
    if !raw_max_range.is_finite() || raw_max_range <= 0.0 {
        return None;
    }
    let max_range = f64::from(raw_max_range).min(global_max);
    let radius = f64::from(candidate.interact_radius_uu).min(global_max);
    let aim_offset_z = f64::from(candidate.aim_height_offset_uu);

    let raw_min_dot = candidate
        .min_cone_dot
        .unwrap_or_else(|| candidate.kind.default_aim_cone_min_dot());
    if !raw_min_dot.is_finite() {
        return None;
    }
    let min_dot = f64::from(raw_min_dot).clamp(-1.0, 1.0);

    let is_prev = previous_active_id == Some(candidate.id);
    let range_limit =
        max_range + radius + if is_prev { f64::from(cfg.hysteresis_range_grace_uu) } else { 0.0 };
    let min_dot_eff = (min_dot
        - if is_prev {
            f64::from(cfg.hysteresis_cone_grace_dot)
        } else {
            0.0
        })
    .clamp(-1.0, 1.0);

    let dx = f64::from(candidate.world_pos[0]) - f64::from(eye[0]);
    let dy = f64::from(candidate.world_pos[1]) - f64::from(eye[1]);
    let dz = f64::from(candidate.world_pos[2]) - f64::from(eye[2]);
    let dist_sq = dx * dx + dy * dy + dz * dz;
    if !dist_sq.is_finite() {
        return None;
    }
    let dist_base = sqrt_f64(dist_sq);
    if !dist_base.is_finite() {
        return None;
    }

    let (aim_dot, best_dist, best_perp) = if dist_base <= 1e-4 {
        (1.0_f64, dist_base, 0.0_f64)
    } else {
        let proj_base = dx * fwd[0] + dy * fwd[1] + dz * fwd[2];
        let dot_base = (proj_base / dist_base).clamp(-1.0, 1.0);
        let perp_base = if proj_base > 0.0 {
            sqrt_f64((dist_sq - proj_base * proj_base).max(0.0))
        } else {
            dist_base
        };
        if aim_offset_z != 0.0 {
            let dz_aim = dz + aim_offset_z;
            let aim_sq = dx * dx + dy * dy + dz_aim * dz_aim;
            if aim_sq <= 1e-8 {
                (1.0_f64, sqrt_f64(aim_sq.max(0.0)), 0.0_f64)
            } else if aim_sq.is_finite() {
                let dist_aim = sqrt_f64(aim_sq);
                if dist_aim.is_finite() && dist_aim > 0.0 {
                    let proj_aim = dx * fwd[0] + dy * fwd[1] + dz_aim * fwd[2];
                    let dot_aim = (proj_aim / dist_aim).clamp(-1.0, 1.0);
                    let perp_aim = if proj_aim > 0.0 {
                        sqrt_f64((aim_sq - proj_aim * proj_aim).max(0.0))
                    } else {
                        dist_aim
                    };
                    if dot_aim > dot_base || (dot_aim == dot_base && perp_aim < perp_base) {
                        (dot_aim, dist_aim, perp_aim)
                    } else {
                        (dot_base, dist_base, perp_base)
                    }
                } else {
                    (dot_base, dist_base, perp_base)
                }
            } else {
                (dot_base, dist_base, perp_base)
            }
        } else {
            (dot_base, dist_base, perp_base)
        }
    };

    let effective_dist = best_dist.min(dist_base);
    if !effective_dist.is_finite() || effective_dist > range_limit {
        return None;
    }
    if !aim_dot.is_finite() || aim_dot < min_dot_eff || !best_perp.is_finite() {
        return None;
    }

    let surface_dist = (effective_dist - radius).max(0.0);
    let dist_term = 1.0 - (surface_dist / global_max).clamp(0.0, 1.0);
    let angle_rad = acos_f64(aim_dot.clamp(-1.0, 1.0));
    let angle_term = (1.0 - angle_rad / std::f64::consts::FRAC_PI_2).clamp(0.0, 1.0);
    let ray_envelope = radius.max(12.0) * 3.0;
    let ray_tightness_term = (1.0 - (best_perp / ray_envelope).clamp(0.0, 1.0)).clamp(0.0, 1.0);

    let actionability_bonus = match candidate.actionability {
        InteractActionability::Ineligible => return None,
        InteractActionability::Low => -f64::from(INTERACT_ACTIONABILITY_LOW_PENALTY),
        InteractActionability::Normal => 0.0,
        InteractActionability::High => f64::from(INTERACT_ACTIONABILITY_HIGH_BONUS),
    };
    let perched_bonus = if candidate.perched_in_container
        && candidate.kind == InteractCandidateKind::LootPickup
    {
        f64::from(INTERACT_PERCHED_LOOT_BONUS)
    } else {
        0.0
    };
    let equippable_bonus = if candidate.is_equippable_gear
        && candidate.kind == InteractCandidateKind::LootPickup
    {
        f64::from(INTERACT_EQUIPPABLE_GEAR_BONUS)
    } else {
        0.0
    };

    let raw_score = f64::from(cfg.angle_weight) * angle_term
        + f64::from(DEFAULT_INTERACT_RAY_TIGHTNESS_WEIGHT) * ray_tightness_term
        + f64::from(cfg.distance_weight) * dist_term
        + f64::from(candidate.kind.priority_bonus())
        + actionability_bonus
        + perched_bonus
        + equippable_bonus;
    let total_score = raw_score
        + if is_prev {
            f64::from(cfg.hysteresis_score_bonus)
        } else {
            0.0
        };
    if !raw_score.is_finite()
        || !total_score.is_finite()
        || !(best_dist as f32).is_finite()
        || !(best_perp as f32).is_finite()
        || !(aim_dot as f32).is_finite()
        || !(raw_score as f32).is_finite()
        || !(total_score as f32).is_finite()
    {
        return None;
    }

    Some(InteractCandidateScore {
        id: candidate.id,
        kind: candidate.kind,
        distance_uu: best_dist as f32,
        ray_perp_distance_uu: best_perp as f32,
        aim_dot: aim_dot as f32,
        raw_score: raw_score as f32,
        total_score: total_score as f32,
        is_previous_active: is_prev,
    })
}

/// Pure zero-allocation scorer for one [`InteractTargetCandidate`] against player aim ray
/// `(eye, forward)` (Lane W4-8; **UNVERIFIED** host stand-in).
///
/// Strictly rejects NaN/Inf rays or positions, zero-length `forward`,
/// [`InteractActionability::Ineligible`] candidates, and already-opened containers
/// (`container_already_open == true`).
pub fn score_interact_candidate(
    eye: [f32; 3],
    forward: [f32; 3],
    candidate: &InteractTargetCandidate,
    config: &InteractArbiterConfig,
    previous_active_id: Option<u64>,
) -> Option<InteractCandidateScore> {
    let fwd = normalize_valid_aim_ray(eye, forward)?;
    let cfg = config.sanitize();
    score_interact_candidate_with_unit_ray(eye, fwd, candidate, &cfg, previous_active_id)
}

/// Pure zero-allocation selector choosing the highest-priority actionable interactable from
/// `candidates` along `(eye, forward)` (Lane W4-8; **UNVERIFIED** host stand-in).
///
/// Combines tight aim-ray cone alignment, perpendicular ray tightness, proximity, actionability,
/// and perched-tray / overlap disambiguation with deterministic order-independent tie-breaking
/// (`total_score DESC`, `aim_dot DESC`, `ray_perp_distance_uu ASC`, `distance_uu ASC`, `id ASC`).
/// Strictly rejects NaN/Inf rays and never allocates on the heap.
pub fn pick_best_interact_target(
    eye: [f32; 3],
    forward: [f32; 3],
    candidates: &[InteractTargetCandidate],
    config: &InteractArbiterConfig,
    previous_active_id: Option<u64>,
) -> Option<InteractTargetPick> {
    let fwd = normalize_valid_aim_ray(eye, forward)?;
    let cfg = config.sanitize();

    let mut best: Option<(usize, InteractCandidateScore)> = None;
    let mut best_raw_non_prev: Option<f32> = None;

    for (idx, cand) in candidates.iter().enumerate() {
        let Some(scored) =
            score_interact_candidate_with_unit_ray(eye, fwd, cand, &cfg, previous_active_id)
        else {
            continue;
        };

        if !scored.is_previous_active {
            best_raw_non_prev = Some(match best_raw_non_prev {
                Some(prev_best) => prev_best.max(scored.raw_score),
                None => scored.raw_score,
            });
        }

        let better = match best {
            None => true,
            Some((_, cur)) => {
                scored.total_score > cur.total_score
                    || (scored.total_score == cur.total_score
                        && (scored.aim_dot > cur.aim_dot
                            || (scored.aim_dot == cur.aim_dot
                                && (scored.ray_perp_distance_uu < cur.ray_perp_distance_uu
                                    || (scored.ray_perp_distance_uu == cur.ray_perp_distance_uu
                                        && (scored.distance_uu < cur.distance_uu
                                            || (scored.distance_uu == cur.distance_uu
                                                && scored.id < cur.id)))))))
            }
        };
        if better {
            best = Some((idx, scored));
        }
    }

    let (candidate_index, scored) = best?;
    let retained_via_hysteresis = scored.is_previous_active
        && best_raw_non_prev.is_some_and(|rival_raw| rival_raw > scored.raw_score);
    Some(InteractTargetPick {
        candidate_index,
        scored,
        retained_via_hysteresis,
    })
}

/// Zero-allocation transition event emitted by [`InteractFocusCache::resolve_focus`] (**UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum InteractFocusUpdate {
    /// No actionable target aimed and previously none was aimed (zero UI work needed).
    IdleNone,
    /// Previously focused target `previous_id` was lost (now aiming at nothing actionable).
    Cleared { previous_id: u64 },
    /// Aimed target `(id, kind, prompt_revision)` is unchanged from last frame — cached prompt stays valid.
    Unchanged(InteractTargetPick),
    /// Aimed target (or `prompt_revision`) changed — cached prompt text was refreshed.
    Changed(InteractTargetPick),
}

/// Reusable zero-allocation hot-path focus cache for per-frame interact candidate gathering and
/// prompt string caching (Lane W4-8; **UNVERIFIED** host stand-in).
///
/// During idle look-around when the aimed interact target `(id, kind, prompt_revision)` has not
/// changed, [`Self::resolve_focus`] and [`Self::resolve_focus_with_prompt`] perform zero `Vec` or
/// `String` allocations by reusing `candidates_buf` and only rewriting cached prompt buffers on
/// actual target transitions.
#[derive(Debug, Clone, Default)]
pub struct InteractFocusCache {
    config: InteractArbiterConfig,
    candidates_buf: Vec<InteractTargetCandidate>,
    active_id: Option<u64>,
    active_kind: Option<InteractCandidateKind>,
    active_revision: u64,
    last_pick: Option<InteractTargetPick>,
    cached_primary_prompt: String,
    cached_secondary_prompt: String,
    cached_subject_label: String,
    cached_hud_frame_hint: &'static str,
    prompt_rebuilds: u64,
}

impl InteractFocusCache {
    /// Creates an empty focus cache with default [`InteractArbiterConfig`] (**UNVERIFIED**).
    pub fn new() -> Self {
        Self::with_config(InteractArbiterConfig::default())
    }

    /// Creates a focus cache with sanitized custom [`InteractArbiterConfig`] (**UNVERIFIED**).
    pub fn with_config(config: InteractArbiterConfig) -> Self {
        Self {
            config: config.sanitize(),
            candidates_buf: Vec::new(),
            active_id: None,
            active_kind: None,
            active_revision: 0,
            last_pick: None,
            cached_primary_prompt: String::new(),
            cached_secondary_prompt: String::new(),
            cached_subject_label: String::new(),
            cached_hud_frame_hint: "",
            prompt_rebuilds: 0,
        }
    }

    /// Pre-allocates the reusable candidate scratch buffer and prompt buffers to eliminate
    /// cold-frame reallocations on steady-state frames.
    pub fn with_candidate_capacity(mut self, candidate_capacity: usize) -> Self {
        self.candidates_buf.reserve(candidate_capacity);
        self.cached_primary_prompt.reserve(48);
        self.cached_secondary_prompt.reserve(32);
        self.cached_subject_label.reserve(48);
        self
    }

    /// Clears the per-frame candidate scratch buffer in place (retaining capacity, zero allocation).
    pub fn begin_frame(&mut self) {
        self.candidates_buf.clear();
    }

    /// Appends one zero-allocation [`InteractTargetCandidate`] for the current frame.
    pub fn push_candidate(&mut self, candidate: InteractTargetCandidate) {
        self.candidates_buf.push(candidate);
    }

    /// Appends all currently [`LootContainerOpenState::Closed`] containers from `registry` into the
    /// reusable candidate buffer using IDs `id_base.wrapping_add(u64::from(container.id))`.
    ///
    /// Already-opened / opening containers are skipped immediately (and even if pushed manually,
    /// [`score_interact_candidate`] hard-rejects them).
    pub fn push_closed_containers_from_registry(
        &mut self,
        registry: &LootContainerRegistry,
        id_base: u64,
    ) {
        for c in registry.containers() {
            if !c.is_closed() {
                continue;
            }
            self.candidates_buf.push(
                InteractTargetCandidate::new(
                    id_base.wrapping_add(u64::from(c.id)),
                    InteractCandidateKind::LootContainer,
                    c.pos,
                )
                .with_aim_height_offset(LOOT_CONTAINER_AIM_CENTER_Z_UU),
            );
        }
    }

    /// Read-only view of candidates accumulated since [`Self::begin_frame`].
    pub fn candidates(&self) -> &[InteractTargetCandidate] {
        &self.candidates_buf
    }

    /// Current sanitized arbiter configuration.
    pub const fn config(&self) -> InteractArbiterConfig {
        self.config
    }

    /// Active focused candidate ID, if any.
    pub const fn active_id(&self) -> Option<u64> {
        self.active_id
    }

    /// Active focused candidate category, if any.
    pub const fn active_kind(&self) -> Option<InteractCandidateKind> {
        self.active_kind
    }

    /// Most recent winning pick, if any.
    pub const fn last_pick(&self) -> Option<InteractTargetPick> {
        self.last_pick
    }

    /// Number of times cached prompt strings were rebuilt due to focus/revision transitions.
    pub const fn prompt_rebuilds(&self) -> u64 {
        self.prompt_rebuilds
    }

    /// Cached primary prompt string (empty when no target is focused).
    pub fn cached_primary_prompt(&self) -> &str {
        self.cached_primary_prompt.as_str()
    }

    /// Cached optional secondary hold prompt (e.g., `Some("[Hold E] Equip")`).
    pub fn cached_secondary_prompt(&self) -> Option<&str> {
        (!self.cached_secondary_prompt.is_empty()).then_some(self.cached_secondary_prompt.as_str())
    }

    /// Cached optional subject label (e.g., weapon title, container name, or NPC name).
    pub fn cached_subject_label(&self) -> Option<&str> {
        (!self.cached_subject_label.is_empty()).then_some(self.cached_subject_label.as_str())
    }

    /// Cached `p1.tools` HUD frame label hint (empty when no target is focused).
    pub const fn cached_hud_frame_hint(&self) -> &'static str {
        self.cached_hud_frame_hint
    }

    /// Clears stored focus and prompt strings while retaining allocated buffer capacities.
    pub fn reset(&mut self) {
        self.active_id = None;
        self.active_kind = None;
        self.active_revision = 0;
        self.last_pick = None;
        self.cached_primary_prompt.clear();
        self.cached_secondary_prompt.clear();
        self.cached_subject_label.clear();
        self.cached_hud_frame_hint = "";
    }

    /// Resolves the best actionable target from `candidates_buf` with zero heap allocation.
    ///
    /// Pass `prompt_revision` (for example a monotonic counter or state hash covering backpack-full /
    /// container-state changes) if prompt wording can change while staring at the same ID.
    pub fn resolve_focus(
        &mut self,
        eye: [f32; 3],
        forward: [f32; 3],
        prompt_revision: u64,
    ) -> InteractFocusUpdate {
        let pick = pick_best_interact_target(
            eye,
            forward,
            &self.candidates_buf,
            &self.config,
            self.active_id,
        );
        match pick {
            None => match self.active_id {
                Some(prev_id) => {
                    self.reset();
                    InteractFocusUpdate::Cleared { previous_id: prev_id }
                }
                None => InteractFocusUpdate::IdleNone,
            },
            Some(winner) => {
                let same_target = self.active_id == Some(winner.scored.id)
                    && self.active_kind == Some(winner.scored.kind)
                    && self.active_revision == prompt_revision;
                self.active_id = Some(winner.scored.id);
                self.active_kind = Some(winner.scored.kind);
                self.active_revision = prompt_revision;
                self.last_pick = Some(winner);
                if same_target {
                    InteractFocusUpdate::Unchanged(winner)
                } else {
                    self.cached_hud_frame_hint = winner.scored.kind.hud_frame_hint();
                    InteractFocusUpdate::Changed(winner)
                }
            }
        }
    }

    /// Resolves focus and invokes `write_prompt(pick, primary, secondary, subject)` **only** when
    /// the aimed target or `prompt_revision` changes, writing directly into retained `String`
    /// buffers to avoid per-frame `String` churn during idle look-around.
    pub fn resolve_focus_with_prompt<F>(
        &mut self,
        eye: [f32; 3],
        forward: [f32; 3],
        prompt_revision: u64,
        write_prompt: F,
    ) -> InteractFocusUpdate
    where
        F: FnOnce(InteractTargetPick, &mut String, &mut String, &mut String),
    {
        let update = self.resolve_focus(eye, forward, prompt_revision);
        if let InteractFocusUpdate::Changed(pick) = update {
            self.cached_primary_prompt.clear();
            self.cached_secondary_prompt.clear();
            self.cached_subject_label.clear();
            write_prompt(
                pick,
                &mut self.cached_primary_prompt,
                &mut self.cached_secondary_prompt,
                &mut self.cached_subject_label,
            );
            self.prompt_rebuilds = self.prompt_rebuilds.saturating_add(1);
        }
        update
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Wave 17 #2: Elemental barrels (chain-reactions) & destructible Bullymong / Ice / Skag piles
// ---------------------------------------------------------------------------------------------------------------
//
// AI-assisted (Antigravity / remote zuhuPC worker).
// All host physics, damage, fuse, blast-radius, chain-delay, and loot-pop tunings below are **UNVERIFIED**
// host stand-in values pending live bl-sdk confirmation.

/// Hard cap on tracked elemental barrels inside a [`BarrelFieldState`] (**UNVERIFIED** host bound).
pub const MAX_BARREL_FIELD_COUNT: usize = 256;

/// Default leak-and-hiss fuse duration (seconds) after grazing an intact barrel (**UNVERIFIED** host tuning).
pub const BARREL_DEFAULT_LEAK_FUSE_S: f32 = 2.0;

/// Minimum staggered chain-reaction ignition delay (seconds) for an adjacent barrel at zero distance
/// (**UNVERIFIED** host tuning).
pub const BARREL_CHAIN_DELAY_MIN_S: f32 = 0.18;

/// Maximum staggered chain-reaction ignition delay (seconds) for an adjacent barrel at the blast edge
/// (**UNVERIFIED** host tuning).
pub const BARREL_CHAIN_DELAY_MAX_S: f32 = 0.30;

/// Maximum chain-reaction propagation depth (**UNVERIFIED** host safety bound preventing unbounded cascades).
pub const BARREL_MAX_CHAIN_DEPTH: u8 = 8;

/// Fraction of `max_hp` dealt in a single hit that immediately detonates a barrel instead of leaking
/// (**UNVERIFIED** host tuning).
pub const BARREL_HEAVY_HIT_HP_FRACTION: f32 = 0.65;

/// Maximum `dt` accepted by [`BarrelFieldState::tick`] before clamping (**UNVERIFIED** hitch guard).
pub const MAX_BARREL_TICK_DT_S: f32 = 10.0;

/// Hard cap on tracked destructible piles inside a [`DestructiblePileState`] (**UNVERIFIED** host bound).
pub const MAX_DESTRUCTIBLE_PILES: usize = 512;

/// Minimum horizontal pop speed (uu/s) for loot ejected from a smashed pile (**UNVERIFIED** host tuning).
pub const PILE_LOOT_POP_SPEED_MIN_UU_S: f32 = 95.0;

/// Maximum horizontal pop speed (uu/s) for loot ejected from a smashed pile (**UNVERIFIED** host tuning).
pub const PILE_LOOT_POP_SPEED_MAX_UU_S: f32 = 185.0;

/// Upward pop speed (uu/s) for loot ejected from a smashed pile (**UNVERIFIED** host tuning).
pub const PILE_LOOT_POP_VZ_BASE_UU_S: f32 = 220.0;

/// Elemental barrel archetypes in Borderlands 2 (**UNVERIFIED** host stand-in tunings).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ElementalBarrelKind {
    Incendiary,
    Shock,
    Corrosive,
    Slag,
    Explosive,
}

impl ElementalBarrelKind {
    /// All five elemental barrel archetypes in canonical order.
    pub const ALL: [Self; 5] = [
        Self::Incendiary,
        Self::Shock,
        Self::Corrosive,
        Self::Slag,
        Self::Explosive,
    ];

    /// Human-readable canonical label for HUD and diagnostics.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Incendiary => "Incendiary Barrel",
            Self::Shock => "Shock Barrel",
            Self::Corrosive => "Corrosive Barrel",
            Self::Slag => "Slag Barrel",
            Self::Explosive => "Explosive Barrel",
        }
    }

    /// Corresponding [`crate::weapon_firing_data::DamageElement`].
    pub const fn damage_element(self) -> crate::weapon_firing_data::DamageElement {
        use crate::weapon_firing_data::DamageElement;
        match self {
            Self::Incendiary => DamageElement::Fire,
            Self::Shock => DamageElement::Shock,
            Self::Corrosive => DamageElement::Corrosive,
            Self::Slag => DamageElement::Slag,
            Self::Explosive => DamageElement::Explosive,
        }
    }

    /// Corresponding [`crate::vfx::VfxElement`].
    pub const fn vfx_element(self) -> crate::vfx::VfxElement {
        use crate::vfx::VfxElement;
        match self {
            Self::Incendiary => VfxElement::Fire,
            Self::Shock => VfxElement::Shock,
            Self::Corrosive => VfxElement::Corrosive,
            Self::Slag => VfxElement::Slag,
            Self::Explosive => VfxElement::Explosive,
        }
    }

    /// Whether detonating this barrel spawns a lingering residual elemental hazard pool
    /// (**UNVERIFIED** host tuning).
    pub const fn spawns_hazard_pool(self) -> bool {
        !matches!(self, Self::Explosive)
    }

    /// Default blast radius (uu) (**UNVERIFIED** host tuning).
    pub const fn default_blast_radius_uu(self) -> f32 {
        match self {
            Self::Incendiary => 320.0,
            Self::Shock => 340.0,
            Self::Corrosive => 300.0,
            Self::Slag => 330.0,
            Self::Explosive => 380.0,
        }
    }

    /// Default blast base damage (**UNVERIFIED** host tuning).
    pub const fn default_base_damage(self) -> f32 {
        match self {
            Self::Incendiary => 140.0,
            Self::Shock => 135.0,
            Self::Corrosive => 130.0,
            Self::Slag => 95.0,
            Self::Explosive => 185.0,
        }
    }

    /// Default status-effect / DOT chance in `0.0..=1.0` (**UNVERIFIED** host tuning).
    pub const fn default_dot_chance(self) -> f32 {
        match self {
            Self::Incendiary => 0.75,
            Self::Shock => 0.70,
            Self::Corrosive => 0.75,
            Self::Slag => 0.85,
            Self::Explosive => 0.0,
        }
    }

    /// Default radial knockback speed impulse (uu/s) (**UNVERIFIED** host tuning).
    pub const fn default_knockback_uu_s(self) -> f32 {
        match self {
            Self::Incendiary => 360.0,
            Self::Shock => 340.0,
            Self::Corrosive => 320.0,
            Self::Slag => 300.0,
            Self::Explosive => 520.0,
        }
    }

    /// Default barrel hit points before destruction (**UNVERIFIED** host tuning).
    pub const fn default_max_hp(self) -> f32 {
        match self {
            Self::Explosive => 55.0,
            _ => 45.0,
        }
    }

    /// Builds a default [`BarrelBlastDescriptor`] template at `pos` (**UNVERIFIED** host tuning).
    pub const fn default_blast(self, barrel_id: u64, pos: [f32; 3]) -> BarrelBlastDescriptor {
        BarrelBlastDescriptor {
            barrel_id,
            kind: self,
            pos,
            radius_uu: self.default_blast_radius_uu(),
            element: self.damage_element(),
            base_damage: self.default_base_damage(),
            dot_chance: self.default_dot_chance(),
            knockback_uu_s: self.default_knockback_uu_s(),
            chain_depth: 0,
            spawns_hazard_pool: self.spawns_hazard_pool(),
        }
    }

    /// Lossy classifier mapping an interactive object path or mesh hint to an [`ElementalBarrelKind`].
    pub fn from_object_hint(raw: &str) -> Option<Self> {
        let lower = raw.trim().to_ascii_lowercase();
        if !lower.contains("barrel") {
            return None;
        }
        if lower.contains("shock") || lower.contains("electric") {
            Some(Self::Shock)
        } else if lower.contains("corrosive") || lower.contains("acid") {
            Some(Self::Corrosive)
        } else if lower.contains("slag") {
            Some(Self::Slag)
        } else if lower.contains("explosive") || lower.contains("boom") || lower.contains("fuel") {
            Some(Self::Explosive)
        } else if lower.contains("fire") || lower.contains("incendiary") || lower.contains("incindiary") {
            Some(Self::Incendiary)
        } else {
            None
        }
    }
}

/// Finite-safe distance helper for `[f32; 3]` coordinates.
#[inline]
fn f3_distance(a: [f32; 3], b: [f32; 3]) -> Option<f32> {
    if !(a.iter().all(|v| v.is_finite()) && b.iter().all(|v| v.is_finite())) {
        return None;
    }
    let dx = f64::from(a[0]) - f64::from(b[0]);
    let dy = f64::from(a[1]) - f64::from(b[1]);
    let dz = f64::from(a[2]) - f64::from(b[2]);
    let d = sqrt_f64(dx * dx + dy * dy + dz * dz) as f32;
    if d.is_finite() { Some(d) } else { None }
}

/// Blast payload emitted when an [`ElementalBarrel`] detonates (**UNVERIFIED** host tuning).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BarrelBlastDescriptor {
    pub barrel_id: u64,
    pub kind: ElementalBarrelKind,
    pub pos: [f32; 3],
    pub radius_uu: f32,
    pub element: crate::weapon_firing_data::DamageElement,
    pub base_damage: f32,
    pub dot_chance: f32,
    pub knockback_uu_s: f32,
    pub chain_depth: u8,
    pub spawns_hazard_pool: bool,
}

impl BarrelBlastDescriptor {
    /// Computes distance-attenuated blast damage at `distance_uu` (full inside 30% core, linear falloff to 35% at
    /// blast edge, `0.0` outside radius or on NaN/Inf; **UNVERIFIED** host tuning).
    pub fn damage_at_distance(&self, distance_uu: f32) -> f32 {
        if !(distance_uu.is_finite()
            && distance_uu >= 0.0
            && self.radius_uu.is_finite()
            && self.radius_uu > 0.0
            && self.base_damage.is_finite()
            && self.base_damage > 0.0)
        {
            return 0.0;
        }
        if distance_uu > self.radius_uu {
            return 0.0;
        }
        let core = self.radius_uu * 0.30;
        let scale = if distance_uu <= core {
            1.0
        } else {
            let t = ((distance_uu - core) / (self.radius_uu - core)).clamp(0.0, 1.0);
            1.0 - 0.65 * t
        };
        let out = self.base_damage * scale;
        if out.is_finite() && out > 0.0 { out } else { 0.0 }
    }

    /// Computes radial knockback velocity `[vx, vy, vz]` (uu/s) imparted to a target at `target_pos`
    /// (**UNVERIFIED** host tuning). Returns `[0.0; 3]` outside radius or on non-finite input.
    pub fn knockback_velocity_to(&self, target_pos: [f32; 3]) -> [f32; 3] {
        if !(self.radius_uu.is_finite()
            && self.radius_uu > 0.0
            && self.knockback_uu_s.is_finite()
            && self.knockback_uu_s > 0.0)
        {
            return [0.0; 3];
        }
        let Some(dist) = f3_distance(self.pos, target_pos) else {
            return [0.0; 3];
        };
        if dist > self.radius_uu {
            return [0.0; 3];
        }
        let falloff = (1.0 - (dist / self.radius_uu).clamp(0.0, 1.0)).max(0.2);
        let speed = self.knockback_uu_s * falloff;
        if dist < 1e-4 {
            return [0.0, 0.0, speed];
        }
        let inv = 1.0 / dist;
        let vx = (target_pos[0] - self.pos[0]) * inv * speed;
        let vy = (target_pos[1] - self.pos[1]) * inv * speed;
        let vz = ((target_pos[2] - self.pos[2]) * inv * 0.5 + 0.5) * speed;
        if vx.is_finite() && vy.is_finite() && vz.is_finite() {
            [vx, vy, vz]
        } else {
            [0.0; 3]
        }
    }
}

/// Lifecycle state of an [`ElementalBarrel`]: strictly monotonic `Intact -> Leaking -> Detonated`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BarrelLifecycleState {
    Intact,
    Leaking { fuse_remaining_s: f32 },
    Detonated,
}

impl BarrelLifecycleState {
    pub const fn is_intact(self) -> bool {
        matches!(self, Self::Intact)
    }

    pub const fn is_leaking(self) -> bool {
        matches!(self, Self::Leaking { .. })
    }

    pub const fn is_detonated(self) -> bool {
        matches!(self, Self::Detonated)
    }
}

/// One placed elemental barrel simulated by [`BarrelFieldState`] (**UNVERIFIED** host tuning).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ElementalBarrel {
    pub id: u64,
    pub kind: ElementalBarrelKind,
    pub pos: [f32; 3],
    pub max_hp: f32,
    pub hp: f32,
    pub state: BarrelLifecycleState,
    pub blast_radius_uu: f32,
    pub base_damage: f32,
    pub dot_chance: f32,
    pub knockback_uu_s: f32,
    pub leak_fuse_s: f32,
    pub chain_depth: u8,
    pub ignited_by: Option<u64>,
}

impl ElementalBarrel {
    /// Constructs an intact barrel with default **UNVERIFIED** host parameters for `kind`.
    pub const fn new(id: u64, kind: ElementalBarrelKind, pos: [f32; 3]) -> Self {
        let max_hp = kind.default_max_hp();
        Self {
            id,
            kind,
            pos,
            max_hp,
            hp: max_hp,
            state: BarrelLifecycleState::Intact,
            blast_radius_uu: kind.default_blast_radius_uu(),
            base_damage: kind.default_base_damage(),
            dot_chance: kind.default_dot_chance(),
            knockback_uu_s: kind.default_knockback_uu_s(),
            leak_fuse_s: BARREL_DEFAULT_LEAK_FUSE_S,
            chain_depth: 0,
            ignited_by: None,
        }
    }

    /// Builds the [`BarrelBlastDescriptor`] for this barrel.
    pub const fn to_blast_descriptor(&self) -> BarrelBlastDescriptor {
        BarrelBlastDescriptor {
            barrel_id: self.id,
            kind: self.kind,
            pos: self.pos,
            radius_uu: self.blast_radius_uu,
            element: self.kind.damage_element(),
            base_damage: self.base_damage,
            dot_chance: self.dot_chance,
            knockback_uu_s: self.knockback_uu_s,
            chain_depth: self.chain_depth,
            spawns_hazard_pool: self.kind.spawns_hazard_pool(),
        }
    }
}

/// Computes the staggered chain-reaction ignition delay in `[0.18, 0.30]` seconds based on normalized distance
/// `distance_uu / radius_uu` (**UNVERIFIED** host tuning).
#[inline]
pub fn barrel_chain_delay_s(distance_uu: f32, radius_uu: f32) -> f32 {
    if !(distance_uu.is_finite() && radius_uu.is_finite() && radius_uu > 0.0) {
        return BARREL_CHAIN_DELAY_MAX_S;
    }
    let t = (distance_uu / radius_uu).clamp(0.0, 1.0);
    BARREL_CHAIN_DELAY_MIN_S + t * (BARREL_CHAIN_DELAY_MAX_S - BARREL_CHAIN_DELAY_MIN_S)
}

/// Bounded, `Send + Sync`, cycle-safe container managing elemental barrel states and staggered chain reactions
/// (**UNVERIFIED** host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct BarrelFieldState {
    barrels: Vec<ElementalBarrel>,
    next_id: u64,
}

impl Default for BarrelFieldState {
    fn default() -> Self {
        Self::new()
    }
}

impl BarrelFieldState {
    pub const fn new() -> Self {
        Self {
            barrels: Vec::new(),
            next_id: 1,
        }
    }

    pub fn barrels(&self) -> &[ElementalBarrel] {
        &self.barrels
    }

    pub fn get(&self, barrel_id: u64) -> Option<&ElementalBarrel> {
        self.barrels.iter().find(|b| b.id == barrel_id)
    }

    pub fn intact_count(&self) -> usize {
        self.barrels.iter().filter(|b| b.state.is_intact()).count()
    }

    pub fn leaking_count(&self) -> usize {
        self.barrels.iter().filter(|b| b.state.is_leaking()).count()
    }

    pub fn detonated_count(&self) -> usize {
        self.barrels.iter().filter(|b| b.state.is_detonated()).count()
    }

    pub fn clear(&mut self) {
        self.barrels.clear();
    }

    /// Spawns an intact barrel at `pos` if below [`MAX_BARREL_FIELD_COUNT`] and `pos` is finite.
    /// Returns the assigned barrel ID or `None`.
    pub fn spawn_barrel(&mut self, kind: ElementalBarrelKind, pos: [f32; 3]) -> Option<u64> {
        if self.barrels.len() >= MAX_BARREL_FIELD_COUNT || !pos.iter().all(|v| v.is_finite()) {
            return None;
        }
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        self.barrels.push(ElementalBarrel::new(id, kind, pos));
        Some(id)
    }

    /// Inserts a pre-configured barrel if below [`MAX_BARREL_FIELD_COUNT`], `pos` is finite, and `id` is unused.
    pub fn insert_barrel(&mut self, mut barrel: ElementalBarrel) -> bool {
        if self.barrels.len() >= MAX_BARREL_FIELD_COUNT
            || !barrel.pos.iter().all(|v| v.is_finite())
            || !(barrel.max_hp.is_finite() && barrel.max_hp > 0.0)
            || !(barrel.blast_radius_uu.is_finite() && barrel.blast_radius_uu > 0.0)
            || !(barrel.base_damage.is_finite() && barrel.base_damage >= 0.0)
            || !(barrel.leak_fuse_s.is_finite() && barrel.leak_fuse_s > 0.0)
            || self.barrels.iter().any(|b| b.id == barrel.id)
        {
            return false;
        }
        barrel.hp = if barrel.hp.is_finite() {
            barrel.hp.clamp(0.0, barrel.max_hp)
        } else {
            barrel.max_hp
        };
        if barrel.id >= self.next_id {
            self.next_id = barrel.id.saturating_add(1);
        }
        self.barrels.push(barrel);
        true
    }

    /// Applies weapon/melee/splash damage to `barrel_id`.
    ///
    /// - Non-finite or non-positive damage is safely ignored.
    /// - `Detonated` barrels never re-trigger (one-shot idempotency).
    /// - Grazing damage transitions `Intact -> Leaking { fuse_remaining_s }`.
    /// - Heavy hits (`is_crit`, lethal damage, or `>= max_hp * BARREL_HEAVY_HIT_HP_FRACTION`) detonate immediately
    ///   and propagate staggered `[0.18, 0.30] s` chain-ignition fuses to nearby intact barrels (strictly bounded
    ///   and cycle-safe; zero recursion).
    pub fn apply_hit(&mut self, barrel_id: u64, damage: f32, is_crit: bool) -> Vec<BarrelBlastDescriptor> {
        if !(damage.is_finite() && damage > 0.0) {
            return Vec::new();
        }
        let Some(idx) = self.barrels.iter().position(|b| b.id == barrel_id) else {
            return Vec::new();
        };
        if self.barrels[idx].state.is_detonated() {
            return Vec::new();
        }

        let heavy_threshold = self.barrels[idx].max_hp * BARREL_HEAVY_HIT_HP_FRACTION;
        let is_heavy = is_crit || damage >= self.barrels[idx].hp || damage >= heavy_threshold;
        self.barrels[idx].hp = (self.barrels[idx].hp - damage).max(0.0);

        if is_heavy {
            let blast = self.detonate_index(idx);
            self.propagate_chain_ignition(&blast);
            vec![blast]
        } else {
            match self.barrels[idx].state {
                BarrelLifecycleState::Intact => {
                    let fuse = self.barrels[idx].leak_fuse_s;
                    self.barrels[idx].state = BarrelLifecycleState::Leaking {
                        fuse_remaining_s: if fuse.is_finite() && fuse > 0.0 {
                            fuse
                        } else {
                            BARREL_DEFAULT_LEAK_FUSE_S
                        },
                    };
                }
                BarrelLifecycleState::Leaking { fuse_remaining_s } => {
                    // Repeated graze nudges the fuse closer without skipping the leak state entirely.
                    let shortened = (fuse_remaining_s * 0.75).max(BARREL_CHAIN_DELAY_MIN_S * 0.5);
                    self.barrels[idx].state = BarrelLifecycleState::Leaking {
                        fuse_remaining_s: shortened,
                    };
                }
                BarrelLifecycleState::Detonated => {}
            }
            Vec::new()
        }
    }

    /// Advances leaking barrel fuses by `dt_s` seconds (NaN/Inf/`<= 0.0` are safe no-ops).
    ///
    /// Barrels whose fuse expires on this tick detonate in ascending ID order and ignite nearby intact barrels
    /// with a staggered `[0.18, 0.30] s` fuse so chain reactions play out across subsequent ticks (zero recursion,
    /// zero infinite loops).
    pub fn tick(&mut self, dt_s: f32) -> Vec<BarrelBlastDescriptor> {
        if !(dt_s.is_finite() && dt_s > 0.0) {
            return Vec::new();
        }
        let step = dt_s.min(MAX_BARREL_TICK_DT_S);
        let mut ready_indices = Vec::new();
        for (idx, barrel) in self.barrels.iter_mut().enumerate() {
            if let BarrelLifecycleState::Leaking { fuse_remaining_s } = &mut barrel.state {
                if !fuse_remaining_s.is_finite() {
                    *fuse_remaining_s = 0.0;
                } else {
                    *fuse_remaining_s -= step;
                }
                if *fuse_remaining_s <= 0.0 {
                    ready_indices.push(idx);
                }
            }
        }
        if ready_indices.is_empty() {
            return Vec::new();
        }
        ready_indices.sort_by_key(|&idx| self.barrels[idx].id);

        let mut blasts = Vec::with_capacity(ready_indices.len());
        for idx in ready_indices {
            if !self.barrels[idx].state.is_detonated() {
                let blast = self.detonate_index(idx);
                blasts.push(blast);
            }
        }
        for blast in &blasts {
            self.propagate_chain_ignition(blast);
        }
        blasts
    }

    fn detonate_index(&mut self, idx: usize) -> BarrelBlastDescriptor {
        let barrel = &mut self.barrels[idx];
        barrel.state = BarrelLifecycleState::Detonated;
        barrel.hp = 0.0;
        barrel.to_blast_descriptor()
    }

    /// Ignites nearby `Intact` (or accelerates slower `Leaking`) barrels within `blast.radius_uu`.
    /// Because `Detonated` barrels are always skipped and `chain_depth` strictly increases up to
    /// [`BARREL_MAX_CHAIN_DEPTH`], cycles and infinite cascades are impossible.
    fn propagate_chain_ignition(&mut self, blast: &BarrelBlastDescriptor) {
        if blast.chain_depth >= BARREL_MAX_CHAIN_DEPTH {
            return;
        }
        let next_depth = blast.chain_depth.saturating_add(1);
        for barrel in &mut self.barrels {
            if barrel.id == blast.barrel_id || barrel.state.is_detonated() {
                continue;
            }
            let Some(dist) = f3_distance(blast.pos, barrel.pos) else {
                continue;
            };
            if dist > blast.radius_uu {
                continue;
            }
            let delay = barrel_chain_delay_s(dist, blast.radius_uu);
            match barrel.state {
                BarrelLifecycleState::Intact => {
                    barrel.state = BarrelLifecycleState::Leaking {
                        fuse_remaining_s: delay,
                    };
                    barrel.chain_depth = next_depth;
                    barrel.ignited_by = Some(blast.barrel_id);
                }
                BarrelLifecycleState::Leaking { fuse_remaining_s } => {
                    if delay < fuse_remaining_s {
                        barrel.state = BarrelLifecycleState::Leaking {
                            fuse_remaining_s: delay,
                        };
                        barrel.chain_depth = next_depth;
                        barrel.ignited_by = Some(blast.barrel_id);
                    }
                }
                BarrelLifecycleState::Detonated => {}
            }
        }
    }
}

/// Smashable environmental loot pile archetypes (**UNVERIFIED** host stand-in tunings).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DestructiblePileKind {
    BullymongPile,
    IcePile,
    SkagPile,
}

impl DestructiblePileKind {
    pub const ALL: [Self; 3] = [Self::BullymongPile, Self::IcePile, Self::SkagPile];

    pub const fn label(self) -> &'static str {
        match self {
            Self::BullymongPile => "Bullymong Pile",
            Self::IcePile => "Ice Pile",
            Self::SkagPile => "Skag Pile",
        }
    }

    /// Default hit points before a weapon shot smashes the pile (**UNVERIFIED** host tuning).
    pub const fn default_hp(self) -> f32 {
        match self {
            Self::BullymongPile => 18.0,
            Self::IcePile => 24.0,
            Self::SkagPile => 16.0,
        }
    }

    /// Stand-in audio cue name for smashing this pile (**UNVERIFIED**).
    pub const fn audio_event(self) -> &'static str {
        match self {
            Self::BullymongPile => "Ak_Play_Obj_BullyMong_Pile_Open",
            Self::IcePile => "Ak_Play_Obj_Ice_Pile_Break",
            Self::SkagPile => "Ak_Play_Obj_Skag_Pile_Open",
        }
    }
}

/// Action source passed to [`DestructiblePileState::smash`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PileSmashSource {
    /// Player `[E]` interact key — always smashes intact piles immediately.
    Interact,
    /// Player melee strike — always smashes intact piles immediately.
    Melee,
    /// Weapon or explosion hit — subtracts finite positive damage until `hp <= 0.0`.
    WeaponHit { damage: f32 },
}

/// Loot pickup categories ejected when smashing a [`DestructiblePile`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PileLootDropKind {
    AmmoPack { family: WeaponFamily, amount: u16 },
    CashStack { amount: u32 },
    HealthVial { amount: f32 },
    EridiumShard { amount: u16 },
}

/// Bounded loot-pop descriptor emitted once when a [`DestructiblePile`] is smashed (**UNVERIFIED** host tuning).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PileLootPopDescriptor {
    pub pile_id: u64,
    pub kind: PileLootDropKind,
    pub origin: [f32; 3],
    pub velocity: [f32; 3],
    pub is_eridium_bonus: bool,
}

/// One placed smashable pile tracked by [`DestructiblePileState`] (**UNVERIFIED** host tuning).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DestructiblePile {
    pub id: u64,
    pub kind: DestructiblePileKind,
    pub pos: [f32; 3],
    pub max_hp: f32,
    pub hp: f32,
    pub smashed: bool,
    pub seed: u64,
    pub smash_source: Option<PileSmashSource>,
}

impl DestructiblePile {
    pub const fn new(id: u64, kind: DestructiblePileKind, pos: [f32; 3], seed: u64) -> Self {
        let max_hp = kind.default_hp();
        Self {
            id,
            kind,
            pos,
            max_hp,
            hp: max_hp,
            smashed: false,
            seed,
            smash_source: None,
        }
    }
}

/// Deterministic SplitMix64 step for pile loot-pop synthesis (pure Rust, zero external RNG state).
#[inline]
fn pile_splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[inline]
fn pile_rand_unit(state: &mut u64) -> f32 {
    let raw = (pile_splitmix64(state) >> 40) as f32;
    (raw / ((1u32 << 24) as f32)).clamp(0.0, 0.999_999)
}

/// Bounded, `Send + Sync`, one-shot-idempotent manager for smashable Bullymong / Ice / Skag piles
/// (**UNVERIFIED** host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct DestructiblePileState {
    piles: Vec<DestructiblePile>,
    next_id: u64,
}

impl Default for DestructiblePileState {
    fn default() -> Self {
        Self::new()
    }
}

impl DestructiblePileState {
    pub const fn new() -> Self {
        Self {
            piles: Vec::new(),
            next_id: 1,
        }
    }

    pub fn piles(&self) -> &[DestructiblePile] {
        &self.piles
    }

    pub fn get(&self, pile_id: u64) -> Option<&DestructiblePile> {
        self.piles.iter().find(|p| p.id == pile_id)
    }

    pub fn intact_count(&self) -> usize {
        self.piles.iter().filter(|p| !p.smashed).count()
    }

    pub fn smashed_count(&self) -> usize {
        self.piles.iter().filter(|p| p.smashed).count()
    }

    pub fn clear(&mut self) {
        self.piles.clear();
    }

    /// Spawns an intact smashable pile at `pos` if below [`MAX_DESTRUCTIBLE_PILES`] and `pos` is finite.
    pub fn spawn_pile(&mut self, kind: DestructiblePileKind, pos: [f32; 3], seed: u64) -> Option<u64> {
        if self.piles.len() >= MAX_DESTRUCTIBLE_PILES || !pos.iter().all(|v| v.is_finite()) {
            return None;
        }
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        self.piles.push(DestructiblePile::new(id, kind, pos, seed));
        Some(id)
    }

    /// Smashes or damages `pile_id`.
    ///
    /// Strictly idempotent: once `smashed == true`, subsequent calls return an empty `Vec` and never double-drop.
    pub fn smash(&mut self, pile_id: u64, source: PileSmashSource) -> Vec<PileLootPopDescriptor> {
        let Some(idx) = self.piles.iter().position(|p| p.id == pile_id) else {
            return Vec::new();
        };
        if self.piles[idx].smashed {
            return Vec::new();
        }
        match source {
            PileSmashSource::Interact | PileSmashSource::Melee => {
                self.piles[idx].hp = 0.0;
                self.piles[idx].smashed = true;
                self.piles[idx].smash_source = Some(source);
            }
            PileSmashSource::WeaponHit { damage } => {
                if !(damage.is_finite() && damage > 0.0) {
                    return Vec::new();
                }
                self.piles[idx].hp = (self.piles[idx].hp - damage).max(0.0);
                if self.piles[idx].hp > 0.0 {
                    return Vec::new();
                }
                self.piles[idx].smashed = true;
                self.piles[idx].smash_source = Some(source);
            }
        }
        let pile = self.piles[idx];
        Self::roll_loot_pops(&pile)
    }

    /// Generates `1..=3` deterministic, bounded loot-pop descriptors with upward parabolic ejection velocity
    /// (**UNVERIFIED** host tuning).
    fn roll_loot_pops(pile: &DestructiblePile) -> Vec<PileLootPopDescriptor> {
        let mut rng = pile.seed ^ pile.id.wrapping_mul(0xD1B5_4A32_D192_ED03);
        let count = 1 + ((pile_splitmix64(&mut rng) % 3) as usize);
        let mut out = Vec::with_capacity(count);
        let base_angle = f64::from(pile_rand_unit(&mut rng)) * core::f64::consts::TAU;
        let eridium_chance = match pile.kind {
            DestructiblePileKind::BullymongPile => 0.14,
            DestructiblePileKind::IcePile => 0.18,
            DestructiblePileKind::SkagPile => 0.12,
        };

        for i in 0..count {
            let roll = pile_rand_unit(&mut rng);
            let (kind, is_eridium_bonus) = if i == count - 1 && pile_rand_unit(&mut rng) < eridium_chance {
                (PileLootDropKind::EridiumShard { amount: 1 }, true)
            } else if roll < 0.40 {
                let family_idx = (pile_splitmix64(&mut rng) as usize) % WeaponFamily::ALL.len();
                let family = WeaponFamily::ALL[family_idx];
                let amount = match family {
                    WeaponFamily::Launcher => 2,
                    WeaponFamily::SniperRifle => 10,
                    WeaponFamily::Shotgun => 8,
                    WeaponFamily::AssaultRifle => 24,
                    WeaponFamily::Smg => 28,
                    WeaponFamily::Pistol => 18,
                };
                (PileLootDropKind::AmmoPack { family, amount }, false)
            } else if roll < 0.78 {
                let amount = 5 + ((pile_splitmix64(&mut rng) % 21) as u32);
                (PileLootDropKind::CashStack { amount }, false)
            } else {
                (PileLootDropKind::HealthVial { amount: 25.0 }, false)
            };

            let angle = base_angle + (i as f64) * (core::f64::consts::TAU / (count as f64));
            let speed = PILE_LOOT_POP_SPEED_MIN_UU_S
                + pile_rand_unit(&mut rng) * (PILE_LOOT_POP_SPEED_MAX_UU_S - PILE_LOOT_POP_SPEED_MIN_UU_S);
            let vz = PILE_LOOT_POP_VZ_BASE_UU_S + pile_rand_unit(&mut rng) * 65.0;
            let vx = (cos_f64(angle) as f32) * speed;
            let vy = (sin_f64(angle) as f32) * speed;
            out.push(PileLootPopDescriptor {
                pile_id: pile.id,
                kind,
                origin: [pile.pos[0], pile.pos[1], pile.pos[2] + 18.0],
                velocity: [vx, vy, vz],
                is_eridium_bonus,
            });
        }
        out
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
        assert!((red.kind.open_duration_s() - 2.40).abs() < 1e-4);

        let ammo = &reg.containers()[2];
        assert_eq!(ammo.kind, LootContainerKind::AmmoCrate);
        assert_eq!(ammo.kind.open_prompt(), "[E] OPEN AMMO CRATE");
        assert!((ammo.kind.open_duration_s() - 1.6333).abs() < 1e-4);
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
        assert_eq!(drops.len(), 6);
        assert!(drops.iter().all(|d| d.is_perched && d.velocity == [0.0, 0.0, 0.0] && d.attachment_socket.is_some()));
        assert_eq!(reg.get(1).unwrap().state, LootContainerOpenState::Opening(0.0));
        assert!(reg.get(1).unwrap().loot_spawned);
        assert_eq!(reg.lid_open_fraction(1), 0.0);

        // Double-open refusal does not reset progress or spawn duplicate drops.
        let red_dur = LootContainerKind::RedWeaponChest.open_duration_s();
        let ammo_dur = LootContainerKind::AmmoCrate.open_duration_s();
        let half_red = red_dur * 0.5;
        reg.step(half_red);
        assert!((reg.lid_open_fraction(1) - 0.5).abs() < 1e-4);
        assert!(reg.open_container(1, 8, 1234).is_none());
        assert!((reg.lid_open_fraction(1) - 0.5).abs() < 1e-4);

        // Open the ammo crate (cooked 1.6333s) mid-way through chest opening (cooked 2.40s) and finish both.
        assert!(reg.open_container(2, 8, 1234).is_some());
        reg.step(half_red);
        assert_eq!(reg.get(1).unwrap().state, LootContainerOpenState::Open);
        assert_eq!(reg.lid_open_fraction(1), 1.0);
        assert!(matches!(reg.get(2).unwrap().state, LootContainerOpenState::Opening(_)));
        assert!((reg.lid_open_fraction(2) - (half_red / ammo_dur)).abs() < 1e-3);

        reg.step(ammo_dur);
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
                if kind == LootContainerKind::TrashPile {
                    assert!(!drop.is_perched(), "BullymongPile drops must be ejected");
                    assert_eq!(drop.attachment_socket(), None);
                    assert!(drop.velocity[2] > 0.0, "BullymongPile drop must pop upward");
                } else {
                    assert!(drop.is_perched(), "{kind:?} drops must perch stationary on container sockets");
                    assert_eq!(drop.velocity, [0.0, 0.0, 0.0], "{kind:?} drops must have zero launch velocity");
                    assert!(drop.attachment_socket().is_some(), "{kind:?} drops must carry cooked socket name");
                }
            }
            match kind {
                LootContainerKind::GoldenChest => {
                    assert_eq!(da.len(), 2);
                    assert!(da.iter().all(|d| matches!(
                        d.item_kind,
                        ContainerDropItemKind::RolledWeapon
                            | ContainerDropItemKind::RolledShield
                            | ContainerDropItemKind::RolledGrenadeMod
                    )));
                    assert_ne!(da[0].origin, da[1].origin);
                }
                LootContainerKind::RedWeaponChest | LootContainerKind::WhiteWeaponChest => {
                    assert!(da.len() >= 2);
                    assert!(da.iter().any(|d| matches!(d.item_kind, ContainerDropItemKind::RolledWeapon)));
                    assert!(da.iter().any(|d| matches!(d.item_kind, ContainerDropItemKind::AmmoBox)));
                }
                LootContainerKind::AmmoCrate => {
                    assert!((4..=6).contains(&da.len()));
                    assert!(da.iter().all(|d| matches!(
                        d.item_kind,
                        ContainerDropItemKind::AmmoBox | ContainerDropItemKind::HealthVial
                    )));
                }
                LootContainerKind::Locker => {
                    assert!((1..=2).contains(&da.len()));
                }
                LootContainerKind::MoneyBox | LootContainerKind::CardboardBox => {
                    assert_eq!(da.len(), 1);
                }
                LootContainerKind::TrashPile => {
                    assert!((1..=3).contains(&da.len()));
                }
            }
        }

        // Verify MoneyBox produces Eridium on at least some deterministic seeds.
        let mut saw_eridium = false;
        for seed in 0..128u64 {
            let mut m = LootContainerRegistry::from_placements([LootContainerPlacement {
                object_path: "Synth.MoneyBox".into(),
                kind: LootContainerKind::MoneyBox,
                pos: [0.0, 0.0, 0.0],
                yaw_rad: 0.0,
            }]);
            let drops = m.open_container(1, 10, seed).unwrap();
            assert_eq!(drops.len(), 1);
            assert!(drops[0].is_perched);
            assert_eq!(drops[0].attachment_socket, Some("Ammo1"));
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
    fn hyperion_minibox_smallbox_meshes_classification_and_cooked_socket_tables() {
        // Swapped mesh/anim regression guard:
        //   HyperionMinibox  -> Skel_HyperionMiscLocker (1 socket Ammo1)
        //   HyperionSmallBox -> Skel_Hyperion_Misc2     (3 sockets Ammo1..3)
        assert_eq!(
            LootContainerMeshHint::HyperionMinibox.skeletal_mesh_leaves()[0],
            "Skel_HyperionMiscLocker"
        );
        assert_eq!(
            LootContainerMeshHint::HyperionMinibox.anim_set_leaves()[0],
            "Anim_HyperionMiscLocker"
        );
        assert_eq!(
            LootContainerMeshHint::HyperionSmallBox.skeletal_mesh_leaves()[0],
            "Skel_Hyperion_Misc2"
        );
        assert_eq!(
            LootContainerMeshHint::HyperionSmallBox.anim_set_leaves()[0],
            "Anim_Hyperion_Misc2"
        );
        assert_eq!(
            LootContainerMeshHint::from_hints(
                &["InteractiveObj_HyperionMinibox".into()],
                LootContainerKind::MoneyBox,
            ),
            LootContainerMeshHint::HyperionMinibox
        );
        assert_eq!(
            LootContainerMeshHint::from_hints(
                &["InteractiveObj_HyperionSmallbox".into()],
                LootContainerKind::Locker,
            ),
            LootContainerMeshHint::HyperionSmallBox
        );

        // Hint classification explicitly matches HyperionMinibox and does not misclassify
        // HyperionSmallbox as CardboardBox.
        let mini_kind = classify_loot_container_hints(&["InteractiveObj_HyperionMinibox".into()]);
        assert!(mini_kind.is_some(), "HyperionMinibox must classify as a loot container");
        let small_kind = classify_loot_container_hints(&["InteractiveObj_HyperionSmallbox".into()]);
        assert!(small_kind.is_some(), "HyperionSmallbox must classify as a loot container");
        assert_ne!(
            small_kind,
            Some(LootContainerKind::CardboardBox),
            "HyperionSmallbox must NOT be misclassified as CardboardBox"
        );

        // StorageLocker rolls stationary 1-2 item configs with exact socket names across seeds.
        let mut saw_ammo1 = false;
        let mut saw_gun1 = false;
        let mut saw_shield = false;
        let mut saw_grenade = false;
        let mut saw_combo = false;
        for seed in 0..300u64 {
            let mut reg = LootContainerRegistry::from_placements([LootContainerPlacement {
                object_path: "Synth.StorageLocker_0".into(),
                kind: LootContainerKind::Locker,
                pos: [100.0, 200.0, 30.0],
                yaw_rad: 0.25,
            }]);
            let drops = reg.open_container(1, 5, seed).expect("open locker");
            assert!((1..=2).contains(&drops.len()), "StorageLocker must drop 1-2 items, got {}", drops.len());
            for d in &drops {
                assert!(d.is_perched);
                assert_eq!(d.velocity, [0.0, 0.0, 0.0]);
                assert!(d.attachment_socket.is_some());
                match d.attachment_socket {
                    Some("Ammo1") => saw_ammo1 = true,
                    Some("Gun1") => saw_gun1 = true,
                    Some("Shield") => saw_shield = true,
                    Some("Grenade") => saw_grenade = true,
                    other => panic!("unexpected StorageLocker socket {other:?}"),
                }
            }
            if drops.len() == 2 {
                saw_combo = true;
            }
        }
        assert!(saw_ammo1 && saw_gun1 && saw_shield && saw_grenade && saw_combo);

        // BullymongPile rolls ejected drops (`is_perched == false`, `attachment_socket == None`, velocity[2] > 0).
        let mut pile_reg = LootContainerRegistry::from_placements([LootContainerPlacement {
            object_path: "Synth.BullymongPile_0".into(),
            kind: LootContainerKind::TrashPile,
            pos: [50.0, 60.0, 10.0],
            yaw_rad: 1.0,
        }]);
        let pile_drops = pile_reg.open_container(1, 3, 77).expect("open pile");
        assert!(!pile_drops.is_empty());
        for d in &pile_drops {
            assert!(!d.is_perched);
            assert_eq!(d.attachment_socket, None);
            assert!(d.velocity[2] > 0.0);
        }

        // Dumpster & Toilet are stationary (not ejected) despite sharing TrashPile kind.
        let mut dumpster_reg = LootContainerRegistry::from_placements([
            LootContainerPlacement {
                object_path: "Synth.Dumpster_0".into(),
                kind: LootContainerKind::TrashPile,
                pos: [0.0, 0.0, 0.0],
                yaw_rad: 0.0,
            },
            LootContainerPlacement {
                object_path: "Synth.Toilet_0".into(),
                kind: LootContainerKind::TrashPile,
                pos: [100.0, 0.0, 0.0],
                yaw_rad: 0.0,
            },
        ]);
        let dumpster_drops = dumpster_reg.open_container(1, 5, 11).expect("open dumpster");
        assert!((2..=3).contains(&dumpster_drops.len()));
        assert!(dumpster_drops.iter().all(|d| d.is_perched && d.velocity == [0.0, 0.0, 0.0] && d.attachment_socket.is_some()));
        let toilet_drops = dumpster_reg.open_container(2, 5, 11).expect("open toilet");
        assert_eq!(toilet_drops.len(), 1);
        assert!(toilet_drops[0].is_perched && toilet_drops[0].attachment_socket == Some("Ammo1"));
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

        // Open GoldenChest (id=1, cooked TreasureChest Open = 3.6086s) at t=10.0 via timestamped open_container_at.
        let golden_dur = f64::from(LootContainerKind::GoldenChest.open_duration_s());
        let drops = reg.open_container_at(1, 8, 99, 10.0).expect("open golden chest");
        assert_eq!(drops.len(), 2);

        // Before start or NaN time -> safely clamped to 0.0, never NaN.
        let g = reg.get(1).unwrap();
        assert_eq!(g.lid_open_fraction_at(9.5), 0.0);
        assert_eq!(g.lid_open_fraction_at(f64::NAN), 0.0);
        assert_eq!(g.lid_open_fraction_at(f64::INFINITY), 0.0);
        assert_eq!(g.lid_pitch_rad(f64::NAN), 0.0);

        // Mid-open (50% linear): linear_open_fraction_at is 0.50; lid_open_fraction_at ease-out is 0.875.
        let t_mid = 10.0 + golden_dur * 0.5;
        let t_done = 10.0 + golden_dur + 0.25;
        assert!((g.linear_open_fraction_at(t_mid) - 0.5).abs() < 1e-4);
        assert!((reg.linear_open_fraction_at(1, t_mid) - 0.5).abs() < 1e-4);
        let mid_frac = g.lid_open_fraction_at(t_mid);
        assert!((mid_frac - 0.875).abs() < 1e-4, "expected 0.875 ease-out, got {mid_frac:?}");
        assert!((reg.lid_open_fraction_at(1, t_mid) - 0.875).abs() < 1e-4);
        let mid_pitch = g.lid_pitch_rad(t_mid);
        assert!((mid_pitch - 0.875 * LootContainerKind::GoldenChest.max_lid_pitch_rad()).abs() < 1e-4);

        // Monotonic progression from 0.0 -> 1.0 over open_duration_s.
        let mut prev = -1.0_f32;
        for step in 0..=10 {
            let t = 10.0 + (step as f64) * (golden_dur / 10.0);
            let f = g.lid_open_fraction_at(t);
            assert!(f.is_finite() && (0.0..=1.0).contains(&f));
            assert!(f >= prev, "ease-out must be monotonic: {prev:?} -> {f:?}");
            prev = f;
        }
        assert_eq!(g.lid_open_fraction_at(t_done), 1.0);
        assert!((g.lid_pitch_rad(t_done) - LootContainerKind::GoldenChest.max_lid_pitch_rad()).abs() < 1e-5);

        // step_at(now_s) transitions OpeningSince -> Open once open_duration_s elapses.
        assert_eq!(reg.step_at(t_mid), 0);
        assert!(!reg.get(1).unwrap().is_open());
        assert_eq!(reg.step_at(t_done), 1);
        assert!(reg.get(1).unwrap().is_open());
        assert_eq!(reg.lid_open_fraction(1), 1.0);
        assert_eq!(reg.get(1).unwrap().lid_open_fraction(), 1.0);

        // Also test step()-driven Opening(elapsed) on RedWeaponChest + all other kinds.
        for id in 2..=6 {
            assert!(reg.open_container(id, 8, 77).is_some());
        }
        let red_half = LootContainerKind::RedWeaponChest.open_duration_s() * 0.5;
        reg.step(red_half); // Red chest 50% linear -> transform_update carries linear 0.50 for 1:1 cooked clip playback.
        let updates = reg.collect_transform_updates(t_done);
        assert_eq!(updates[0].lid_open_fraction, 1.0);
        assert_eq!(updates[0].glow_intensity, 1.0);
        assert!((updates[1].lid_open_fraction - 0.5).abs() < 1e-4);
        assert!((updates[1].lid_pitch_rad - 0.875 * LootContainerKind::RedWeaponChest.max_lid_pitch_rad()).abs() < 1e-4);
        assert!(updates[1].glow_intensity > closed[1].glow_intensity);
        // Distinct realistic open angles across container kinds once fully open.
        reg.step(5.0);
        let full = reg.collect_transform_updates(t_done + 5.0);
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

    #[test]
    fn w6_5_cooked_open_durations_and_hyperion_ammo_tray_spread() {
        // 1. Cooked Open durations match audited AnimSequence lengths (HyperionAmmo > 1.0s, not 0.35s).
        assert!(
            LootContainerMeshHint::HyperionAmmo.open_duration_s() > 1.5,
            "HyperionAmmo cooked Open duration must exceed 1.5s, got {:?}",
            LootContainerMeshHint::HyperionAmmo.open_duration_s()
        );
        assert!(
            LootContainerKind::AmmoCrate.open_duration_s() > 1.5,
            "AmmoCrate Open duration must exceed 1.5s, got {:?}",
            LootContainerKind::AmmoCrate.open_duration_s()
        );
        assert!((LootContainerMeshHint::DahlAmmo.open_duration_s() - 1.20).abs() < 1e-3);
        assert!((LootContainerMeshHint::StorageLocker.open_duration_s() - 0.50).abs() < 1e-3);
        assert!((LootContainerMeshHint::HyperionChest.open_duration_s() - 2.40).abs() < 1e-3);
        assert!((LootContainerMeshHint::TreasureChest.open_duration_s() - 3.6086).abs() < 1e-3);
        assert!((LootContainerMeshHint::HyperionSmallBox.open_duration_s() - 2.00).abs() < 1e-3);
        assert!((LootContainerMeshHint::HyperionMinibox.open_duration_s() - 1.2333).abs() < 1e-3);
        for &hint in LootContainerMeshHint::ALL {
            let d = hint.open_duration_s();
            assert!(d.is_finite() && d >= 0.45 && d <= 5.5, "unexpected open duration {d:?} for {hint:?}");
        }

        // 2. HyperionAmmo_AlwaysHealth spawns 6 drops (`Ammo3..6`, `health1`, `Health2`) spread
        //    cleanly across the 3 unfolded trays (`Trey01`, `Trey02`, `Trey03`) above Z + 50 uu
        //    with minimum pairwise distance >= 20 uu (NEVER crammed into a +/-12 uu line!).
        let base_pos = [1000.0_f32, 2000.0, 300.0];
        let mut reg = LootContainerRegistry::from_placements([LootContainerPlacement {
            object_path: "Synth.HyperionAmmo_AlwaysHealth_0".into(),
            kind: LootContainerKind::AmmoCrate,
            pos: base_pos,
            yaw_rad: 0.35,
        }]);
        let drops = reg.open_container(1, 5, 1337).expect("open HyperionAmmo_AlwaysHealth");
        assert_eq!(drops.len(), 6, "AlwaysHealth HyperionAmmo must spawn 6 perched drops");
        let sockets: Vec<Option<&'static str>> = drops.iter().map(|d| d.attachment_socket).collect();
        assert_eq!(
            sockets,
            vec![
                Some("Ammo3"),
                Some("Ammo4"),
                Some("Ammo5"),
                Some("Ammo6"),
                Some("health1"),
                Some("Health2"),
            ]
        );
        for d in &drops {
            assert!(d.is_perched);
            assert_eq!(d.velocity, [0.0, 0.0, 0.0]);
            assert!(
                d.origin[2] >= base_pos[2] + 50.0,
                "HyperionAmmo drop {:?} must rest on open tray above Z+50, got z={:?}",
                d.attachment_socket,
                d.origin[2]
            );
        }
        let mut min_pair_dist = f64::INFINITY;
        let mut max_pair_dist = 0.0_f64;
        for i in 0..drops.len() {
            for j in (i + 1)..drops.len() {
                let dx = f64::from(drops[i].origin[0] - drops[j].origin[0]);
                let dy = f64::from(drops[i].origin[1] - drops[j].origin[1]);
                let dz = f64::from(drops[i].origin[2] - drops[j].origin[2]);
                let dist = sqrt_f64(dx * dx + dy * dy + dz * dz);
                min_pair_dist = min_pair_dist.min(dist);
                max_pair_dist = max_pair_dist.max(dist);
            }
        }
        assert!(
            min_pair_dist >= 20.0,
            "HyperionAmmo tray drops must spread cleanly (>= 20 uu apart), min_pair_dist={min_pair_dist:?}"
        );
        assert!(
            max_pair_dist >= 120.0,
            "HyperionAmmo drops must span Trey01..Trey02 wings (>= 120 uu), max_pair_dist={max_pair_dist:?}"
        );

        // 3. DahlAmmo spawns its 2x3 grid at z = base_z + 44 uu with wide spacing, and
        //    open_container_at_with_socket_pose applies caller-supplied cooked socket poses.
        let mut dahl_reg = LootContainerRegistry::from_placements([LootContainerPlacement {
            object_path: "Synth.DahlAmmo_0".into(),
            kind: LootContainerKind::AmmoCrate,
            pos: [50.0, 60.0, 10.0],
            yaw_rad: 0.0,
        }]);
        let dahl_drops = dahl_reg
            .open_container_at_with_socket_pose(1, 5, 42, 100.0, |hint, pos, _yaw, sock| {
                assert_eq!(hint, LootContainerMeshHint::DahlAmmo);
                if sock == "Ammo1" {
                    Some([pos[0] + 1.0, pos[1] + 2.0, pos[2] + 44.5])
                } else {
                    None
                }
            })
            .expect("open DahlAmmo");
        assert!(dahl_drops.len() >= 4);
        assert_eq!(dahl_drops[0].origin, [51.0, 62.0, 54.5]);
        for d in &dahl_drops[1..] {
            assert!((d.origin[2] - 54.0).abs() < 1e-3);
        }
        // DahlAmmo uses its own 1.20s cooked Open duration (not HyperionAmmo's 1.6333s).
        assert_eq!(dahl_reg.get(1).unwrap().open_duration_s(), 1.20);
        assert!((dahl_reg.linear_open_fraction_at(1, 100.60) - 0.5).abs() < 1e-4);
    }
}

#[cfg(test)]
mod multi_interact_arbiter_tests {
    use super::*;

    #[test]
    fn arbiter_disambiguates_clustered_npc_vending_machine_and_chest_by_crosshair() {
        let mut arbiter = InteractPromptArbiter::new();
        let eye = [0.0, 0.0, 64.0];
        let candidates = [
            InteractCandidate::new(10, InteractCandidateKind::NpcTalk, [150.0, 0.0, 64.0])
                .with_subject_label("Shopkeeper"),
            InteractCandidate::new(20, InteractCandidateKind::VendingMachine, [145.0, 52.0, 64.0])
                .with_subject_label("Gun Machine"),
            InteractCandidate::new(30, InteractCandidateKind::LootContainer, [145.0, -52.0, 40.0])
                .with_aim_height_offset(24.0)
                .with_subject_label("Weapon Chest"),
        ];

        // Looking straight ahead selects NPC.
        let pick_npc = arbiter.select(eye, [1.0, 0.0, 0.0], &candidates).expect("npc selected");
        assert_eq!(pick_npc.id, 10);
        assert_eq!(pick_npc.kind, InteractCandidateKind::NpcTalk);
        assert_eq!(pick_npc.primary_prompt, "[E] Talk");
        assert_eq!(pick_npc.hud_frame_hint, "talk");

        // Turning clearly toward the vending machine selects it cleanly.
        let pick_shop = arbiter
            .select(eye, [0.92, 0.39, 0.0], &candidates)
            .expect("vending machine selected");
        assert_eq!(pick_shop.id, 20);
        assert_eq!(pick_shop.kind, InteractCandidateKind::VendingMachine);
        assert_eq!(pick_shop.primary_prompt, "[E] Shop");
        assert_eq!(pick_shop.hud_frame_hint, "shop");

        // Turning clearly toward the loot chest selects it cleanly.
        let pick_chest = arbiter
            .select(eye, [0.92, -0.39, 0.0], &candidates)
            .expect("loot chest selected");
        assert_eq!(pick_chest.id, 30);
        assert_eq!(pick_chest.kind, InteractCandidateKind::LootContainer);
        assert_eq!(pick_chest.primary_prompt, "[E] Open");
        assert_eq!(pick_chest.hud_frame_hint, "open");
    }

    #[test]
    fn arbiter_hysteresis_prevents_boundary_flicker_between_clustered_targets() {
        let mut arbiter = InteractPromptArbiter::new();
        let eye = [0.0, 0.0, 0.0];
        let candidates = [
            InteractCandidate::new(1, InteractCandidateKind::VendingMachine, [160.0, -24.0, 0.0]),
            InteractCandidate::new(2, InteractCandidateKind::BlackMarket, [160.0, 24.0, 0.0]),
        ];

        // Aim slightly toward candidate 1 first.
        let first = arbiter.select(eye, [1.0, -0.15, 0.0], &candidates).unwrap();
        assert_eq!(first.id, 1);
        assert!(!first.retained_via_hysteresis);

        // Nudge slightly past the midpoint toward candidate 2: hysteresis retains candidate 1 without flicker.
        let nudged = arbiter.select(eye, [1.0, 0.04, 0.0], &candidates).unwrap();
        assert_eq!(nudged.id, 1);
        assert!(nudged.retained_via_hysteresis);

        // Deliberate turn onto candidate 2 breaks hysteresis cleanly.
        let switched = arbiter.select(eye, [0.95, 0.30, 0.0], &candidates).unwrap();
        assert_eq!(switched.id, 2);
        assert!(!switched.retained_via_hysteresis);
    }

    #[test]
    fn arbiter_formats_primary_and_secondary_hold_equip_hints() {
        let mut arbiter = InteractPromptArbiter::new();
        let pickup = InteractCandidate::new(42, InteractCandidateKind::LootPickup, [120.0, 0.0, 0.0])
            .with_subject_label("Synthetic Repeater")
            .with_secondary_hold(InteractHoldHint::equip_weapon());

        let picked = arbiter
            .select([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], &[pickup])
            .expect("pickup selected");
        assert_eq!(picked.primary_prompt, "[E] Pick Up");
        assert_eq!(picked.secondary_prompt.as_deref(), Some("[Hold E] Equip"));
        assert_eq!(picked.combined_prompt, "[E] Pick Up / [Hold E] Equip");
        assert_eq!(picked.hud_frame_hint, "pickup");
    }

    #[test]
    fn arbiter_sanitizes_nan_inf_and_zero_rays_without_panic() {
        let mut arbiter = InteractPromptArbiter::new();
        let valid = InteractCandidate::new(7, InteractCandidateKind::FastTravel, [120.0, 0.0, 0.0]);
        let bad_pos =
            InteractCandidate::new(8, InteractCandidateKind::QuickChange, [f32::NAN, 0.0, 0.0]);
        let bad_range = InteractCandidate::new(9, InteractCandidateKind::Door, [100.0, 0.0, 0.0])
            .with_max_range(f32::INFINITY);
        let bad_cone =
            InteractCandidate::new(11, InteractCandidateKind::SwitchOrLever, [100.0, 0.0, 0.0])
                .with_min_cone_dot(f32::NAN);

        // Invalid eye/forward returns None and clears focus.
        assert!(arbiter.select([f32::NAN, 0.0, 0.0], [1.0, 0.0, 0.0], &[valid.clone()]).is_none());
        assert!(arbiter.select([0.0, 0.0, 0.0], [0.0, 0.0, 0.0], &[valid.clone()]).is_none());
        assert!(arbiter.select([0.0, 0.0, 0.0], [f32::INFINITY, 0.0, 0.0], &[valid.clone()]).is_none());

        // Malformed candidates are skipped while the finite valid candidate still wins.
        let picked = arbiter
            .select([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], &[bad_pos, bad_range, bad_cone, valid])
            .expect("valid candidate wins over NaN/Inf candidates");
        assert_eq!(picked.id, 7);
        assert_eq!(picked.kind, InteractCandidateKind::FastTravel);
        assert!(picked.distance_uu.is_finite() && picked.aim_dot.is_finite() && picked.score.is_finite());
    }

    #[test]
    fn arbiter_covers_all_ten_categories_and_revive_priority_tie_break() {
        let all_kinds = [
            InteractCandidateKind::NpcTalk,
            InteractCandidateKind::FastTravel,
            InteractCandidateKind::QuickChange,
            InteractCandidateKind::VendingMachine,
            InteractCandidateKind::BlackMarket,
            InteractCandidateKind::LootContainer,
            InteractCandidateKind::LootPickup,
            InteractCandidateKind::SwitchOrLever,
            InteractCandidateKind::Door,
            InteractCandidateKind::ReviveAlly,
        ];
        for kind in all_kinds {
            assert!(!kind.default_action_label().is_empty());
            assert!(kind.default_max_range_uu().is_finite() && kind.default_max_range_uu() > 0.0);
            assert!((-1.0..=1.0).contains(&kind.default_aim_cone_min_dot()));
            assert!(!kind.hud_frame_hint().is_empty());
        }

        // Co-located pickup and downed ally: ReviveAlly wins exact overlap.
        let mut arbiter = InteractPromptArbiter::new();
        let res = arbiter
            .select(
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                &[
                    InteractCandidate::new(1, InteractCandidateKind::LootPickup, [100.0, 0.0, 0.0]),
                    InteractCandidate::new(2, InteractCandidateKind::ReviveAlly, [100.0, 0.0, 0.0]),
                ],
            )
            .expect("revive wins overlap");
        assert_eq!(res.kind, InteractCandidateKind::ReviveAlly);
        assert_eq!(res.primary_prompt, "[E] Revive");
    }
}

#[cfg(test)]
mod w4_interact_vacuum_and_priority_tests {
    use super::*;

    #[test]
    fn tap_vs_hold_vacuum_collects_consumables_skips_weapons_and_respects_full_pools() {
        let mut tracker = HoldInteractTracker::new();
        assert_eq!(tracker.config().tap_max_sec, TAP_INTERACT_MAX_SEC);
        assert_eq!(tracker.config().hold_threshold_sec, HOLD_VACUUM_THRESHOLD_SEC);
        assert_eq!(tracker.config().vacuum_radius_uu, VACUUM_PICKUP_RADIUS_UU);

        // 1. Quick tap (< 0.25 s) on aimed consumable -> PickUp on release.
        let consumable = HoldAimedTarget::Consumable { id: 10 };
        assert_eq!(tracker.update(0.10, true, consumable, false), HoldInteractOutcome::None);
        assert!(tracker.is_down());
        assert_eq!(
            tracker.update(0.05, false, consumable, false),
            HoldInteractOutcome::PickUp { target_id: 10 }
        );
        assert!(!tracker.is_down());

        // 2. Quick tap (< 0.25 s) on aimed closed container -> OpenContainer; on door/NPC -> Interact.
        assert_eq!(
            tracker.update(0.08, true, HoldAimedTarget::ClosedContainer { id: 20 }, false),
            HoldInteractOutcome::None
        );
        assert_eq!(
            tracker.update(0.016, false, HoldAimedTarget::ClosedContainer { id: 20 }, false),
            HoldInteractOutcome::OpenContainer { target_id: 20 }
        );
        assert_eq!(
            tracker.update(0.05, true, HoldAimedTarget::InteractiveObject { id: 30 }, false),
            HoldInteractOutcome::None
        );
        assert_eq!(
            tracker.update(0.016, false, HoldAimedTarget::InteractiveObject { id: 30 }, false),
            HoldInteractOutcome::Interact { target_id: 30 }
        );

        // 3. Releasing inside the 0.25..0.28 s deadzone cancels cleanly (no tap, no vacuum).
        assert_eq!(tracker.update(0.26, true, consumable, false), HoldInteractOutcome::None);
        assert_eq!(tracker.update(0.01, false, consumable, false), HoldInteractOutcome::None);

        // 4. Holding >= 0.28 s (28 x 0.01 s steps) fires VacuumConsumables exactly once per press.
        let mut fired = HoldInteractOutcome::None;
        for step in 0..28 {
            let out = tracker.update(0.01, true, consumable, false);
            if step < 27 {
                assert_eq!(out, HoldInteractOutcome::None, "must not fire before 0.28s (step {step:?})");
            } else {
                fired = out;
            }
        }
        assert_eq!(
            fired,
            HoldInteractOutcome::VacuumConsumables {
                radius_uu: VACUUM_PICKUP_RADIUS_UU
            }
        );
        assert!(tracker.hold_fired());
        // Holding longer and then releasing must NOT double-fire or emit a trailing tap PickUp.
        assert_eq!(tracker.update(0.10, true, consumable, false), HoldInteractOutcome::None);
        assert_eq!(tracker.update(0.016, false, consumable, false), HoldInteractOutcome::None);

        // 5. VacuumLootCandidates collects nearby eligible ammo/cash/Eridium/health/grenades within 380 uu,
        //    leaves weapons/gear on the ground, skips out-of-range/uncollectible items, and respects full pools
        //    including mid-sweep cap fill!
        let player_pos = [0.0, 0.0, 0.0];
        let pools = VacuumPoolState {
            // Pistol almost full (200/210), SMG low (100/360), Shotgun FULL (80/80).
            ammo_reserves: [200, 100, 280, 80, 72, 12],
            ammo_caps: [210, 360, 280, 80, 72, 12],
            grenade_count: 2,
            grenade_max: 3,
            health: 80.0,
            max_health: 100.0,
            eridium: 499,
            eridium_cap: 500,
        };
        let items = [
            // Ground weapon right at player's feet -> MUST be skipped by vacuum!
            VacuumLootItem::new(1, [10.0, 0.0, 0.0], VacuumLootKind::Weapon),
            // Ground shield right at player's feet -> MUST be skipped by vacuum!
            VacuumLootItem::new(2, [15.0, 0.0, 0.0], VacuumLootKind::Gear),
            // Near Pistol ammo (+18): fills 200 -> 210 (SELECTED).
            VacuumLootItem::new(
                3,
                [60.0, 0.0, 0.0],
                VacuumLootKind::Ammo {
                    family: WeaponFamily::Pistol,
                    amount: 18,
                },
            ),
            // Farther Pistol ammo (+18): pool is now 210/210 mid-sweep -> SKIPPED!
            VacuumLootItem::new(
                4,
                [120.0, 0.0, 0.0],
                VacuumLootKind::Ammo {
                    family: WeaponFamily::Pistol,
                    amount: 18,
                },
            ),
            // Full Shotgun ammo (80/80) -> SKIPPED!
            VacuumLootItem::new(
                5,
                [50.0, 0.0, 0.0],
                VacuumLootKind::Ammo {
                    family: WeaponFamily::Shotgun,
                    amount: 8,
                },
            ),
            // SMG ammo (100/360) -> SELECTED.
            VacuumLootItem::new(
                6,
                [90.0, 0.0, 0.0],
                VacuumLootKind::Ammo {
                    family: WeaponFamily::Smg,
                    amount: 24,
                },
            ),
            // Cash stack at exact 380.0 uu boundary -> SELECTED.
            VacuumLootItem::new(7, [380.0, 0.0, 0.0], VacuumLootKind::Cash { amount: 25 }),
            // Cash stack beyond 380.0 uu boundary -> SKIPPED.
            VacuumLootItem::new(8, [380.5, 0.0, 0.0], VacuumLootKind::Cash { amount: 99 }),
            // Near Health vial (+35 HP): fills 80 -> 100 (SELECTED).
            VacuumLootItem::new(9, [70.0, 0.0, 0.0], VacuumLootKind::Health { amount: 35.0 }),
            // Farther Health vial (+35 HP): health is now full mid-sweep -> SKIPPED!
            VacuumLootItem::new(10, [110.0, 0.0, 0.0], VacuumLootKind::Health { amount: 35.0 }),
            // First Eridium bar (499 -> 500) -> SELECTED.
            VacuumLootItem::new(11, [80.0, 0.0, 0.0], VacuumLootKind::Eridium { amount: 1 }),
            // Second Eridium bar (500/500 full) -> SKIPPED.
            VacuumLootItem::new(12, [100.0, 0.0, 0.0], VacuumLootKind::Eridium { amount: 1 }),
            // First Grenade (2 -> 3) -> SELECTED.
            VacuumLootItem::new(13, [85.0, 0.0, 0.0], VacuumLootKind::Grenade { amount: 1 }),
            // Second Grenade (3/3 full) -> SKIPPED.
            VacuumLootItem::new(14, [95.0, 0.0, 0.0], VacuumLootKind::Grenade { amount: 1 }),
            // Closed-cabinet hidden cash -> SKIPPED (`collectible == false`).
            VacuumLootItem::new(15, [20.0, 0.0, 0.0], VacuumLootKind::Cash { amount: 50 })
                .with_collectible(false),
        ];

        let mut vacuum = VacuumLootCandidates::with_capacity(16);
        let picked = vacuum.collect_default_radius(player_pos, &pools, &items);
        // Nearest-first deterministic order of eligible consumables:
        //   id=3 (60 uu Pistol), id=9 (70 uu Health), id=11 (80 uu Eridium),
        //   id=13 (85 uu Grenade), id=6 (90 uu SMG), id=7 (380 uu Cash).
        assert_eq!(picked, &[3, 9, 11, 13, 6, 7]);
        assert!(!picked.contains(&1), "weapons must NEVER be auto-vacuumed");
        assert!(!picked.contains(&2), "gear must NEVER be auto-vacuumed");
        assert!(!picked.contains(&4), "second Pistol box must be skipped after cap fill");
        assert!(!picked.contains(&5), "full Shotgun pool must be skipped");
        assert!(!picked.contains(&8), "out-of-radius cash must be skipped");
        assert!(!picked.contains(&10), "second Health vial must be skipped after health fills");
        assert!(!picked.contains(&12), "second Eridium bar must be skipped after cap");
        assert!(!picked.contains(&14), "second Grenade must be skipped after cap");
        assert!(!picked.contains(&15), "non-collectible gated item must be skipped");

        // When all pools are full (including health at 100/100 and Eridium at 500/500),
        // ONLY Cash is vacuumed; ammo, health, grenades, Eridium, weapons, and gear stay on ground.
        let full_pools = VacuumPoolState {
            ammo_reserves: [210, 360, 280, 80, 72, 12],
            ammo_caps: [210, 360, 280, 80, 72, 12],
            grenade_count: 3,
            grenade_max: 3,
            health: 100.0,
            max_health: 100.0,
            eridium: 500,
            eridium_cap: 500,
        };
        let cash_only = vacuum.collect_default_radius(player_pos, &full_pools, &items);
        assert_eq!(cash_only, &[7]);
    }

    #[test]
    fn hold_interact_on_aimed_ground_weapon_and_gear_emits_equip_directly() {
        let mut tracker = HoldInteractTracker::new();
        let weapon = HoldAimedTarget::GroundWeapon { id: 501 };
        let gear = HoldAimedTarget::GroundGear { id: 601 };

        // Prompt hint helper reflects BL2 weapon/gear hold-to-equip visibility.
        assert!(HoldInteractTracker::should_show_hold_equip_hint(weapon, false));
        assert!(HoldInteractTracker::should_show_hold_equip_hint(weapon, true));
        assert!(!HoldInteractTracker::should_show_hold_equip_hint(gear, false));
        assert!(HoldInteractTracker::should_show_hold_equip_hint(gear, true));
        assert!(!HoldInteractTracker::should_show_hold_equip_hint(
            HoldAimedTarget::Consumable { id: 1 },
            true
        ));

        // 1. Tap (< 0.25 s) on ground weapon emits PickUp (stash in backpack/slot).
        assert_eq!(tracker.update(0.10, true, weapon, true), HoldInteractOutcome::None);
        assert!(tracker.hold_progress() > 0.3 && tracker.hold_progress() < 0.4);
        assert_eq!(
            tracker.update(0.05, false, weapon, true),
            HoldInteractOutcome::PickUp { target_id: 501 }
        );
        assert_eq!(tracker.hold_progress(), 0.0);

        // 2. Hold (>= 0.28 s) on ground weapon with non-empty backpack emits EquipDirectly.
        assert_eq!(tracker.update(0.14, true, weapon, true), HoldInteractOutcome::None);
        assert_eq!(
            tracker.update(0.14, true, weapon, true),
            HoldInteractOutcome::EquipDirectly { target_id: 501 }
        );
        assert_eq!(tracker.hold_progress(), 1.0);
        // Continued hold & release do not emit duplicate actions.
        assert_eq!(tracker.update(0.10, true, weapon, true), HoldInteractOutcome::None);
        assert_eq!(tracker.update(0.02, false, weapon, true), HoldInteractOutcome::None);

        // 3. Explicit hold on ground weapon with empty backpack ALSO emits EquipDirectly (never vacuum).
        let pools = VacuumPoolState::default();
        let nearby = [
            VacuumLootItem::new(501, [80.0, 0.0, 0.0], VacuumLootKind::Weapon),
            VacuumLootItem::new(900, [40.0, 0.0, 0.0], VacuumLootKind::Cash { amount: 40 }),
        ];
        let mut vacuum = VacuumLootCandidates::new();
        let (out, ids) = tracker.update_with_vacuum(
            0.30,
            true,
            weapon,
            false,
            [0.0, 0.0, 0.0],
            &pools,
            &nearby,
            &mut vacuum,
        );
        assert_eq!(out, HoldInteractOutcome::EquipDirectly { target_id: 501 });
        assert!(ids.is_empty(), "holding on a ground weapon must equip it, not vacuum cash");
        let _ = tracker.update(0.016, false, weapon, false);

        // 4. Hold on aimed ground gear with non-empty backpack emits EquipDirectly.
        assert_eq!(tracker.update(0.28, true, gear, true), HoldInteractOutcome::EquipDirectly { target_id: 601 });
        tracker.reset();
        assert!(!tracker.is_down());
        assert_eq!(tracker.held_sec(), 0.0);

        // 5. Holding while aiming at consumable triggers VacuumConsumables and populates vacuum IDs.
        let (vac_out, vac_ids) = tracker.update_with_vacuum(
            0.30,
            true,
            HoldAimedTarget::Consumable { id: 900 },
            true,
            [0.0, 0.0, 0.0],
            &pools,
            &nearby,
            &mut vacuum,
        );
        assert_eq!(
            vac_out,
            HoldInteractOutcome::VacuumConsumables {
                radius_uu: VACUUM_PICKUP_RADIUS_UU
            }
        );
        assert_eq!(vac_ids, &[900]);
    }

    #[test]
    fn overlapping_open_chest_vs_perched_loot_prioritizes_perched_item_and_cluster_disambiguation() {
        let cfg = InteractArbiterConfig::default();
        let eye = [0.0, 0.0, 64.0];

        // 1. Open chest sitting directly on the ray vs perched loot item inside its tray:
        //    opened chest MUST be rejected so perched loot ALWAYS wins `[E]` focus!
        let open_chest =
            InteractTargetCandidate::new(100, InteractCandidateKind::LootContainer, [150.0, 0.0, 0.0])
                .with_aim_height_offset(LOOT_CONTAINER_AIM_CENTER_Z_UU)
                .with_interact_radius(32.0)
                .with_container_open_state(LootContainerOpenState::Open);
        let opening_chest =
            InteractTargetCandidate::new(101, InteractCandidateKind::LootContainer, [150.0, 0.0, 0.0])
                .with_aim_height_offset(LOOT_CONTAINER_AIM_CENTER_Z_UU)
                .with_container_open_state(LootContainerOpenState::Opening(0.4));
        let perched_ammo =
            InteractTargetCandidate::new(200, InteractCandidateKind::LootPickup, [150.0, 0.0, 44.0])
                .with_perched_in_container(true);
        let perched_weapon =
            InteractTargetCandidate::new(201, InteractCandidateKind::LootPickup, [150.0, 0.0, 44.0])
                .with_perched_in_container(true)
                .with_equippable_gear(true);

        // Opened & opening chests are strictly rejected even when aimed dead-center.
        assert!(score_interact_candidate(eye, [1.0, 0.0, -0.25], &open_chest, &cfg, None).is_none());
        assert!(score_interact_candidate(eye, [1.0, 0.0, -0.25], &opening_chest, &cfg, None).is_none());

        // Aiming at the open chest tray with perched ammo selects the perched ammo (never the open chest).
        let pick_ammo = pick_best_interact_target(
            eye,
            [150.0, 0.0, -20.0],
            &[open_chest, opening_chest, perched_ammo],
            &cfg,
            None,
        )
        .expect("perched ammo must win over opened chest");
        assert_eq!(pick_ammo.scored.id, 200);
        assert_eq!(pick_ammo.scored.kind, InteractCandidateKind::LootPickup);

        // When a perched weapon and perched ammo overlap at the exact same tray slot, the equippable
        // weapon wins `[E]` focus (ammo can still be vacuumed with Hold-[E]).
        let pick_weapon_over_ammo = pick_best_interact_target(
            eye,
            [150.0, 0.0, -20.0],
            &[open_chest, perched_ammo, perched_weapon],
            &cfg,
            None,
        )
        .expect("perched weapon wins exact overlap over ammo");
        assert_eq!(pick_weapon_over_ammo.scored.id, 201);

        // Even if a CLOSED chest sits directly beneath a perched tray item at the same X/Y, aiming
        // at the perched item's tray height selects the perched item cleanly.
        let closed_chest_below =
            InteractTargetCandidate::new(102, InteractCandidateKind::LootContainer, [150.0, 0.0, 0.0])
                .with_aim_height_offset(LOOT_CONTAINER_AIM_CENTER_Z_UU)
                .with_interact_radius(30.0)
                .with_container_open_state(LootContainerOpenState::Closed);
        let pick_tray = pick_best_interact_target(
            eye,
            [150.0, 0.0, -20.0],
            &[closed_chest_below, perched_ammo],
            &cfg,
            None,
        )
        .expect("perched item beats chest below when aimed at tray");
        assert_eq!(pick_tray.scored.id, 200);

        // 2. Dense 5-way cluster: ground weapon, ammo box, open chest, door, and NPC close together.
        let cluster = [
            open_chest,
            InteractTargetCandidate::new(301, InteractCandidateKind::LootPickup, [145.0, -45.0, 44.0])
                .with_equippable_gear(true),
            InteractTargetCandidate::new(302, InteractCandidateKind::LootPickup, [145.0, -15.0, 44.0]),
            InteractTargetCandidate::new(303, InteractCandidateKind::Door, [155.0, 22.0, 64.0]),
            InteractTargetCandidate::new(304, InteractCandidateKind::NpcTalk, [150.0, 58.0, 40.0])
                .with_aim_height_offset(24.0),
        ];

        // Aim directly at each actionable member of the cluster and confirm crisp disambiguation.
        let hit_weapon = pick_best_interact_target(eye, [145.0, -45.0, -20.0], &cluster, &cfg, None)
            .expect("ground weapon aimed");
        assert_eq!(hit_weapon.scored.id, 301);

        let hit_ammo = pick_best_interact_target(eye, [145.0, -15.0, -20.0], &cluster, &cfg, None)
            .expect("ammo box aimed");
        assert_eq!(hit_ammo.scored.id, 302);

        let hit_door = pick_best_interact_target(eye, [155.0, 22.0, 0.0], &cluster, &cfg, None)
            .expect("door aimed");
        assert_eq!(hit_door.scored.id, 303);

        let hit_npc = pick_best_interact_target(eye, [150.0, 58.0, 0.0], &cluster, &cfg, None)
            .expect("npc aimed");
        assert_eq!(hit_npc.scored.id, 304);

        // 3. Registry integration: once a container opens, `push_closed_containers_from_registry`
        //    omits it so perched loot inside its tray wins unambiguously.
        let mut reg = LootContainerRegistry::from_placements([LootContainerPlacement {
            object_path: "Synth.RedChest_0".into(),
            kind: LootContainerKind::RedWeaponChest,
            pos: [150.0, 0.0, 0.0],
            yaw_rad: 0.0,
        }]);
        let mut cache = InteractFocusCache::new().with_candidate_capacity(8);
        cache.begin_frame();
        cache.push_closed_containers_from_registry(&reg, 1000);
        assert_eq!(cache.candidates().len(), 1);
        let closed_hit = cache.resolve_focus(eye, [150.0, 0.0, -40.0], 0);
        assert!(matches!(closed_hit, InteractFocusUpdate::Changed(p) if p.scored.id == 1001));

        assert!(reg.open_container(1, 5, 77).is_some());
        cache.begin_frame();
        cache.push_closed_containers_from_registry(&reg, 1000);
        assert_eq!(cache.candidates().len(), 0, "opened chest must not be re-pushed");
        cache.push_candidate(perched_weapon);
        let open_hit = cache.resolve_focus(eye, [150.0, 0.0, -20.0], 0);
        assert!(matches!(open_hit, InteractFocusUpdate::Changed(p) if p.scored.id == 201));
    }

    #[test]
    fn nan_inf_ray_safety_and_order_independent_determinism() {
        let cfg = InteractArbiterConfig::default();
        let bad_cfg = InteractArbiterConfig {
            angle_weight: f32::NAN,
            distance_weight: -5.0,
            hysteresis_score_bonus: f32::INFINITY,
            hysteresis_range_grace_uu: f32::NEG_INFINITY,
            hysteresis_cone_grace_dot: f32::NAN,
            global_max_range_uu: 0.0,
        };

        let valid_a =
            InteractTargetCandidate::new(10, InteractCandidateKind::LootPickup, [140.0, -10.0, 0.0]);
        let valid_b =
            InteractTargetCandidate::new(20, InteractCandidateKind::LootPickup, [140.0, 10.0, 0.0]);
        let corrupt_pos =
            InteractTargetCandidate::new(1, InteractCandidateKind::ReviveAlly, [f32::NAN, 0.0, 0.0]);
        let corrupt_offset =
            InteractTargetCandidate::new(2, InteractCandidateKind::NpcTalk, [100.0, 0.0, 0.0])
                .with_aim_height_offset(f32::INFINITY);
        let corrupt_radius =
            InteractTargetCandidate::new(3, InteractCandidateKind::Door, [100.0, 0.0, 0.0])
                .with_interact_radius(-5.0);
        let corrupt_range =
            InteractTargetCandidate::new(4, InteractCandidateKind::SwitchOrLever, [100.0, 0.0, 0.0])
                .with_max_range(f32::NAN);
        let corrupt_cone =
            InteractTargetCandidate::new(5, InteractCandidateKind::VendingMachine, [100.0, 0.0, 0.0])
                .with_min_cone_dot(f32::NEG_INFINITY);

        // Non-finite or zero rays strictly return None without panicking.
        for (eye, fwd) in [
            ([f32::NAN, 0.0, 0.0], [1.0, 0.0, 0.0]),
            ([0.0, f32::INFINITY, 0.0], [1.0, 0.0, 0.0]),
            ([0.0, 0.0, 0.0], [f32::NAN, 0.0, 0.0]),
            ([0.0, 0.0, 0.0], [f32::NEG_INFINITY, 0.0, 0.0]),
            ([0.0, 0.0, 0.0], [0.0, 0.0, 0.0]),
            ([0.0, 0.0, 0.0], [1e-12, 0.0, 0.0]),
        ] {
            assert!(score_interact_candidate(eye, fwd, &valid_a, &cfg, None).is_none());
            assert!(pick_best_interact_target(eye, fwd, &[valid_a, valid_b], &cfg, None).is_none());
        }

        // Corrupt candidates and corrupt config are sanitized cleanly; tie-breaking on symmetric
        // candidates (id=10 vs id=20 at identical distance/angle) is strictly order-independent (id=10 wins).
        let fwd_order = [
            corrupt_pos,
            corrupt_offset,
            corrupt_radius,
            corrupt_range,
            corrupt_cone,
            valid_b,
            valid_a,
        ];
        let rev_order = [
            valid_a,
            valid_b,
            corrupt_cone,
            corrupt_range,
            corrupt_radius,
            corrupt_offset,
            corrupt_pos,
        ];
        let pick_fwd = pick_best_interact_target([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], &fwd_order, &bad_cfg, None)
            .expect("valid target wins despite corrupt siblings and bad config");
        let pick_rev = pick_best_interact_target([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], &rev_order, &bad_cfg, None)
            .expect("reversed slice picks identical winner");
        assert_eq!(pick_fwd.scored.id, 10);
        assert_eq!(pick_rev.scored.id, 10);
        assert_eq!(pick_fwd.scored.total_score, pick_rev.scored.total_score);
        assert!(pick_fwd.scored.total_score.is_finite());

        // HoldInteractTracker NaN/Inf/negative dt safety.
        let mut tracker = HoldInteractTracker::with_config(HoldInteractConfig {
            tap_max_sec: f32::NAN,
            hold_threshold_sec: -1.0,
            vacuum_radius_uu: f32::INFINITY,
        });
        assert_eq!(tracker.config(), HoldInteractConfig::default());
        for bad_dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -2.0, 0.0] {
            assert_eq!(
                tracker.update(bad_dt, true, HoldAimedTarget::Consumable { id: 1 }, false),
                HoldInteractOutcome::None
            );
            assert_eq!(tracker.held_sec(), 0.0);
        }

        // VacuumLootCandidates NaN/Inf safety & permutation determinism.
        let mut vac_a = VacuumLootCandidates::new();
        let mut vac_b = VacuumLootCandidates::new();
        let pools = VacuumPoolState {
            health: 50.0,
            max_health: 100.0,
            ..VacuumPoolState::default()
        };
        let vac_items = [
            VacuumLootItem::new(90, [f32::NAN, 0.0, 0.0], VacuumLootKind::Cash { amount: 10 }),
            VacuumLootItem::new(91, [50.0, 0.0, 0.0], VacuumLootKind::Health { amount: f32::NAN }),
            VacuumLootItem::new(30, [100.0, 0.0, 0.0], VacuumLootKind::Cash { amount: 5 }),
            VacuumLootItem::new(10, [100.0, 0.0, 0.0], VacuumLootKind::Cash { amount: 5 }),
            VacuumLootItem::new(20, [50.0, 0.0, 0.0], VacuumLootKind::Cash { amount: 5 }),
        ];
        let mut vac_items_rev = vac_items;
        vac_items_rev.reverse();

        assert!(vac_a.collect([f32::NAN, 0.0, 0.0], 380.0, &pools, &vac_items).is_empty());
        assert!(vac_a.collect([0.0, 0.0, 0.0], f32::NAN, &pools, &vac_items).is_empty());
        assert!(vac_a.collect([0.0, 0.0, 0.0], -10.0, &pools, &vac_items).is_empty());

        let ids_a = vac_a.collect([0.0, 0.0, 0.0], 380.0, &pools, &vac_items).to_vec();
        let ids_b = vac_b.collect([0.0, 0.0, 0.0], 380.0, &pools, &vac_items_rev).to_vec();
        assert_eq!(ids_a, vec![20, 10, 30]);
        assert_eq!(ids_a, ids_b, "vacuum order must be deterministic across slice permutations");

        // NaN health pool rejects health vials conservatively while still collecting cash.
        let nan_health_pools = VacuumPoolState {
            health: f32::NAN,
            max_health: 100.0,
            ..VacuumPoolState::default()
        };
        let health_and_cash = [
            VacuumLootItem::new(1, [40.0, 0.0, 0.0], VacuumLootKind::Health { amount: 25.0 }),
            VacuumLootItem::new(2, [40.0, 0.0, 0.0], VacuumLootKind::Cash { amount: 10 }),
        ];
        assert_eq!(
            vac_a.collect_default_radius([0.0, 0.0, 0.0], &nan_health_pools, &health_and_cash),
            &[2]
        );
    }

    #[test]
    fn zero_allocation_focus_cache_avoids_prompt_rebuild_churn_during_idle_look_around() {
        let mut cache = InteractFocusCache::new().with_candidate_capacity(16);
        let eye = [0.0, 0.0, 64.0];
        let target_a =
            InteractTargetCandidate::new(42, InteractCandidateKind::LootPickup, [120.0, 0.0, 64.0])
                .with_equippable_gear(true);
        let target_b =
            InteractTargetCandidate::new(77, InteractCandidateKind::NpcTalk, [120.0, 95.0, 64.0]);

        // Cold idle frames looking at empty air emit IdleNone with zero prompt rebuilds.
        for _ in 0..100 {
            cache.begin_frame();
            cache.push_candidate(target_a);
            cache.push_candidate(target_b);
            let upd = cache.resolve_focus_with_prompt(
                eye,
                [-1.0, 0.0, 0.0],
                0,
                |_pick, primary, _sec, _subj| primary.push_str("[E] Should Not Run"),
            );
            assert_eq!(upd, InteractFocusUpdate::IdleNone);
        }
        assert_eq!(cache.prompt_rebuilds(), 0);
        assert_eq!(cache.cached_primary_prompt(), "");

        // First frame aiming at target A builds the prompt once.
        cache.begin_frame();
        cache.push_candidate(target_a);
        cache.push_candidate(target_b);
        let first = cache.resolve_focus_with_prompt(eye, [1.0, 0.0, 0.0], 1, |_pick, primary, sec, subj| {
            primary.push_str("[E] Pick Up");
            sec.push_str("[Hold E] Equip");
            subj.push_str("Synthetic Pistol");
        });
        assert!(matches!(first, InteractFocusUpdate::Changed(p) if p.scored.id == 42));
        assert_eq!(cache.prompt_rebuilds(), 1);
        assert_eq!(cache.cached_primary_prompt(), "[E] Pick Up");
        assert_eq!(cache.cached_secondary_prompt(), Some("[Hold E] Equip"));
        assert_eq!(cache.cached_subject_label(), Some("Synthetic Pistol"));
        assert_eq!(cache.cached_hud_frame_hint(), "pickup");

        let cap_candidates = cache.candidates_buf.capacity();
        let cap_primary = cache.cached_primary_prompt.capacity();
        let cap_secondary = cache.cached_secondary_prompt.capacity();

        // 500 idle look-around frames with small aim sway staying on target A: ZERO rebuilds, ZERO buffer growth!
        for i in 0..500 {
            let sway = ((i % 11) as f32 - 5.0) * 0.005;
            cache.begin_frame();
            cache.push_candidate(target_a);
            cache.push_candidate(target_b);
            let upd = cache.resolve_focus_with_prompt(
                eye,
                [1.0, sway, 0.0],
                1,
                |_pick, _p, _s, _sub| panic!("prompt closure must not run on Unchanged frame"),
            );
            assert!(matches!(upd, InteractFocusUpdate::Unchanged(p) if p.scored.id == 42));
        }
        assert_eq!(cache.prompt_rebuilds(), 1);
        assert_eq!(cache.candidates_buf.capacity(), cap_candidates);
        assert_eq!(cache.cached_primary_prompt.capacity(), cap_primary);
        assert_eq!(cache.cached_secondary_prompt.capacity(), cap_secondary);

        // Bumping prompt_revision (e.g. backpack became full) triggers a single clean rebuild.
        cache.begin_frame();
        cache.push_candidate(target_a);
        let rev_upd = cache.resolve_focus_with_prompt(eye, [1.0, 0.0, 0.0], 2, |_pick, primary, sec, subj| {
            primary.push_str("[E] Backpack Full");
            sec.push_str("[Hold E] Swap Equip");
            subj.push_str("Synthetic Pistol");
        });
        assert!(matches!(rev_upd, InteractFocusUpdate::Changed(p) if p.scored.id == 42));
        assert_eq!(cache.prompt_rebuilds(), 2);
        assert_eq!(cache.cached_primary_prompt(), "[E] Backpack Full");

        // Looking away emits Cleared once, then IdleNone without further rebuilds.
        cache.begin_frame();
        cache.push_candidate(target_a);
        let cleared = cache.resolve_focus(eye, [-1.0, 0.0, 0.0], 2);
        assert_eq!(cleared, InteractFocusUpdate::Cleared { previous_id: 42 });
        assert_eq!(cache.active_id(), None);
        assert_eq!(cache.cached_primary_prompt(), "");
        assert_eq!(cache.cached_secondary_prompt(), None);
        assert_eq!(cache.resolve_focus(eye, [-1.0, 0.0, 0.0], 2), InteractFocusUpdate::IdleNone);

        // InteractPromptArbiter::select_target_copy preserves hysteresis zero-alloc.
        let mut arbiter = InteractPromptArbiter::new();
        let a_pick = arbiter
            .select_target_copy(eye, [1.0, 0.0, 0.0], &[target_a, target_b])
            .expect("arbiter picks target A");
        assert_eq!(a_pick.scored.id, 42);
        assert_eq!(arbiter.active_id(), Some(42));
        assert_eq!(arbiter.active_kind(), Some(InteractCandidateKind::LootPickup));
    }
}
