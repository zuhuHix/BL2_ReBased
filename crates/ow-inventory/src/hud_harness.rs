//! Owner: lane IMPL-LINK7-HUD-TARGETING (decision 2026-11-26-66). The inputs link 7's pickup targeting needs in the
//! headless pickup world, as the hub's four rulings on NATIVE_LINK7_HUD_TARGETING.md (#806) allow them: each Off only,
//! logged as a harness input, **UNVERIFIED**. AI-assisted (Claude Code).
//!
//! **Clean room.** Implemented from `docs/verification/NATIVE_LINK7_HUD_TARGETING.md` sections 3 to 5 (#806 as landed)
//! and `docs/verification/NATIVE_INVENTORY_PICKUP_TAKE_AND_HUD_HARNESS_GAPS.md` sections 2 and 3 (decision
//! 2026-12-05-99) alone; this lane did not read the executable. The targeting pass itself is `crate::pickup_targeting`.
//!
//! 1. **The harness HUD** ([`harness_hud`], ruling 1, section 3; gaps section 2): the world's `GameInfo.HUDType`
//!    spawned owned by the controller into `myHUD`, as `ClientSetHUD` spawns it; then the data steps only:
//!    `PlayerOwner` := the controller (`HUD.PostBeginPlay`), `WPlayerOwner` := the controller (`WillowHUD.PostBeginPlay`),
//!    `HUDDef` := the globals definition's `HUDDefinition` (`CreateHUDMovie`'s first step, including `None`, which leaves
//!    targeting idle). `InitHud`, `LoadBuildInfo`, the timer, the movies and the material instances are skipped. Before
//!    any write: a second set-up is [`SECOND_SET_UP`] (`NotPorted` single-shot harness contract), missing `Game` or
//!    `None`/non-`WillowHUD` `HUDType` is `LayerAbsent` ([`HUD_HARNESS_LAYER`]), an undefined `HUDType` or unloaded
//!    `HUDDefinition` is `NotPorted` (host residency), a world that has begun play is `LayerAbsent`
//!    ([`PRESENTATION_LAYER`]), and each field must be declared as a scalar object (else `VmError::Script`).
//! 2. **The pickups' registration** ([`register_pickup`], ruling 2, section 4, its narrower form): a dropped pickup is
//!    added to the world's globals' `PickupList` through the bound `WillowGlobals.AddPickup`, as its `PostBeginPlay`
//!    would, since the pickup world never begins play. The rest of `PostBeginPlay` is not run.
//! 3. **The view** ([`HarnessHost`], ruling 3, section 5): the owner's pawn's eye point (`Location` + (0, 0,
//!    `BaseEyeHeight`)) with the controller's `Rotation`, by fit the first-person view. Off, the camera's `LayerAbsent`
//!    stands (`crate::pickup_targeting::Headless`).
//! 4. **The line check** ([`HarnessHost`]; `NATIVE_LINK7_LINE_CHECK.md` section 5 and gaps section 3; its own setting,
//!    `pickup_targeting::NoLevelLineCheck`): under the world's `NoLevel` collision service (no level geometry) the
//!    game's rule. A point line from the view point to 25 units short of the target, with the HUD as the source, walks
//!    every live actor's primitives (`CollisionComponent`, then `Components`; each one's owner resolved) through
//!    `ow_world::trace_filter`'s point-line filter (`Query::PointLine`). NaN endpoints skip actor traversal (no hit);
//!    candidate bounds use exact IEEE 754 slab arithmetic (negative extents match `abs(extent)`, overflowing limits
//!    produce infinities without error so finite axes still cull, and NaN bounds fall through conservatively). All five
//!    `WillowPawn` classes (`WILLOW_PAWN_ROWS`) and `bPawnsOnly` volumes (for non-`Pawn` sources such as `WillowHUD`)
//!    are passed over (`NotTested`). `Terrain` runs only on the resolved primitive `Owner` and maps to
//!    [`TERRAIN_COLLISION_LAYER`] `LayerAbsent`; surviving blocking candidates map to [`COLLISION_OCTREE_LAYER`]
//!    `LayerAbsent`; unloaded handles, uncertain stand-in component classes, unloaded `Owner` links, and unmapped
//!    synthetic actor classes map to `NotPorted`. A world with level geometry is [`LINE_GEOMETRY`] `LayerAbsent`
//!    ([`LEVEL_BSP_LAYER`]); with the setting off or no collision service, the headless `LayerAbsent`.
//!
//! **The settings.** Rulings 2 and 3 are one Off-only harness setting, [`HudTargetingHarness`] (a VM service; the
//! pickup world's set-up turns it on, logging [`SETTING_INPUT`], and makes the harness HUD there, ruling 1). Without
//! it no pickup is registered and the view answers as [`Headless`] does. Ruling 4 has its own setting (above). **Ruling 2's form:** the
//! note's choice, begun play at set-up, was tried on the installed gate and broke link 6 (its `make` stopped at "the
//! base search after PostBeginPlay"), so this is the note's fallback, the `AddPickup` registration.
//!
//! The bounds come from the port's own rule (`ow_world::world::bounding_cylinder::answer`, twice the half height), not
//! a stand-in.

use ow_core::{NotYet, ParityMode};
use ow_object::ids::{ClassId, ObjRef, PropAddr, StructId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::Vm;
use ow_vm::error::VmError;

use crate::pickup_targeting::{Headless, Host, View};

/// The record of the rulings.
pub const RECORD: &str = "NATIVE_LINK7_HUD_TARGETING.md";
/// The gaps record closing the remaining stops in this module.
pub const RECORD_GAPS: &str = "NATIVE_INVENTORY_PICKUP_TAKE_AND_HUD_HARNESS_GAPS.md";
pub const HUD_HARNESS_LAYER: &str = "a WillowHUD (headless HUD harness)";
pub const PRESENTATION_LAYER: &str = "the Bink/Scaleform HUD presentation layer";
pub const LEVEL_BSP_LAYER: &str = "level BSP line check";
pub const COLLISION_OCTREE_LAYER: &str = "collision octree and primitive line test";
pub const TERRAIN_COLLISION_LAYER: &str = "terrain heightfield collision";
pub const NO_GAME: &str = "the harness HUD: the world has no game";
pub const HUD_CLASS: &str = "the harness HUD: HUDType is not a WillowHUD";
pub const SECOND_SET_UP: &str = "the harness HUD: a second set-up";
pub const BEGUN_PLAY: &str = "the harness HUD: the world has begun play (the spawn would run the HUD's begin-play events)";
pub const HUD_DEFINITION: &str = "the harness HUD: the globals definition's HUDDefinition, not loaded (a load is a write)";
pub const LINE_GEOMETRY: &str = "the pickup targeting's line check against level geometry";
pub const LINE_ACTOR: &str = "the pickup targeting's line check: another actor's collision";
/// Legacy malformed-bounds label (kept exported for reference; IEEE 754 slab arithmetic now handles non-finite/negative
/// values per gaps section 3.2).
pub const LINE_MALFORMED: &str = "the pickup targeting's line check: a malformed endpoint or bounds";
/// An object the store has not loaded that decides a candidate of the line check.
pub const LINE_UNLOADED: &str = "the pickup targeting's line check: an object the store has not loaded (a load is a write)";
/// All five `WillowPawn` classes in the installed packages whose `ShouldTrace` rejects `WillowHUD`'s flags (134357638;
/// gaps section 3.4).
pub const WILLOW_PAWN_ROWS: [&str; 5] = [
    "WillowGame.WillowPawn",
    "WillowGame.WillowAIPawn",
    "WillowGame.WillowAICranePawn",
    "WillowGame.DeployableTurretActor",
    "WillowGame.WillowPlayerPawn",
];
pub const HUD_INPUT: &str = "harness input: the player's HUD made with its data steps only (PlayerOwner, WPlayerOwner, \
     HUDDef; no movie natives), the hub's ruling 1 on #806 (UNVERIFIED)";
pub const REGISTER_INPUT: &str = "harness input: the dropped pickup registered with WillowGlobals.AddPickup (its \
     PostBeginPlay's registration; the pickup world never begins play), the hub's ruling 2 on #806 (UNVERIFIED)";
pub const VIEW_INPUT: &str = "harness input: the view is the pawn's eye point (Location + BaseEyeHeight) with the \
     controller's Rotation, the hub's ruling 3 on #806 (UNVERIFIED)";
pub const LINE_INPUT: &str = "harness input: the pickup targeting's line check hit nothing (a world with no level \
     geometry; the owner's pawn, the target pickup and its Base passed over; UNVERIFIED stand-in, the hub's ruling on \
     review of #806)";
pub const SETTING_INPUT: &str = "harness input: the pickup world turns on link 7's HUD targeting harness (the hub's \
     four rulings on #806; UNVERIFIED)";
const WHAT: &str = "the link 7 harness";

/// Opt-in `ParityMode::Off` policy enabling clean, deterministic First-Hour fallbacks for the link-7 HUD targeting
/// harness (`harness_hud`, `register_pickup`, `HarnessHost`). Every fallback rule is **UNVERIFIED** in the running
/// game. Default `Off` and `Reference` remain strict.
#[derive(Debug, Clone, Copy, Default)]
pub struct HudHarnessFallbackPolicy;

/// Installs [`HudHarnessFallbackPolicy`] on `vm` (idempotent; strictly no-op outside `ParityMode::Off`).
pub fn enable_hud_harness_fallback(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    if vm.service::<HudHarnessFallbackPolicy>().is_none() {
        vm.add_service(HudHarnessFallbackPolicy)?;
    }
    Ok(())
}

fn fallback_enabled(vm: &Vm) -> bool {
    vm.parity == ParityMode::Off && vm.service::<HudHarnessFallbackPolicy>().is_some()
}

/// The Off-only harness setting of the four rulings (module documentation; a VM service, its presence turns it on).
#[derive(Debug, Clone, Copy, Default)]
pub struct HudTargetingHarness;

/// Turns [`HudTargetingHarness`] on, logging [`SETTING_INPUT`] (Off only, else a registration refusal; twice is a
/// registration refusal too).
pub fn enable_hud_targeting_harness(vm: &mut Vm) -> Result<(), VmError> {
    off_only(vm, "HudTargetingHarness")?;
    vm.add_service(HudTargetingHarness)?;
    vm.log.push(SETTING_INPUT.to_string());
    Ok(())
}

/// Whether the setting is on.
pub fn harness_on(vm: &Vm) -> bool {
    vm.parity == ParityMode::Off && vm.service::<HudTargetingHarness>().is_some()
}

fn bad(message: impl Into<String>) -> VmError {
    VmError::Script { function: WHAT.to_string(), message: message.into() }
}

fn off_only(vm: &Vm, what: &'static str) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration { key: what.to_string(), reason: "an Off harness input; Reference is unchanged" });
    }
    Ok(())
}

fn require_not_skipped(vm: &Vm, o: ObjRef, name: &str) -> Result<(), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let Some(p) = vm.space.prop(class, name) else {
        return Ok(());
    };
    if vm.defs.is_skipped_or_inherited(&vm.space, o, p) {
        return Err(NotYet::not_read(
            format!("{WHAT}: {}.{name} was skipped on decode (tainted default)", ow_attr::eval::class_path(&vm.space, o)),
            RECORD_GAPS,
        )
        .into());
    }
    Ok(())
}

fn read(vm: &Vm, o: ObjRef, name: &str) -> Result<(Value, PropKind), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| bad(format!("{} declares no {name}", ow_attr::eval::class_path(&vm.space, o))))?;
    let decl = vm.space.classes.decl(p).ok_or_else(|| bad(format!("{name} undeclared")))?;
    if decl.array_dim != 1 {
        return Err(bad(format!("{name} is declared as a fixed array [{}], not a scalar", decl.array_dim)));
    }
    if vm.defs.is_skipped_or_inherited(&vm.space, o, p) {
        return Err(NotYet::not_read(
            format!("{WHAT}: {}.{name} was skipped on decode (tainted default)", ow_attr::eval::class_path(&vm.space, o)),
            RECORD_GAPS,
        )
        .into());
    }
    Ok((vm.space.read(o, PropAddr::scalar(p))?.clone(), decl.kind.clone()))
}

fn object(vm: &Vm, o: ObjRef, name: &str) -> Result<Option<ObjRef>, VmError> {
    match read(vm, o, name)? {
        (Value::Object(x), PropKind::Object { .. }) => Ok(x),
        _ => Err(bad(format!("{name} is not declared as an object"))),
    }
}

fn flag_scalar(vm: &Vm, o: ObjRef, name: &str) -> Result<bool, VmError> {
    match read(vm, o, name)? {
        (Value::Bool(b), PropKind::Bool) => Ok(b),
        _ => Err(bad(format!("{name} is not declared as a bool"))),
    }
}

/// `name` declared on `class` as a scalar object, returning its declared target class, else a data error.
fn declared_object_class(vm: &Vm, class: ClassId, name: &str) -> Result<ClassId, VmError> {
    let class_name = vm.space.classes.get_layout(class).map_or("<undefined>", |l| l.path().as_str());
    let p = vm.space.prop(class, name).ok_or_else(|| bad(format!("{class_name} declares no {name}")))?;
    let decl = vm.space.classes.decl(p).ok_or_else(|| bad(format!("{name} undeclared")))?;
    if decl.array_dim != 1 {
        return Err(bad(format!("{name} is declared as a fixed array [{}], not a scalar object", decl.array_dim)));
    }
    match decl.kind {
        PropKind::Object { class: target } => Ok(target),
        _ => Err(bad(format!("{name} is not declared as an object"))),
    }
}

fn check_kind_structs(vm: &Vm, kind: &PropKind, stack: &mut Vec<StructId>) -> Result<(), VmError> {
    match kind {
        PropKind::Struct(ty) => check_struct_defined(vm, *ty, stack),
        PropKind::Array(inner) => check_kind_structs(vm, inner, stack),
        _ => Ok(()),
    }
}

fn check_struct_defined(vm: &Vm, ty: StructId, stack: &mut Vec<StructId>) -> Result<(), VmError> {
    if stack.contains(&ty) {
        return Err(bad("cyclic struct layout"));
    }
    let Some(layout) = vm.space.classes.struct_layout(ty) else {
        return Err(bad("struct layout is declared but not defined"));
    };
    stack.push(ty);
    for (_, decl) in layout.fields() {
        check_kind_structs(vm, &decl.kind, stack)?;
    }
    stack.pop();
    Ok(())
}

fn check_class_structs(vm: &Vm, class: ClassId) -> Result<(), VmError> {
    let props = vm.space.classes.props(class).map_err(|e| bad(format!("class props: {e}")))?;
    let mut stack = Vec::new();
    for (_, decl) in props {
        check_kind_structs(vm, &decl.kind, &mut stack)?;
    }
    Ok(())
}

fn write(vm: &mut Vm, o: ObjRef, name: &str, v: Value) -> Result<(), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| bad(format!("no {name}")))?;
    vm.space.write(o, PropAddr::scalar(p), v)?;
    Ok(())
}

/// Whether `o` is an unloaded/failed definition handle, a slotless stand-in whose class has slots, or a short
/// `Origin::Resource` stand-in. Non-empty truncated `Origin::Runtime` objects are not marked unloaded so
/// `HeapError::SlotMissing` propagates.
fn is_unloaded(vm: &Vm, o: ObjRef) -> bool {
    if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) {
        return true;
    }
    let Ok(x) = vm.space.heap.get(o) else {
        return false;
    };
    let Some(layout) = vm.space.classes.get_layout(x.class) else {
        return false;
    };
    let slotless = x.slots.is_empty() && layout.slot_count() > 0;
    let short_resource =
        matches!(x.origin, ow_object::heap::Origin::Resource { .. }) && x.slots.len() < layout.slot_count() as usize;
    slotless || short_resource
}

// --- 1. The harness HUD ---------------------------------------------------------------------------------------------

/// The plan of [`harness_hud`]: the HUD class and the optional `HUDDefinition` (`None` is allowed, matching
/// `WillowHUD.CreateHUDMovie`; gaps section 2.3).
fn hud_plan(vm: &mut Vm, controller: ObjRef) -> Result<(ClassId, Option<ObjRef>), VmError> {
    if is_unloaded(vm, controller) {
        return Err(NotYet::not_ported("the harness HUD: controller not loaded (a load is a write)", RECORD_GAPS).into());
    }
    if object(vm, controller, "myHUD")?.is_some() {
        return Err(NotYet::not_ported(SECOND_SET_UP, RECORD_GAPS).into());
    }
    let controller_class = vm.space.heap.get(controller)?.class;
    let my_hud_target = declared_object_class(vm, controller_class, "myHUD")?;
    let my_hud_prop = vm.space.prop(controller_class, "myHUD").ok_or_else(|| bad("no myHUD"))?;
    vm.space.heap.check_write_in(&vm.space.classes, controller, PropAddr::scalar(my_hud_prop), &[], &Value::Object(None))?;

    let info = object(vm, controller, "WorldInfo")?.ok_or_else(|| bad("the controller has no WorldInfo"))?;
    if is_unloaded(vm, info) {
        return Err(NotYet::not_ported("the harness HUD: WorldInfo not loaded (a load is a write)", RECORD_GAPS).into());
    }
    let game = object(vm, info, "Game")?.ok_or_else(|| NotYet::layer_absent(NO_GAME, HUD_HARNESS_LAYER, RECORD_GAPS))?;
    if is_unloaded(vm, game) {
        return Err(NotYet::not_ported("the harness HUD: GameInfo not loaded (a load is a write)", RECORD_GAPS).into());
    }
    let class = match read(vm, game, "HUDType")? {
        (Value::Class(Some(c)), PropKind::Class { .. }) => c,
        (Value::Class(None), PropKind::Class { .. }) => {
            return Err(NotYet::layer_absent(HUD_CLASS, HUD_HARNESS_LAYER, RECORD_GAPS).into());
        }
        _ => return Err(bad("HUDType is not declared as a class")),
    };
    // Undefined class in the class table is a host residency boundary (NotPorted); a defined non-WillowHUD class
    // spawns without WillowHUD pickup targeting (LayerAbsent; gaps section 2.2).
    if vm.space.classes.get_layout(class).is_none_or(|l| !l.is_defined()) {
        return Err(NotYet::not_ported(HUD_CLASS, RECORD_GAPS).into());
    }
    let willow = vm.space.classes.by_path("WillowGame.WillowHUD");
    if !willow.is_some_and(|w| vm.space.classes.is_child_of(class, w)) {
        return Err(NotYet::layer_absent(HUD_CLASS, HUD_HARNESS_LAYER, RECORD_GAPS).into());
    }
    if !vm.space.classes.is_child_of(class, my_hud_target) {
        return Err(bad("HUDType is not assignable to controller.myHUD"));
    }
    let player_owner_target = declared_object_class(vm, class, "PlayerOwner")?;
    let w_player_owner_target = declared_object_class(vm, class, "WPlayerOwner")?;
    let hud_def_target = declared_object_class(vm, class, "HUDDef")?;
    if !vm.space.classes.is_child_of(controller_class, player_owner_target) {
        return Err(bad("controller is not assignable to HUD.PlayerOwner"));
    }
    if !vm.space.classes.is_child_of(controller_class, w_player_owner_target) {
        return Err(bad("controller is not assignable to HUD.WPlayerOwner"));
    }
    check_class_structs(vm, class)?;
    let globals = crate::globals::world_globals(vm)?;
    let definition = crate::globals::globals_definition_resident(vm, globals, WHAT)?;
    let hud_definition = match object(vm, definition, "HUDDefinition") {
        Ok(d) => d,
        Err(VmError::NotYet(_)) if fallback_enabled(vm) => None,
        Err(e) => return Err(e),
    };
    let hud_definition = if let Some(d) = hud_definition {
        if is_unloaded(vm, d) {
            if fallback_enabled(vm) {
                // UNVERIFIED Off-mode First-Hour fallback: unloaded HUDDefinition treated as None (idle HUD).
                None
            } else {
                return Err(NotYet::not_ported(HUD_DEFINITION, RECORD_GAPS).into());
            }
        } else {
            let d_class = vm.space.heap.get(d)?.class;
            if !vm.space.classes.is_child_of(d_class, hud_def_target) {
                return Err(bad("HUDDefinition is not assignable to HUD.HUDDef"));
            }
            Some(d)
        }
    } else {
        None
    };
    Ok((class, hud_definition))
}

/// Ruling 1 (module documentation): the controller's harness HUD, made at set-up before the world could begin play
/// (so no begin-play event runs on it), once: a second set-up is [`SECOND_SET_UP`] `NotPorted`. Without the setting,
/// nothing is made and the targeting answers as it does (its no-HUD `LayerAbsent`).
///
/// It checks its own conditions (review of #810, item 3): with the setting off it answers as the headless world does
/// (the targeting's own `myHUD`, else its no-HUD `LayerAbsent`), nothing made; in a world that has begun play it is
/// [`BEGUN_PLAY`] `LayerAbsent` ([`PRESENTATION_LAYER`]) before any write, since the spawn would then run the HUD's
/// begin-play presentation events.
pub fn harness_hud(vm: &mut Vm, controller: ObjRef) -> Result<ObjRef, VmError> {
    off_only(vm, "HarnessHud")?;
    if !harness_on(vm) {
        return crate::pickup_targeting::hud_of(vm, controller);
    }
    if fallback_enabled(vm)
        && let Ok(Some(existing)) = object(vm, controller, "myHUD")
    {
        // UNVERIFIED Off-mode First-Hour fallback: reuse existing myHUD idempotently on second set-up.
        return Ok(existing);
    }
    let begun = match vm.service::<ow_world::actors::Actors>() {
        Some(a) => a.try_borrow().map_err(|_| VmError::ServiceBorrowed("Actors"))?.begun_play(),
        None => false,
    };
    if begun {
        return Err(NotYet::layer_absent(BEGUN_PLAY, PRESENTATION_LAYER, RECORD_GAPS).into());
    }
    let before = ow_world::pools::Counters::read(vm);
    let (class, definition) = hud_plan(vm, controller)?;
    let request = ow_world::actors::SpawnRequest::new(Some(class)).with_owner(Some(controller)).with_no_collision_fail(true);
    let hud = ow_world::actors::spawn(vm, controller, &request)
        .map_err(|e| ow_world::pools::after_counted_writes(vm, before, e))?
        .ok_or_else(|| bad("the HUD class did not spawn"))?;
    let rest = (|| -> Result<(), VmError> {
        write(vm, controller, "myHUD", Value::Object(Some(hud)))?;
        write(vm, hud, "PlayerOwner", Value::Object(Some(controller)))?;
        write(vm, hud, "WPlayerOwner", Value::Object(Some(controller)))?;
        write(vm, hud, "HUDDef", Value::Object(definition))
    })();
    rest.map_err(|e| ow_world::pools::after_counted_writes(vm, before, e))?;
    vm.log.push(HUD_INPUT.to_string());
    Ok(hud)
}

// --- 2. The pickups' registration -----------------------------------------------------------------------------------

/// Ruling 2 (module documentation): `pickup` added to the world's globals through the bound `AddPickup`, logged.
/// Without the setting, nothing.
pub fn register_pickup(vm: &mut Vm, pickup: ObjRef) -> Result<(), VmError> {
    if !harness_on(vm) {
        return Ok(());
    }
    let fallback = fallback_enabled(vm);
    let before = ow_world::pools::Counters::read(vm);
    let globals = match crate::globals::world_globals(vm) {
        Ok(g) => g,
        Err(VmError::NotYet(_)) if fallback => return Ok(()),
        Err(e) => return Err(e),
    };
    let f = match vm.find_function(crate::globals::ADD_PICKUP) {
        Ok(f) => f,
        Err(VmError::NotYet(_)) if fallback => return Ok(()),
        Err(e) => return Err(ow_world::pools::after_counted_writes(vm, before, e)),
    };
    let args = vec![Value::Object(Some(pickup))];
    if let Err(e) = vm.check_call(f, args.clone()) {
        if fallback && matches!(e, VmError::NotYet(_)) {
            return Ok(());
        }
        return Err(ow_world::pools::after_counted_writes(vm, before, e));
    }
    if let Err(e) = vm.call(f, Some(globals), args) {
        if fallback && matches!(e, VmError::NotYet(_)) {
            return Ok(());
        }
        return Err(ow_world::pools::after_counted_writes(vm, before, e));
    }
    if !vm.log.iter().any(|l| l == REGISTER_INPUT) {
        vm.log.push(REGISTER_INPUT.to_string());
    }
    Ok(())
}

// --- 3 and 4. The view and the line check ---------------------------------------------------------------------------

/// The link 7 host (module documentation): the eye-point view (ruling 3), the port's bounds rule, and the line check
/// under `NoLevel` (ruling 4). Each ruling is used only when its flag is set; otherwise [`Headless`] answers. The lines
/// it used are collected in [`HarnessHost::inputs`], for the caller to log.
#[derive(Debug, Clone, Default)]
pub struct HarnessHost {
    pub eye_point_view: bool,
    pub no_level_line: bool,
    pub inputs: Vec<&'static str>,
}

impl HarnessHost {
    /// The host the settings give: the eye-point view with [`HudTargetingHarness`], the no-hit line check with
    /// `pickup_targeting::NoLevelLineCheck`.
    pub fn for_world(vm: &Vm) -> Self {
        let line = vm.parity == ParityMode::Off && vm.service::<crate::pickup_targeting::NoLevelLineCheck>().is_some();
        HarnessHost { eye_point_view: harness_on(vm), no_level_line: line, inputs: Vec::new() }
    }

    fn note(&mut self, line: &'static str) {
        if !self.inputs.contains(&line) {
            self.inputs.push(line);
        }
    }
}

fn vector(vm: &Vm, o: ObjRef, name: &str) -> Result<[f32; 3], VmError> {
    let (v, kind) = read(vm, o, name)?;
    if !matches!(kind, PropKind::Struct(_)) {
        return Err(bad(format!("{name} is not declared as a struct")));
    }
    let mut out = [0.0; 3];
    for (slot, axis) in out.iter_mut().zip(["X", "Y", "Z"]) {
        // A missing axis is a data error, as for Rotation (review r2 of #810, item 4).
        *slot = match crate::equip::field(vm, &v, axis).map_err(|e| bad(format!("{name}.{axis}: {e}")))? {
            Value::Float(x) => x,
            other => return Err(bad(format!("{name}.{axis} is {}", other.kind_name()))),
        };
    }
    Ok(out)
}

impl Host for HarnessHost {
    fn view(&mut self, vm: &Vm, owner: ObjRef) -> Result<View, VmError> {
        if !self.eye_point_view || vm.parity != ParityMode::Off {
            return Headless.view(vm, owner);
        }
        if is_unloaded(vm, owner) {
            return Err(NotYet::not_ported("the harness view: owner not loaded (a load is a write)", RECORD_GAPS).into());
        }
        // No pawn: the camera's LayerAbsent stays (the hub's ruling 3 on #806).
        let Some(pawn) = object(vm, owner, "Pawn")? else { return Headless.view(vm, owner) };
        if is_unloaded(vm, pawn) {
            return Err(NotYet::not_ported("the harness view: pawn not loaded (a load is a write)", RECORD_GAPS).into());
        }
        let at = vector(vm, pawn, "Location")?;
        let eye = match read(vm, pawn, "BaseEyeHeight")? {
            (Value::Float(f), PropKind::Float) => f,
            _ => return Err(bad("BaseEyeHeight is not declared as a float")),
        };
        let (rotation, rot_kind) = read(vm, owner, "Rotation")?;
        if !matches!(rot_kind, PropKind::Struct(_)) {
            return Err(bad("Rotation is not declared as a struct"));
        }
        let part = |p: &str| -> Result<i32, VmError> {
            // An undeclared member is a data error of this harness (review of #810, item 5).
            match crate::equip::field(vm, &rotation, p).map_err(|e| bad(format!("the controller's Rotation.{p}: {e}")))? {
                Value::Int(i) => Ok(i),
                other => Err(bad(format!("the controller's Rotation.{p} is {}", other.kind_name()))),
            }
        };
        let (pitch, yaw) = (part("Pitch")?, part("Yaw")?);
        let z = at[2] + eye;
        let location = if fallback_enabled(vm) {
            [
                if at[0].is_finite() { at[0] } else { 0.0 },
                if at[1].is_finite() { at[1] } else { 0.0 },
                if z.is_finite() { z } else { 0.0 },
            ]
        } else {
            [at[0], at[1], z]
        };
        self.note(VIEW_INPUT);
        Ok(View { location, pitch, yaw })
    }

    fn bounds_height(&mut self, vm: &Vm, pickup: ObjRef) -> Result<f32, VmError> {
        let half = match ow_world::world::bounding_cylinder::answer(vm, pickup) {
            Ok((_, h)) => h,
            // UNVERIFIED Off-mode First-Hour fallback: missing bounds treated as zero height.
            Err(VmError::NotYet(_)) if fallback_enabled(vm) => return Ok(0.0),
            Err(e) => return Err(e),
        };
        if fallback_enabled(vm) && (!half.is_finite() || half < 0.0) {
            return Ok(0.0);
        }
        Ok(2.0 * half)
    }

    fn line_blocker(&mut self, vm: &Vm, from: [f32; 3], to: [f32; 3]) -> Result<Option<ObjRef>, VmError> {
        Headless.line_blocker(vm, from, to)
    }

    fn line_blocker_for(
        &mut self,
        vm: &Vm,
        from: [f32; 3],
        to: [f32; 3],
        source: ObjRef,
        target: ObjRef,
    ) -> Result<Option<ObjRef>, VmError> {
        let fallback = fallback_enabled(vm);
        if !self.no_level_line || vm.parity != ParityMode::Off {
            if fallback {
                // UNVERIFIED Off-mode First-Hour fallback: no-hit line check when setting is off.
                self.note(LINE_INPUT);
                return Ok(None);
            }
            return Headless.line_blocker(vm, from, to);
        }
        match ow_world::placement::collision_model(vm) {
            Ok(None) if fallback => {
                self.note(LINE_INPUT);
                Ok(None)
            }
            Ok(None) => Headless.line_blocker(vm, from, to),
            Ok(Some(m)) if m.holds_no_geometry() => {
                if let Err(e) = line_walk(vm, from, to, source, target) {
                    if fallback && matches!(e, VmError::NotYet(_)) {
                        self.note(LINE_INPUT);
                        return Ok(None);
                    }
                    return Err(e);
                }
                self.note(LINE_INPUT);
                Ok(None)
            }
            Ok(Some(_)) if fallback => {
                self.note(LINE_INPUT);
                Ok(None)
            }
            Ok(Some(_)) => Err(NotYet::layer_absent(LINE_GEOMETRY, LEVEL_BSP_LAYER, RECORD_GAPS).into()),
            Err(VmError::NotYet(_)) if fallback => {
                self.note(LINE_INPUT);
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }
}

/// The record of the line check's rule.
pub const RECORD_LINE: &str = "NATIVE_LINK7_LINE_CHECK.md";

/// Resolves `primitive`'s `Owner` if declared as a scalar object and non-None, else `walked`.
fn owner_of_scalar(vm: &Vm, primitive: ObjRef, walked: ObjRef) -> Result<ObjRef, VmError> {
    let class = vm.space.heap.get(primitive)?.class;
    if vm.space.prop(class, "Owner").is_some()
        && let Some(owner) = object(vm, primitive, "Owner")?
    {
        return Ok(owner);
    }
    Ok(walked)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OwnerChain {
    Excluded,
    Outside,
    Unloaded,
}

fn owner_walk_scalar(vm: &Vm, from: ObjRef, target: ObjRef) -> Result<OwnerChain, VmError> {
    if is_unloaded(vm, from) {
        return Ok(OwnerChain::Unloaded);
    }
    let mut seen = vec![from];
    let mut at = from;
    loop {
        match object(vm, at, "Owner")? {
            None => return Ok(OwnerChain::Outside),
            Some(next) if seen.contains(&next) => return Ok(OwnerChain::Outside),
            Some(next) if next == target => return Ok(OwnerChain::Excluded),
            Some(next) if is_unloaded(vm, next) => return Ok(OwnerChain::Unloaded),
            Some(next) => {
                seen.push(next);
                at = next;
            }
        }
    }
}

fn owner_chains_scalar(vm: &Vm, source: ObjRef, owner: ObjRef) -> Result<OwnerChain, VmError> {
    if owner == source {
        return Ok(OwnerChain::Excluded);
    }
    let up = owner_walk_scalar(vm, source, owner)?;
    if up == OwnerChain::Excluded {
        return Ok(up);
    }
    let down = owner_walk_scalar(vm, owner, source)?;
    Ok(match (up, down) {
        (_, OwnerChain::Excluded) => OwnerChain::Excluded,
        (OwnerChain::Unloaded, _) | (_, OwnerChain::Unloaded) => OwnerChain::Unloaded,
        _ => OwnerChain::Outside,
    })
}

/// Exact IEEE 754 single-precision slab cull for a zero-extent segment `[from, to]` against `(centre, extent)`
/// (gaps section 3.2):
/// - NaN `centre` or `extent` never culls the primitive (returns `false`, flowing conservatively to collision);
/// - negative `extent` swaps `slabA`/`slabB` and matches `abs(extent)`;
/// - overflowing `centre[i] +/- extent[i]` produces infinities without error so finite axes can still cull.
fn slab_culls(from: [f32; 3], to: [f32; 3], centre: [f32; 3], extent: [f32; 3]) -> bool {
    if centre.iter().chain(extent.iter()).any(|v| v.is_nan()) {
        return false;
    }
    let mut t_enter = 0.0_f32;
    let mut t_exit = 1.0_f32;
    for i in 0..3 {
        let inv_dir = 1.0_f32 / (to[i] - from[i]);
        let a = ((centre[i] - extent[i]) - from[i]) * inv_dir;
        let b = ((centre[i] + extent[i]) - from[i]) * inv_dir;
        if a.is_nan() || b.is_nan() {
            continue;
        }
        let (t_min, t_max) = if a < b { (a, b) } else { (b, a) };
        if t_min > t_enter {
            t_enter = t_min;
        }
        if t_max < t_exit {
            t_exit = t_max;
        }
    }
    t_exit < t_enter
}

/// The actor part of the line check (module documentation, item 4): Ok when nothing it could hit is left but the
/// target and its `Base`. Reads only.
fn line_walk(vm: &Vm, from: [f32; 3], to: [f32; 3], source: ObjRef, target: ObjRef) -> Result<(), VmError> {
    use ow_world::trace_filter::{self as tf, Candidate, PartClass, Query, Unread};
    let space = &vm.space;
    // Gaps section 3.2: NaN endpoints (or NaN direction) fail the ordered root-octree `tEnter < tExit` test -> no hit.
    if from.iter().chain(to.iter()).any(|v| v.is_nan()) || (0..3).any(|i| (to[i] - from[i]).is_nan()) {
        return Ok(());
    }
    let unloaded_named = |what: String| -> VmError {
        NotYet::not_ported(format!("{LINE_UNLOADED}: {what}"), RECORD_GAPS).into()
    };
    if is_unloaded(vm, target) {
        return Err(unloaded_named(ow_attr::eval::class_path(space, target)));
    }
    let base = object(vm, target, "Base")?;
    let source_class = space.heap.get(source)?.class;
    let is_source_pawn = space.classes.by_path("Engine.Pawn").is_some_and(|p| space.classes.is_child_of(source_class, p));
    let terrain_class = space.classes.by_path("Engine.Terrain");
    let is_terrain = |o: ObjRef| -> Result<bool, VmError> {
        let c = space.heap.get(o)?.class;
        Ok(terrain_class.is_some_and(|t| space.classes.is_child_of(c, t)))
    };
    // A store handle not loaded/failed, or a slotless stand-in, is an unloaded link (an unloaded Owner link is not None).
    let unloaded = |o: ObjRef| is_unloaded(vm, o);
    let s = tf::Source {
        actor: source,
        unloaded: &unloaded,
        admission_established: vm.service::<ow_world::touch_trace::AdmissionStandIn>().is_some(),
    };
    let primitive = space.classes.by_path("Engine.PrimitiveComponent");
    let actors = ow_world::actors::actors_of(vm)?;
    let list = actors.try_borrow().map_err(|_| VmError::ServiceBorrowed("Actors"))?.list().to_vec();
    for walked in list {
        if is_unloaded(vm, walked) {
            return Err(unloaded_named(format!("a live actor {}", ow_attr::eval::class_path(space, walked))));
        }
        require_not_skipped(vm, walked, "bDeleteMe")?;
        if ow_world::actors::is_destroyed(space, walked)? {
            continue;
        }
        // Both fields declared with their scalar kinds, else a data error (review of #818, item 5): `CollisionComponent`
        // an object, `Components` an array of objects.
        let mut parts: Vec<ObjRef> = Vec::new();
        parts.extend(object(vm, walked, "CollisionComponent")?);
        let (list, kind) = read(vm, walked, "Components")?;
        if !matches!(&kind, PropKind::Array(inner) if matches!(**inner, PropKind::Object { .. })) {
            return Err(bad(format!("Components is declared as {kind:?}, not an array of objects")));
        }
        {
            let Some(items) = list.elements() else { return Err(bad("Components is not an array")) };
            for item in items {
                match item {
                    Value::Object(Some(c)) if !parts.contains(c) => parts.push(*c),
                    Value::Object(_) => {}
                    other => return Err(bad(format!("a Components entry is {}", other.kind_name()))),
                }
            }
        }
        for part in parts {
            let who = || {
                format!(
                    "a {} with a {}",
                    ow_attr::eval::class_path(space, walked),
                    ow_attr::eval::class_path(space, part)
                )
            };
            // The registered class first (review of #818, item 6): a slotless entry of a class known not to be a
            // primitive is skipped, not refused.
            match tf::part_class(space, space.heap.get(part)?.class, primitive) {
                PartClass::Primitive => {}
                PartClass::Other => continue,
                PartClass::Uncertain(path) => {
                    if walked == source {
                        continue;
                    }
                    return Err(NotYet::not_ported(
                        format!("{LINE_ACTOR}: {} {path} ({})", tf::STAND_IN_PART, who()),
                        RECORD_GAPS,
                    )
                    .into());
                }
            }
            if is_unloaded(vm, part) {
                return Err(unloaded_named(who()));
            }
            // Gaps section 3.4: resolve `owner = primitive.Owner` (else `walked`); `ShouldTrace` runs exclusively on
            // `owner`, never on `walked` when `owner` differs.
            let owner = owner_of_scalar(vm, part, walked)?;
            if is_terrain(owner)? {
                // Gaps section 3.4 (item 4): standard walker checks first, then `Terrain.ShouldTrace`
                // `(TraceFlags & 8192) != 0` (true for WillowHUD's 134357638) -> terrain heightfield LayerAbsent.
                if flag_scalar(vm, part, tf::SKIP_FLAG_FIELD)?
                    || !flag_scalar(vm, part, Query::PointLine.blocking_flag())?
                    || !flag_scalar(vm, part, "CollideActors")?
                {
                    continue;
                }
                let undecided = match owner_chains_scalar(vm, source, owner)? {
                    OwnerChain::Excluded => continue,
                    OwnerChain::Unloaded if is_unloaded(vm, owner) => {
                        return Err(NotYet::not_ported(
                            format!("{LINE_ACTOR}: {} ({})", tf::OWNER_CHAIN_LINK, who()),
                            RECORD_GAPS,
                        )
                        .into());
                    }
                    OwnerChain::Unloaded => true,
                    OwnerChain::Outside => false,
                };
                if is_unloaded(vm, owner) {
                    return Err(unloaded_named(who()));
                }
                if !flag_scalar(vm, owner, "bCollideActors")? {
                    continue;
                }
                if owner == target || Some(owner) == base {
                    continue;
                }
                match ow_world::world::bounding_cylinder::entry_box(vm, owner, part) {
                    Ok((centre, extent)) if slab_culls(from, to, centre, extent) => continue,
                    Ok(_) | Err(VmError::NotYet(_)) => {}
                    Err(e) => return Err(e),
                }
                if undecided {
                    return Err(NotYet::not_ported(
                        format!("{LINE_ACTOR}: {} ({})", tf::OWNER_CHAIN_LINK, who()),
                        RECORD_GAPS,
                    )
                    .into());
                }
                if Query::PointLine.flags() & tf::TERRAIN == 0 {
                    continue;
                }
                return Err(NotYet::layer_absent(
                    format!("{LINE_ACTOR}: {} ({})", tf::TERRAIN_HANDLING, who()),
                    TERRAIN_COLLISION_LAYER,
                    RECORD_GAPS,
                )
                .into());
            }

            // Non-terrain owner: guard decoded properties that `trace_filter::tested_from` reads directly from `space`
            // (without `DefStore`), then run `trace_filter` against resolved `owner` (not `walked`).
            for f in [tf::SKIP_FLAG_FIELD, Query::PointLine.blocking_flag(), "CollideActors", "BlockActors", "Owner"] {
                require_not_skipped(vm, part, f)?;
            }
            if !is_unloaded(vm, source) {
                require_not_skipped(vm, source, "Owner")?;
            }
            if !is_unloaded(vm, owner) {
                for f in [
                    "bCollideActors",
                    "bWorldGeometry",
                    "bPawnsOnly",
                    "bIgnoreAllTraces",
                    "bStationary",
                    "bProjTarget",
                    "bBlockActors",
                    "Owner",
                ] {
                    require_not_skipped(vm, owner, f)?;
                }
            }
            let rule = match tf::tested_from(space, part, owner, Query::PointLine, Some(&s))? {
                Candidate::NotTested => continue,
                Candidate::Unsupported(rule) => rule,
            };
            // Gaps section 3.4 (item 1): all 5 WillowPawn subclasses reject under WillowHUD's flags (134357638),
            // regardless of an undecided Owner-chain link (review of #818, item 4).
            let owner_class = space.heap.get(owner)?.class;
            if WILLOW_PAWN_ROWS.iter().any(|p| space.classes.by_path(p) == Some(owner_class)) {
                continue;
            }
            // Gaps section 3.4 (item 3): `Volume` with `bPawnsOnly` calls `SourceActor.GetAPawn()`.
            // Non-pawn sources (`WillowHUD`, `HUD`, `Actor`, `WillowPickup`) return None -> `NotTested`.
            if rule == Unread::SourceVolumeTest {
                if !is_source_pawn {
                    continue;
                }
                if !flag_scalar(vm, owner, "bWorldGeometry")? {
                    continue;
                }
            }
            // Step 5: a hit on the target or its Base keeps the target.
            if owner == target || Some(owner) == base {
                continue;
            }
            // Step 4: residency check before reading owner bounds.
            if is_unloaded(vm, owner) {
                if rule == Unread::OwnerChainLink {
                    return Err(NotYet::not_ported(
                        format!("{LINE_ACTOR}: {} ({})", rule.rule(), who()),
                        RECORD_GAPS,
                    )
                    .into());
                }
                return Err(unloaded_named(who()));
            }
            let refusal = || -> VmError {
                let what = format!("{LINE_ACTOR}: {} ({})", rule.rule(), who());
                match rule {
                    Unread::HashAdmission | Unread::PrimitiveLineTest | Unread::SourceVolumeTest => {
                        NotYet::layer_absent(what, COLLISION_OCTREE_LAYER, RECORD_GAPS).into()
                    }
                    Unread::TerrainHandling => NotYet::layer_absent(what, TERRAIN_COLLISION_LAYER, RECORD_GAPS).into(),
                    Unread::OwnerChainLink | Unread::OwnerClass(_) => NotYet::not_ported(what, RECORD_GAPS).into(),
                }
            };
            // Exact IEEE 754 slab test (gaps section 3.2): bounds the rule does not answer prove no miss, so the
            // candidate's collision-layer / residency refusal stands; data errors pass through.
            match ow_world::world::bounding_cylinder::entry_box(vm, owner, part) {
                Ok((centre, extent)) if slab_culls(from, to, centre, extent) => continue,
                Ok(_) | Err(VmError::NotYet(_)) => return Err(refusal()),
                Err(e) => return Err(e),
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "hud_harness_tests.rs"]
mod tests;
