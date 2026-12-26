//! Owner: lane IMPL-BODYCOMP-RENDER-HOOKS (decision 2026-11-19-268, number pending). The three rendering hooks the
//! pawn's `PostInitBodyComposition` runs on each made component, in `ParityMode::Off`, as the body composition's
//! preflight (crate::world::body_composition). The note is NATIVE_BODYCOMP_RENDER_HOOKS.md, section 4. Every rule is
//! **UNVERIFIED** in the running game. AI-assisted (Claude Code).
//!
//! Each hook's preflight is read only and comes before any write. Hook 2 writes in the write phase once its plan
//! passes (lane IMPL-DEFERRED-REATTACH-OWNER); hook 3 writes only past its unidentified array check, which refuses.
//!
//! 1. **The gear-likeness step** ([`gear_likeness`]), before the custom-head step. The made component's class is asked
//!    whether it implements `WillowGame.IGearLikenessConsumer`, read only, in `implements`' own order: only interface
//!    entries already resolved answer, and an entry not resolved yet is [`GEAR_UNRESOLVED`] (`NotRead`): resolving it
//!    would load. Two answers are **UNVERIFIED stand-ins** for data the game's lists do not cover (review of #657,
//!    LOW 1): a class the code index does not hold (hand-declared) answers through its nearest indexed parent, or no
//!    when it has none; and a class chain whose bodies did not all decode (synthetic packages) answers by the
//!    structural fallback, as `implements` does. The interface not defined at set-up is [`GEAR_INTERFACE`].
//!    No: nothing. Yes: the refresh, not read and render-side, is [`GEAR_REFRESH`] (`LayerAbsent`).
//! 2. **The owner-no-see setting** ([`owner_no_see`], section 6 of the note, lane IMPL-BODYCOMP-HOOK2-PAWN-TEST): the
//!    gate in the game's order. Not a `PrimitiveComponent`: nothing. The pawn test (`Pawn.IsPlayerPawn`, by the pawn's
//!    first native class): `WillowPlayerPawn` passes; `Pawn`, `GearboxPawn`, `WillowPawn` and `WillowAIPawn` pass when
//!    `Controller` is set and its `bIsPlayer` is set; any other class is undecided ([`PAWN_TEST`]). The pawn's
//!    `Controller` None or not an `Engine.PlayerController`: nothing. The controller test
//!    (`PlayerController.UsingFirstPersonCamera`, by its first native class): `WillowPlayerController` passes when
//!    `bBehindView` and `bViewingThirdPersonMenu` are both clear; any other class is undecided ([`CAMERA_TEST`]). The
//!    cast is judged by the class the handle carries, so a lazy `Controller` is judged too; one the store has not loaded
//!    is undecided ([`NOT_LOADED`]) only where a test must read it (a `Pawn`-body pawn test, or a
//!    `WillowPlayerController`'s controller test). Then the template must be settled
//!    ([`NOT_SETTLED`]), and `SetOwnerNoSee(true)`'s planner runs on the slots the attach produces: a flag already true
//!    is nothing. **A decided failing test answers nothing, and an undecided one is raised (`NotRead`, the first in
//!    gate order) only when every other part passes and the setter would write.** Where everything passes, the setter's
//!    deferred reattach applies the owner rule to the attach's `Owner`, the pawn (NATIVE_ATTACH_MESH_TO_PICKUP.md
//!    section 2.1.1, lane IMPL-DEFERRED-REATTACH-OWNER): a static or tick-disabled pawn is `REATTACH_OWNER`; an
//!    ordinary one passes, and hook 2's plan (`bOwnerNoSee`, then `bNeedsReattach`) is applied in the body
//!    composition's write phase, after the custom head and before hook 3.
//!
//!    **The native** (lane FIX-IS-PLAYER-PAWN-AND-UNBOUND-KEYS, decision 2026-11-26-38): `Pawn.IsPlayerPawn()` itself
//!    ([`IS_PLAYER_PAWN`], [`is_player_pawn`]) answers by this same pawn test, bound in Off only and keep-existing:
//!    a pass is true, a decided failure false. The rule body is one ([`PawnRule`]); the native names its own refusals
//!    under [`IS_PLAYER_PAWN_RECORD`] (review r1 of #776, item 5): a lazy `Controller` the test must read is
//!    [`PAWN_CONTROLLER_NOT_LOADED`], an unlisted class [`PAWN_UNLISTED`], a receiver the store has not loaded
//!    [`PAWN_NOT_LOADED`] (each `NotRead`). Nothing is written, loaded or interned. `ApplyBodyClassStartingValues` reaches it for `bAlwaysRelevant`.
//! 3. **The light environment** ([`light_environment`]): the pawn's `LightEnvironment` (declared as an object) None,
//!    or a made class that is not a `MeshComponent`: nothing. Then the template must be settled, and its
//!    `bAcceptsLights` (fitted) clear is nothing. Section 7.1 (lane IMPL-HOOK3-ARRAY-CHECK): a made
//!    `StaticMeshComponent` is [`STATIC_LIGHTMAP`] (`NotRead`, its `LODData` not decoded); any other mesh component goes
//!    to `SetLightEnvironment`'s planner with the pawn's `LightEnvironment`, on the slots the attach produces. The plan
//!    is applied in the body composition's write phase, after hook 2's. [`ARRAY_CHECK`] is no longer raised.

use std::rc::Rc;

use ow_core::{NotYet, ParityMode};
use ow_object::ids::{ClassId, ObjRef};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;

use crate::world::component_setters::{self, LightPlan, Slots};

/// The record every refusal here carries.
pub const RECORD: &str = "docs/verification/NATIVE_BODYCOMP_RENDER_HOOKS.md";
/// The record for the resolved/reclassified render-hook gaps.
pub const GAPS_RECORD: &str = "docs/verification/NATIVE_SKEL_BOUNDS_AND_RENDER_HOOKS_GAPS.md";
/// Hook 3 static-mesh lightmap layer (section 2.3 of `GAPS_RECORD`).
pub const STATIC_LIGHTMAP_LAYER: &str = "a static mesh component's LOD lightmap data";
/// The interface hook 1 asks about (by fit, WillowGame's only gear-likeness interface name).
pub const GEAR_LIKENESS: &str = "WillowGame.IGearLikenessConsumer";
pub const GEAR_INTERFACE: &str = "the gear-likeness interface not resolved at set-up";
pub const GEAR_UNRESOLVED: &str =
    "the gear-likeness step: an interface entry of the made component's class not resolved at set-up";
pub const GEAR_REFRESH: &str = "InitializeBodyComposition: the body's rendering hooks (the gear-likeness refresh)";
pub const RENDER_LAYER: &str = "a rendering layer";
pub const NOT_SETTLED: &str = "the rendering hooks on a template not loaded at set-up (its values are not settled)";
/// Hook 2's pawn test on a pawn of an unlisted first native class (followed by " on <class>").
pub const PAWN_TEST: &str = "the owner-no-see gate's pawn test (IsPlayerPawn)";
/// Hook 2's controller test on a controller whose first native class is not `WillowPlayerController` (followed by
/// "<class>)"; `PlayerController` for `Engine.PlayerController` and `GearboxFramework.GearboxPlayerController`).
pub const CAMERA_TEST: &str = "the owner-no-see gate's camera test (UsingFirstPersonCamera of ";
/// Hook 2 reaching a `Controller` that is a store handle not loaded yet.
pub const NOT_LOADED: &str = "the rendering hooks: an object the store has not loaded (a load is a write)";
/// `Pawn.IsPlayerPawn()`'s native key (module documentation, hook 2).
pub const IS_PLAYER_PAWN: &str = "Pawn.IsPlayerPawn()";
/// The native's own record and refusals (review r1 of #776, item 5): one rule body ([`pawn_rule`]), hook 2 and the
/// native each naming their own refusal.
pub const IS_PLAYER_PAWN_RECORD: &str = "docs/verification/NATIVE_BODYCOMP_RENDER_HOOKS.md (section 6, the native)";
/// `Pawn.IsPlayerPawn()` on a receiver the store has not loaded.
pub const PAWN_NOT_LOADED: &str = "Pawn.IsPlayerPawn on a pawn the store has not loaded (a load is a write)";
/// `Pawn.IsPlayerPawn()` needing a `Controller` the store has not loaded.
pub const PAWN_CONTROLLER_NOT_LOADED: &str =
    "Pawn.IsPlayerPawn: the pawn's Controller, which the store has not loaded (a load is a write)";
/// `Pawn.IsPlayerPawn()` on a pawn of an unlisted first native class (followed by " on <class>").
pub const PAWN_UNLISTED: &str = "Pawn.IsPlayerPawn: the class's own answer is not read";
pub const ARRAY_CHECK: &str = "the light-environment step's array check (not identified)";
/// Hook 3 on a made `StaticMeshComponent` (section 7.1 step 2): its first LOD's lightmap, in `LODData`, not decoded.
pub const STATIC_LIGHTMAP: &str = "the light-environment step on a static mesh component (its first LOD's lightmap)";
const STATIC_MESH: &str = "Engine.StaticMeshComponent";

const WHAT: &str = "InitializeBodyComposition";
pub(crate) const OWNER_NO_SEE: &str = "PrimitiveComponent.SetOwnerNoSee(bool)";
const PRIMITIVE: &str = "Engine.PrimitiveComponent";
const MESH: &str = "Engine.MeshComponent";
const ACTOR: &str = "Engine.Actor";
const PAWN: &str = "Engine.Pawn";
const LOCAL_PLAYER: &str = "Engine.LocalPlayer";
const PLAYER_CONTROLLER: &str = "Engine.PlayerController";
const WILLOW_PLAYER_PAWN: &str = "WillowGame.WillowPlayerPawn";
const WILLOW_PLAYER_CONTROLLER: &str = "WillowGame.WillowPlayerController";

fn script(message: String) -> VmError {
    VmError::Script { function: WHAT.to_string(), message }
}

fn is_a(vm: &Vm, class: ClassId, path: &str) -> bool {
    vm.space.classes.by_path(path).is_some_and(|p| vm.space.classes.is_child_of(class, p))
}

fn path_of(vm: &Vm, class: ClassId) -> String {
    vm.space.classes.get_layout(class).map_or_else(|| format!("{class:?}"), |l| l.path().as_str().to_string())
}

/// Refuses with `NotYet { NotRead }` when property `p` on `o` was skipped during package decode (directly or via
/// archetype/CDO inheritance).
fn checked_skip(vm: &Vm, o: ObjRef, class: ClassId, p: ow_object::ids::PropId, name: &str) -> Result<(), VmError> {
    if vm.defs.is_skipped_or_inherited(&vm.space, o, p) {
        return Err(
            NotYet::not_read(format!("{WHAT}: {}.{name} was skipped during decode", path_of(vm, class)), GAPS_RECORD)
                .into(),
        );
    }
    Ok(())
}

/// `name` on `o`, declared as an object reference, else `VmError::Script` naming it.
fn object_field(vm: &Vm, o: ObjRef, name: &str) -> Result<Option<ObjRef>, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| script(format!("{} has no {name}", path_of(vm, class))))?;
    match vm.space.classes.decl(p).map(|d| (&d.kind, d.array_dim)) {
        Some((PropKind::Object { .. }, 1)) => {}
        _ => return Err(script(format!("{}.{name} is not declared as an object reference", path_of(vm, class)))),
    }
    checked_skip(vm, o, class, p, name)?;
    match vm.space.read(o, ow_object::ids::PropAddr::scalar(p))? {
        Value::Object(r) => Ok(*r),
        other => Err(script(format!("{}.{name} holds {}, not an object", path_of(vm, class), other.kind_name()))),
    }
}

/// The template's values are settled: it is not a store handle still unloaded (a load is a write). `is_unloaded`
/// also covers a handle whose load failed (`DefStore::is_unloaded` matches the failed entry too), so no separate
/// failed check is needed (review r1 of #665, LOW 2). That case is not reached from the body composition, whose walk
/// refuses a failed template first (its `failed_template` refusal); it is tested directly (review of #657, LOW 2).
fn settled(vm: &Vm, template: ObjRef) -> Result<(), VmError> {
    if vm.defs.is_unloaded(&vm.space, template) {
        return Err(NotYet::not_read(NOT_SETTLED, RECORD).into());
    }
    Ok(())
}

const RENDER_HOOK_NOOP_KEY: &str = "RenderHookNoOpState";

/// Opt-in, read-only `ParityMode::Off` marker allowing `InitializeBodyComposition`'s pure rendering hooks
/// ([`GEAR_REFRESH`] and [`STATIC_LIGHTMAP`]) to no-op cleanly without writing or logging (**UNVERIFIED** in game).
///
/// Never installed automatically: `ParityMode::Reference` refuses registration, and unconfigured `ParityMode::Off`
/// keeps both `LayerAbsent` refusals unchanged.
#[derive(Debug, Clone, Copy, Default)]
pub struct RenderHookNoOpState;

/// Enables [`RenderHookNoOpState`] on `vm` (`ParityMode::Off` only; **UNVERIFIED** in game).
/// Refuses `ParityMode::Reference` and duplicate registration with [`VmError::Registration`].
pub fn enable_render_hook_noop_state(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: RENDER_HOOK_NOOP_KEY.to_string(),
            reason: "RenderHookNoOpState is an Off-only opt-in; Reference keeps render hook refusals unchanged",
        });
    }
    vm.add_service(RenderHookNoOpState)?;
    Ok(())
}

fn render_hook_noop_enabled(vm: &Vm) -> Result<bool, VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(false);
    }
    match vm.service::<RenderHookNoOpState>() {
        Some(svc) => {
            let _ = svc
                .try_borrow()
                .map_err(|_| VmError::ServiceBorrowed(RENDER_HOOK_NOOP_KEY))?;
            Ok(true)
        }
        None => Ok(false),
    }
}

/// Hook 1 (module documentation) for a made component of `class`.
pub fn gear_likeness(vm: &Vm, class: ClassId) -> Result<(), VmError> {
    let Some(iface) = vm.space.classes.by_path(GEAR_LIKENESS) else {
        return Err(NotYet::not_read(GEAR_INTERFACE, RECORD).into());
    };
    let code = vm.defs.code();
    let Some(ik) = code.key_of(iface) else {
        return Err(NotYet::not_read(GEAR_INTERFACE, RECORD).into());
    };
    // UNVERIFIED stand-in (module documentation): the nearest class of the chain the code index holds (a hand-declared
    // class has its package parent's tables), or no when there is none.
    let max_steps = vm.space.classes.len();
    let mut cursor = Some(class);
    let mut key = None;
    for _ in 0..max_steps {
        let Some(c) = cursor else { break };
        if let Some(k) = code.key_of(c) {
            key = Some(k);
            break;
        }
        cursor = vm.space.classes.get_layout(c).and_then(|l| l.super_class());
    }
    let Some(ck) = key else {
        return Ok(());
    };
    let decoded = code.class(ik).body_decoded() && code.super_chain(ck).all(|c| code.class(c).body_decoded());
    let implements = if decoded {
        match code.implements_resolved(ck, ik) {
            Some(answer) => answer,
            None => return Err(NotYet::not_read(GEAR_UNRESOLVED, RECORD).into()),
        }
    } else {
        // UNVERIFIED stand-in (module documentation): the structural fallback for bodies that did not decode.
        code.implements_structurally(ck, ik)
    };
    if implements {
        if render_hook_noop_enabled(vm)? {
            return Ok(());
        }
        return Err(NotYet::layer_absent(GEAR_REFRESH, RENDER_LAYER, RECORD).into());
    }
    Ok(())
}

/// The path of `class`'s first native class, from `class` up: the fitted native bit of the class body where the code
/// index holds the class (a body that did not decode counts as native), else the class table's mark, as
/// `set_physics` walks it. `None` when no class of the chain is native. Reads only: no class code is loaded.
pub fn first_native(vm: &Vm, class: ClassId) -> Option<String> {
    let code = vm.defs.code();
    let max_steps = vm.space.classes.len();
    let mut cursor = Some(class);
    for _ in 0..max_steps {
        let c = cursor?;
        let layout = vm.space.classes.get_layout(c)?;
        let native = match code.key_of(c) {
            Some(k) => code.class(k).body.as_ref().map_or(true, |b| b.is_native()),
            None => vm.space.classes.is_native(c),
        };
        if native {
            return Some(layout.path().as_str().to_string());
        }
        cursor = layout.super_class();
    }
    None
}

/// `name` on `o`, declared as a name, else `VmError::Script` naming it.
fn name_field(vm: &Vm, o: ObjRef, name: &str) -> Result<ow_object::ids::NameId, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| script(format!("{} has no {name}", path_of(vm, class))))?;
    match vm.space.classes.decl(p).map(|d| (&d.kind, d.array_dim)) {
        Some((PropKind::Name, 1)) => {}
        _ => return Err(script(format!("{}.{name} is not declared as a name", path_of(vm, class)))),
    }
    checked_skip(vm, o, class, p, name)?;
    match vm.space.read(o, ow_object::ids::PropAddr::scalar(p))? {
        Value::Name(n) => Ok(*n),
        other => Err(script(format!("{}.{name} holds {}, not a name", path_of(vm, class), other.kind_name()))),
    }
}

/// `name` on `o`, declared as a bool, else `VmError::Script` naming it.
fn bool_field(vm: &Vm, o: ObjRef, name: &str) -> Result<bool, VmError> {
    component_setters::schemas(vm, o, &[(name, component_setters::Want::Bool)], WHAT)?;
    let class = vm.space.heap.get(o)?.class;
    if let Some(p) = vm.space.prop(class, name) {
        checked_skip(vm, o, class, p, name)?;
    }
    component_setters::bool_of(&Slots::of(o).required(vm, name, WHAT)?, name, WHAT)
}

/// One of hook 2's tests: decided either way, or undecided with the refusal it raises when everything else passes.
enum Test {
    Pass,
    Fail,
    Undecided(VmError),
}

/// The pawn's `Controller`: None, a store handle not loaded yet, or a resident object.
enum Controller {
    None,
    NotLoaded,
    Resident(ObjRef),
}

fn controller(vm: &Vm, pawn: ObjRef) -> Result<Controller, VmError> {
    Ok(match object_field(vm, pawn, "Controller")? {
        None => Controller::None,
        Some(c) if vm.defs.is_unloaded(&vm.space, c) => Controller::NotLoaded,
        Some(c) => Controller::Resident(c),
    })
}

fn not_loaded() -> VmError {
    NotYet::not_read(NOT_LOADED, RECORD).into()
}

/// `Pawn.IsPlayerPawn()` on `pawn` (module documentation, hook 2's native): the pawn test's answer, read only.
pub fn is_player_pawn(vm: &Vm, pawn: ObjRef) -> Result<bool, VmError> {
    if vm.defs.is_unloaded(&vm.space, pawn) {
        return Err(NotYet::not_read(PAWN_NOT_LOADED, IS_PLAYER_PAWN_RECORD).into());
    }
    match pawn_rule(vm, pawn)? {
        PawnRule::Pass => Ok(true),
        PawnRule::Fail => Ok(false),
        PawnRule::ControllerNotLoaded => {
            Err(NotYet::not_read(PAWN_CONTROLLER_NOT_LOADED, IS_PLAYER_PAWN_RECORD).into())
        }
        PawnRule::Unlisted(named) => {
            Err(NotYet::not_read(format!("{PAWN_UNLISTED} on {named}"), IS_PLAYER_PAWN_RECORD).into())
        }
    }
}

/// Binds [`IS_PLAYER_PAWN`] in `ParityMode::Off`, keep-existing (module documentation, hook 2's native).
pub(crate) fn register(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off || vm.has_native(IS_PLAYER_PAWN) {
        return Ok(());
    }
    vm.register_native(
        IS_PLAYER_PAWN,
        Rc::new(|c: &mut NativeCall<'_>| {
            let pawn = c.this.ok_or_else(|| VmError::Script {
                function: "Pawn.IsPlayerPawn".into(),
                message: "called without a pawn".into(),
            })?;
            Ok(Value::Bool(is_player_pawn(c.vm, pawn)?))
        }),
    )
}

/// The one rule of `Pawn.IsPlayerPawn` (module documentation): its outcome, which hook 2 ([`pawn_test`]) and the
/// native ([`is_player_pawn`]) each turn into their own answer or refusal.
enum PawnRule {
    Pass,
    Fail,
    /// The `Controller` the test must read is a store handle not loaded yet.
    ControllerNotLoaded,
    /// An unlisted first native class (its path), whose own answer is not read.
    Unlisted(String),
}

/// Complete 21-class `Pawn.IsPlayerPawn()` census (section 2.1 of `GAPS_RECORD`, UNVERIFIED in game):
/// `WillowPlayerPawn` (and subclasses) -> `Pass`; any other `Engine.Pawn` subclass -> `Controller != None &&
/// Controller.bIsPlayer`; non-`Pawn` `Engine.Actor` -> `Fail`.
fn pawn_rule(vm: &Vm, pawn: ObjRef) -> Result<PawnRule, VmError> {
    let class = vm.space.heap.get(pawn)?.class;
    if is_a(vm, class, WILLOW_PLAYER_PAWN) {
        return Ok(PawnRule::Pass);
    }
    if is_a(vm, class, PAWN) || is_a(vm, class, "WillowGame.WillowPawn") {
        return Ok(match controller(vm, pawn)? {
            Controller::None => PawnRule::Fail,
            Controller::NotLoaded => PawnRule::ControllerNotLoaded,
            Controller::Resident(c) if bool_field(vm, c, "bIsPlayer")? => PawnRule::Pass,
            Controller::Resident(_) => PawnRule::Fail,
        });
    }
    if is_a(vm, class, ACTOR) {
        return Ok(PawnRule::Fail);
    }
    let named = first_native(vm, class).unwrap_or_else(|| path_of(vm, class));
    Ok(PawnRule::Unlisted(named))
}

/// Hook 2's pawn test (module documentation): [`pawn_rule`] with hook 2's own refusals.
fn pawn_test(vm: &Vm, pawn: ObjRef) -> Result<Test, VmError> {
    Ok(match pawn_rule(vm, pawn)? {
        PawnRule::Pass => Test::Pass,
        PawnRule::Fail => Test::Fail,
        PawnRule::ControllerNotLoaded => Test::Undecided(not_loaded()),
        PawnRule::Unlisted(named) => {
            Test::Undecided(NotYet::not_read(format!("{PAWN_TEST} on {named}"), RECORD).into())
        }
    })
}

/// Complete 7-class `PlayerController.UsingFirstPersonCamera()` census (section 2.2 of `GAPS_RECORD`, UNVERIFIED in
/// game): `WillowPlayerController` (and subclasses, including `WillowPendingLevelPlayerController`) reads
/// `!bBehindView && !bViewingThirdPersonMenu`; all other `Engine.PlayerController` subclasses read
/// `(PlayerCamera == None || PlayerCamera.CameraStyle == 'FirstPerson') && Player != None && Player.IsA(LocalPlayer)`.
fn camera_test(vm: &Vm, pc: ObjRef) -> Result<Test, VmError> {
    let class = vm.space.heap.get(pc)?.class;
    if is_a(vm, class, WILLOW_PLAYER_CONTROLLER) {
        if vm.defs.is_unloaded(&vm.space, pc) {
            return Ok(Test::Undecided(not_loaded()));
        }
        let behind = bool_field(vm, pc, "bBehindView")?;
        let menu = bool_field(vm, pc, "bViewingThirdPersonMenu")?;
        return Ok(if behind || menu { Test::Fail } else { Test::Pass });
    }
    if is_a(vm, class, PLAYER_CONTROLLER) {
        if vm.defs.is_unloaded(&vm.space, pc) {
            return Ok(Test::Undecided(not_loaded()));
        }
        if let Some(cam) = object_field(vm, pc, "PlayerCamera")? {
            if vm.defs.is_unloaded(&vm.space, cam) {
                return Ok(Test::Undecided(not_loaded()));
            }
            let style = name_field(vm, cam, "CameraStyle")?;
            if !vm.space.names.text(style).eq_ignore_ascii_case("FirstPerson") {
                return Ok(Test::Fail);
            }
        }
        let Some(player) = object_field(vm, pc, "Player")? else {
            return Ok(Test::Fail);
        };
        let player_class = vm.space.heap.get(player)?.class;
        if !vm.space.classes.get_layout(player_class).is_some_and(|l| l.is_defined()) {
            return Ok(Test::Undecided(
                NotYet::not_read(
                    format!("{CAMERA_TEST}{} has an undefined class layout)", path_of(vm, player_class)),
                    GAPS_RECORD,
                )
                .into(),
            ));
        }
        return Ok(if is_a(vm, player_class, LOCAL_PLAYER) { Test::Pass } else { Test::Fail });
    }
    let named = first_native(vm, class).unwrap_or_else(|| path_of(vm, class));
    Ok(Test::Undecided(NotYet::not_read(format!("{CAMERA_TEST}{named})"), RECORD).into()))
}

/// Hook 2 (module documentation) for the component `template` of `class`, made on `pawn`: `true` when its plan is to
/// be applied in the body composition's write phase (`bOwnerNoSee` = true, then `bNeedsReattach` = true on the made
/// component), `false` for nothing.
pub fn owner_no_see(vm: &Vm, pawn: ObjRef, template: ObjRef, class: ClassId) -> Result<bool, VmError> {
    if !is_a(vm, class, PRIMITIVE) {
        return Ok(false);
    }
    // The first undecided test, raised only once every other part has passed and the setter would write.
    let mut undecided = None;
    match pawn_test(vm, pawn)? {
        Test::Fail => return Ok(false),
        Test::Undecided(e) => undecided = Some(e),
        Test::Pass => {}
    }
    // The `PlayerController` cast, judged by the class the handle carries, so a lazy handle is judged too.
    let Some(c) = object_field(vm, pawn, "Controller")? else {
        return Ok(false);
    };
    if !is_a(vm, vm.space.heap.get(c)?.class, PLAYER_CONTROLLER) {
        return Ok(false);
    }
    match camera_test(vm, c)? {
        Test::Fail => return Ok(false),
        Test::Undecided(e) => {
            undecided.get_or_insert(e);
        }
        Test::Pass => {}
    }
    settled(vm, template)?;
    // The slots the attach produces: `Owner` the pawn, the two update flags cleared.
    let overrides =
        [("Owner", Value::Object(Some(pawn))), ("bNeedsReattach", Value::Bool(false)), ("bNeedsUpdateTransform", Value::Bool(false))];
    let slots = Slots { object: template, overrides: &overrides };
    if !component_setters::plan_flag(vm, slots, "bOwnerNoSee", true, OWNER_NO_SEE)? {
        return Ok(false);
    }
    if let Some(e) = undecided {
        return Err(e);
    }
    // The setter's deferred reattach, with the attach's `Owner` (the pawn): the owner rule (NATIVE_ATTACH_MESH_TO_PICKUP.md
    // section 2.1.1, lane IMPL-DEFERRED-REATTACH-OWNER). An ordinary pawn passes, and the plan is applied in the write
    // phase; the unconditional fallback refusal is gone.
    component_setters::reattach_check(vm, slots, OWNER_NO_SEE)?;
    Ok(true)
}

/// Hook 3 (module documentation) for the component `template` of `class`, made on `pawn`.
pub fn light_environment(vm: &Vm, pawn: ObjRef, template: ObjRef, class: ClassId) -> Result<Option<LightPlan>, VmError> {
    let Some(environment) = object_field(vm, pawn, "LightEnvironment")? else {
        return Ok(None);
    };
    if !is_a(vm, class, MESH) {
        return Ok(None);
    }
    settled(vm, template)?;
    let tpl_class = vm.space.heap.get(template)?.class;
    if let Some(p) = vm.space.prop(tpl_class, "bAcceptsLights") {
        checked_skip(vm, template, tpl_class, p, "bAcceptsLights")?;
    }
    let accepts = Slots::of(template).required(vm, "bAcceptsLights", WHAT)?;
    if !component_setters::bool_of(&accepts, "bAcceptsLights", WHAT)? {
        return Ok(None);
    }
    // Section 2.3 of `GAPS_RECORD`: a made static mesh component's first-LOD lightmap test reads native bulk
    // `LODData`, which the port does not decode -> LayerAbsent.
    if is_a(vm, class, STATIC_MESH) {
        if render_hook_noop_enabled(vm)? {
            return Ok(None);
        }
        return Err(NotYet::layer_absent(STATIC_LIGHTMAP, STATIC_LIGHTMAP_LAYER, GAPS_RECORD).into());
    }
    // Step 3: `SetLightEnvironment(Pawn.LightEnvironment)`'s planner, on the slots the attach produces (`Owner` the
    // pawn, the two update flags cleared; `bAttached` as the template has it).
    let overrides =
        [("Owner", Value::Object(Some(pawn))), ("bNeedsReattach", Value::Bool(false)), ("bNeedsUpdateTransform", Value::Bool(false))];
    let slots = Slots { object: template, overrides: &overrides };
    match component_setters::plan_light_environment(vm, slots, Some(environment))? {
        LightPlan::Nothing => Ok(None),
        plan => Ok(Some(plan)),
    }
}

#[cfg(test)]
#[path = "render_hooks_tests.rs"]
mod tests;

