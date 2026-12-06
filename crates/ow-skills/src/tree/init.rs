//! Owner: lane IMPL-INIT-PLAYER-SKILL-TREE (extended by IMPL-MAYA-SKILL-TREE-GAPS). AI-assisted.
//! `WillowPlayerController.InitPlayerSkillTree()`, `WillowPlayerController.ResetSkillTree()`, and FIFO
//! `PendingSkillTreeLoads` delivery in `ParityMode::Off`, implemented from NATIVE_INIT_PLAYER_SKILL_TREE.md
//! (decision 2026-11-19-88) and NATIVE_MAYA_SKILL_TREE_GAPS.md §2 (decision 2026-12-05-15). Every rule is the notes'
//! reading of the executable, **UNVERIFIED** in the running game.
//!
//! **The Off answer** (NATIVE_INIT_PLAYER_SKILL_TREE.md §5 & NATIVE_MAYA_SKILL_TREE_GAPS.md §2):
//! - A1 and A2 ([`request_row`]): the definition is never already loaded and the immediate-load switch is off, so a
//!   request is never delivered inside `InitPlayerSkillTree`;
//! - A3 ([`record_request`], [`deliver_pending_skill_tree_loads`]): a fresh tree's request stays pending in
//!   [`PendingSkillTreeLoads`] until a host or test driver drains it in FIFO order through
//!   `WillowPlayerController.RunStreamingDataEvent('SkillTreeDefinitionLoaded', ...)`;
//! - A4 and A5 ([`reset_new_tree`]): the reset of a tree `InitPlayerSkillTree` has just made changes nothing, its
//!   refund is 0, and no client event is sent;
//! - P2 existing tree (`PlayerSkillTree != None`): skips allocation, `ThePlayerPawnDataManager`, `PlayerClass`, and
//!   `SkillTreePath`, and executes [`reset_skill_tree`]`(vm, controller, false, false)` (discarding the refund).
//!
//! **Preflight for a fresh tree** (`PlayerSkillTree == None`), in order:
//! - P1: the controller's class declares `PlayerSkillTree` as an object property (else a data error);
//! - P2: `PlayerSkillTree == None` enters the fresh-tree path; `Some(_)` enters [`reset_skill_tree`];
//! - P3 ([`tree_class`]): the class `WillowGame.PlayerSkillTree`, looked up once at setup ([`setup`], the
//!   [`TreeClassSetup`] service); P3 answers that result, its original error included, and never looks the class up
//!   again. The tree field's declared class must accept it, else the heap's typed `WrongClass` error, before W1;
//! - P4 ([`pawn_data_manager`]): the world's globals (its own `NotYet` when it has none) and their
//!   `ThePlayerPawnDataManager`, declared as an object property; None means no request;
//! - P5a ([`player_class`]): the controller's `PlayerClass` (an object property), read whether or not P4 finds a
//!   manager; None means no player class;
//! - P5b ([`skill_tree_path`]): its `SkillTreePath` (a string property), read only when P4 gave a manager and P5a a
//!   player class;
//! - the preflight reads only resident definitions (hub ruling, review r1 of #475: a lazy load is a write): globals
//!   or a player class that is still an unloaded store handle is a named `NotYet` ([`resident`]), and nothing is
//!   loaded;
//! - P6 ([`request_row`]): a request exactly when P4 and P5 both gave one, its row by the path's shape.
//!
//! **Reference** (architecture R3): the C++ VM binds no stand-in, so under Reference both `InitPlayerSkillTree` and
//! `ResetSkillTree` stay unbound and the stub policy answers them, as before.

use std::cell::RefCell;
use std::rc::Rc;

use ow_attr::api::EvalCx;
use ow_core::{NotYet, ParityMode};
use ow_object::heap::HeapError;
use ow_object::ids::{ClassId, ObjRef, PropAddr, PropId};
use ow_object::layout::PropKind;
use ow_object::value::{DelegateValue, Value};
use ow_vm::api::{NativeCall, NativePack, Vm};
use ow_vm::error::VmError;

use crate::skills::is_a;

use super::{
    RECORD_GAPS, TreeListeners, Trees, install, install_listeners, require_class_defined, require_not_skipped,
    require_resident,
};

/// The record this native follows.
pub const RECORD: &str = "docs/verification/NATIVE_INIT_PLAYER_SKILL_TREE.md";
/// The script function bound (its declaration's own native key is used).
pub const PATH: &str = "WillowGame.WillowPlayerController.InitPlayerSkillTree";
/// Standalone `WillowPlayerController.ResetSkillTree` bound in Off (NATIVE_MAYA_SKILL_TREE_GAPS.md §2.2 & §2.5).
pub const RESET_PATH: &str = "WillowGame.WillowPlayerController.ResetSkillTree";
/// The class of the tree it makes.
pub const TREE_CLASS: &str = "WillowGame.PlayerSkillTree";
/// The controller class accepted for `ISkillTreeListener` reset notifications.
pub const CONTROLLER_CLASS: &str = "WillowGame.WillowPlayerController";
/// The completion's event name (the note's section 1, step 4).
pub const EVENT: &str = "SkillTreeDefinitionLoaded";
/// The mark of a failure after state was written (the text of `ow_behavior::kernel::run::PARTIAL_WRITES`).
pub const PARTIAL_WRITES: &str = "stopped after partial writes";
/// `ENetRole.ROLE_Authority` (`3`).
const ROLE_AUTHORITY: u8 = 3;

const WHAT: &str = "WillowPlayerController.InitPlayerSkillTree";
const RESET_WHAT: &str = "WillowPlayerController.ResetSkillTree";

/// One request to `WillowPlayerPawnDataManager.LoadSkillTreeDefinitionAsync`, with all seven arguments (the note's
/// section 1, step 4).
#[derive(Debug, Clone, PartialEq)]
pub struct SkillTreeRequest {
    /// `SkillTreeDefinitionPath`: the player class's `SkillTreePath`.
    pub path: String,
    /// `PlayerContext`: the controller.
    pub player_context: ObjRef,
    /// `Payload`: None.
    pub payload: Option<ObjRef>,
    /// `Instigator`: the controller.
    pub instigator: ObjRef,
    /// `IntParam`: 0.
    pub int_param: i32,
    /// `FloatParam`: 0.0.
    pub float_param: f32,
    /// `CallbackCustomEventName`: [`EVENT`].
    pub event: String,
    /// The manager asked.
    pub manager: ObjRef,
}

/// The requests made and not delivered (a VM service; A3). A later lane delivers them.
#[derive(Debug, Default)]
pub struct PendingSkillTreeLoads {
    pub requests: Vec<SkillTreeRequest>,
}

/// The VM's [`PendingSkillTreeLoads`] service, added empty on first use.
pub fn pending(vm: &mut Vm) -> Result<Rc<RefCell<PendingSkillTreeLoads>>, VmError> {
    match vm.service::<PendingSkillTreeLoads>() {
        Some(p) => Ok(p),
        None => vm.add_service(PendingSkillTreeLoads::default()),
    }
}

fn bad(message: impl Into<String>) -> VmError {
    VmError::Script {
        function: WHAT.to_string(),
        message: message.into(),
    }
}

fn class_path(vm: &Vm, o: ObjRef) -> String {
    ow_attr::eval::class_path(&vm.space, o)
}

/// The property `name` of `o`'s class, declared with a kind `ok` accepts (else a data error naming `want`).
fn declared(vm: &Vm, o: ObjRef, name: &str, want: &str, ok: fn(&PropKind) -> bool) -> Result<PropId, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm
        .space
        .prop(class, name)
        .ok_or_else(|| bad(format!("{} declares no {name}", class_path(vm, o))))?;
    match vm.space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && ok(&d.kind) => Ok(p),
        _ => Err(bad(format!("{} declares {name} as something other than scalar {want}", class_path(vm, o)))),
    }
}

fn is_object(k: &PropKind) -> bool {
    matches!(k, PropKind::Object { .. })
}

fn is_str(k: &PropKind) -> bool {
    matches!(k, PropKind::Str)
}

/// An object value (None or a reference), else a data error.
fn object_value(v: &Value, name: &str) -> Result<Option<ObjRef>, VmError> {
    match v {
        Value::Object(o) => Ok(*o),
        Value::None => Ok(None),
        other => Err(bad(format!("{name} holds a {}, not an object", other.kind_name()))),
    }
}

/// The plan reads only resident definitions (hub ruling, review r1 of #475: a lazy load is a write). A store handle
/// that is not loaded yet is a named `NotYet`, raised before any write, and nothing is loaded.
fn resident(vm: &Vm, o: ObjRef, what: &str) -> Result<(), VmError> {
    let entry = vm.space.heap.get(o)?;
    let not_ready = match vm.space.classes.get_layout(entry.class) {
        Some(l) => !l.is_defined() || entry.slots.len() < l.slot_count() as usize,
        None => true,
    };
    if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || not_ready {
        return Err(NotYet::not_ported(
            format!(
                "InitPlayerSkillTree: {what} ({}) is not loaded; loading it in the preflight would be a write before the plan's refusals (hub ruling: a lazy load is a write)",
                class_path(vm, o)
            ),
            RECORD,
        )
        .into());
    }
    Ok(())
}

fn bad_reset(message: impl Into<String>) -> VmError {
    VmError::Script {
        function: RESET_WHAT.to_string(),
        message: message.into(),
    }
}

fn is_byte(k: &PropKind) -> bool {
    matches!(k, PropKind::Byte { .. })
}

fn is_delegate(k: &PropKind) -> bool {
    matches!(k, PropKind::Delegate)
}

/// Whether `obj` is destroyed or marked pending kill (`bPendingDelete` or `bDeleteMe`).
fn is_pending_kill(vm: &Vm, obj: ObjRef) -> Result<bool, VmError> {
    let class = match vm.space.heap.get(obj) {
        Ok(o) => o.class,
        Err(HeapError::Stale(_)) => return Ok(true),
        Err(e) => return Err(e.into()),
    };
    for name in ["bPendingDelete", "bDeleteMe"] {
        if let Some(p) = vm.space.prop(class, name) {
            require_not_skipped(vm, obj, p, name, RESET_WHAT)?;
            match vm.space.classes.decl(p) {
                Some(d) if d.array_dim == 1 && matches!(d.kind, PropKind::Bool) => {}
                _ => {
                    return Err(bad_reset(format!(
                        "{} declares {name} as something other than a scalar bool",
                        class_path(vm, obj)
                    )));
                }
            }
            if let Value::Bool(true) = vm.space.read(obj, PropAddr::scalar(p))? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Reads `listener.__OnSkillTreeReset__Delegate` if the property is declared on `listener`'s class.
/// Returns `Ok(Some((target, fn_name)))` when bound to a non-empty function name on a target object.
fn read_reset_delegate(vm: &Vm, listener: ObjRef) -> Result<Option<(ObjRef, String)>, VmError> {
    let class = vm.space.heap.get(listener)?.class;
    let Some(p) = vm.space.prop(class, "__OnSkillTreeReset__Delegate") else {
        return Ok(None);
    };
    require_not_skipped(vm, listener, p, "__OnSkillTreeReset__Delegate", RESET_WHAT)?;
    match vm.space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && is_delegate(&d.kind) => {}
        _ => {
            return Err(bad_reset(format!(
                "{} declares __OnSkillTreeReset__Delegate as something other than a scalar delegate property",
                class_path(vm, listener)
            )));
        }
    }
    match vm.space.read(listener, PropAddr::scalar(p))? {
        Value::Delegate(Some(DelegateValue { object, function })) => {
            let name = vm.space.names.text(*function).into_owned();
            if name.is_empty() || name.eq_ignore_ascii_case("None") {
                Ok(None)
            } else {
                // NATIVE_MAYA_SKILL_TREE_GAPS.md §2.3 item 1: object defaults to listener itself when None.
                Ok(Some((object.unwrap_or(listener), name)))
            }
        }
        Value::Delegate(None) | Value::None => Ok(None),
        other => Err(bad_reset(format!(
            "__OnSkillTreeReset__Delegate holds a {}, not a delegate",
            other.kind_name()
        ))),
    }
}

/// Validates a single reset listener (load-free): resident, a `WillowGame.WillowPlayerController`, if its
/// `__OnSkillTreeReset__Delegate` is bound to a live non-pending-kill target, that target is resident and its
/// method passes `check_call`, and the listener's `UpdateSkillsAfterTreeReset` (when declared) passes `check_call`.
fn validate_reset_listener(vm: &Vm, listener: ObjRef) -> Result<(), VmError> {
    require_class_defined(vm, listener, "ResetSkillTree: skill tree listener")?;
    if !is_a(&vm.space, listener, CONTROLLER_CLASS).map_err(crate::skills::SkillError::from)? {
        return Err(NotYet::not_read(
            "PlayerSkillTree reset listener of non-WillowPlayerController class",
            RECORD_GAPS,
        )
        .into());
    }
    require_resident(vm, listener, "ResetSkillTree: skill tree listener")?;
    if let Some((target, func_name)) = read_reset_delegate(vm, listener)?
        && !matches!(vm.space.heap.get(target), Err(HeapError::Stale(_)))
    {
        require_resident(vm, target, "ResetSkillTree: __OnSkillTreeReset__Delegate target")?;
        if !is_pending_kill(vm, target)? {
            let (t_class, t_state) = {
                let o = vm.space.heap.get(target)?;
                (o.class, o.state)
            };
            match vm.find_loaded_method(t_class, &func_name, t_state) {
                None => {
                    return Err(NotYet::not_read(
                        "ResetSkillTree: __OnSkillTreeReset__Delegate target class code is not loaded (a load is a write)",
                        RECORD_GAPS,
                    )
                    .into());
                }
                Some(Some(func)) => {
                    vm.check_call(func, vec![Value::Int(0)])?;
                }
                Some(None) => {}
            }
        }
    }
    let (l_class, l_state) = {
        let o = vm.space.heap.get(listener)?;
        (o.class, o.state)
    };
    match vm.find_loaded_method(l_class, "UpdateSkillsAfterTreeReset", l_state) {
        None => {
            return Err(NotYet::not_read(
                "ResetSkillTree: UpdateSkillsAfterTreeReset class code is not loaded (a load is a write)",
                RECORD_GAPS,
            )
            .into());
        }
        Some(Some(func)) => {
            vm.check_call(func, Vec::new())?;
        }
        Some(None) => {}
    }
    Ok(())
}

/// Load-free, write-free preflight for `WillowPlayerController.ResetSkillTree` (NATIVE_MAYA_SKILL_TREE_GAPS.md
/// §2.2 & §2.5). Returns `(tree_opt, role)`.
fn preflight_reset(
    vm: &Vm,
    controller: ObjRef,
    b_ignore_proficiencies: bool,
    b_is_character_load: bool,
) -> Result<(Option<ObjRef>, u8), VmError> {
    require_resident(vm, controller, RESET_WHAT)?;
    let tree_prop = declared(vm, controller, "PlayerSkillTree", "an object property", is_object)?;
    require_not_skipped(vm, controller, tree_prop, "PlayerSkillTree", RESET_WHAT)?;
    let tree_opt = object_value(vm.space.read(controller, PropAddr::scalar(tree_prop))?, "PlayerSkillTree")?;
    let role_prop = declared(vm, controller, "Role", "a byte property", is_byte)?;
    require_not_skipped(vm, controller, role_prop, "Role", RESET_WHAT)?;
    let role = match vm.space.read(controller, PropAddr::scalar(role_prop))? {
        Value::Byte(b) => *b,
        other => {
            return Err(bad_reset(format!(
                "Role holds a {}, not a byte",
                other.kind_name()
            )));
        }
    };
    if role == ROLE_AUTHORITY && !b_is_character_load {
        let (c_class, c_state) = {
            let o = vm.space.heap.get(controller)?;
            (o.class, o.state)
        };
        match vm.find_loaded_method(c_class, "ClientResetSkillTree", c_state) {
            None => {
                return Err(NotYet::not_read(
                    "ResetSkillTree: ClientResetSkillTree class code is not loaded (a load is a write)",
                    RECORD_GAPS,
                )
                .into());
            }
            Some(Some(func)) => {
                vm.check_call(func, vec![Value::Bool(b_ignore_proficiencies)])?;
            }
            Some(None) => {}
        }
    }
    if let Some(tree) = tree_opt {
        require_class_defined(vm, tree, "ResetSkillTree: PlayerSkillTree")?;
        if !is_a(&vm.space, tree, TREE_CLASS).map_err(crate::skills::SkillError::from)? {
            return Err(bad_reset(format!(
                "PlayerSkillTree is {}, not {TREE_CLASS}",
                class_path(vm, tree)
            )));
        }
        require_resident(vm, tree, "ResetSkillTree: PlayerSkillTree")?;
        if let Some(trees) = vm.service::<Trees>() {
            let _ = trees
                .try_borrow_mut()
                .map_err(|_| VmError::ServiceBorrowed("ow_skills::tree::Trees"))?;
        }
        let listeners = if let Some(svc) = vm.service::<TreeListeners>() {
            svc.try_borrow()
                .map_err(|_| VmError::ServiceBorrowed("ow_skills::tree::TreeListeners"))?
                .snapshot(tree)
        } else {
            Vec::new()
        };
        for listener in listeners {
            validate_reset_listener(vm, listener)?;
        }
    }
    Ok((tree_opt, role))
}

/// `WillowPlayerController.HandleSkillTreeReset(int SkillPointsReturned)` (NATIVE_MAYA_SKILL_TREE_GAPS.md §2.3;
/// UNVERIFIED): invokes `__OnSkillTreeReset__Delegate(refund)` if bound and target is not pending kill, then
/// dispatches `UpdateSkillsAfterTreeReset()` on `listener`.
fn handle_skill_tree_reset(
    vm: &mut Vm,
    listener: ObjRef,
    refund: i32,
    mutated: &mut bool,
) -> Result<(), VmError> {
    if let Some((target, func_name)) = read_reset_delegate(vm, listener)?
        && !matches!(vm.space.heap.get(target), Err(HeapError::Stale(_)))
    {
        require_resident(vm, target, "HandleSkillTreeReset: __OnSkillTreeReset__Delegate target")?;
        if !is_pending_kill(vm, target)? {
            let (t_class, t_state) = {
                let o = vm.space.heap.get(target)?;
                (o.class, o.state)
            };
            let delegate_fn = match vm.find_loaded_method(t_class, &func_name, t_state) {
                Some(found) => found,
                None => vm.find_method(t_class, &func_name, t_state)?,
            };
            if let Some(func) = delegate_fn {
                *mutated = true;
                vm.call(func, Some(target), vec![Value::Int(refund)])?;
            }
        }
    }
    let (l_class, l_state) = {
        let o = vm.space.heap.get(listener)?;
        (o.class, o.state)
    };
    let update_fn = match vm.find_loaded_method(l_class, "UpdateSkillsAfterTreeReset", l_state) {
        Some(found) => found,
        None => vm.find_method(l_class, "UpdateSkillsAfterTreeReset", l_state)?,
    };
    if let Some(func) = update_fn {
        *mutated = true;
        vm.call(func, Some(listener), Vec::new())?;
    }
    Ok(())
}

/// `WillowPlayerController.ResetSkillTree(bool bIgnoreProficiencies, optional bool bIsCharacterLoad)` in Off
/// (NATIVE_MAYA_SKILL_TREE_GAPS.md §2.2 & §2.5; UNVERIFIED).
pub fn reset_skill_tree(
    vm: &mut Vm,
    controller: ObjRef,
    b_ignore_proficiencies: bool,
    b_is_character_load: bool,
) -> Result<i32, VmError> {
    let (tree_opt, role) = preflight_reset(vm, controller, b_ignore_proficiencies, b_is_character_load)?;
    let entry_marks = (
        vm.space.heap.committed_writes(),
        vm.rng.draws(),
        vm.defs.load_transitions(),
        vm.class_code_loads(),
    );
    let mut mutated = false;
    let refund = if let Some(tree) = tree_opt {
        let trees = install(vm)?;
        let mut guard = trees
            .try_borrow_mut()
            .map_err(|_| VmError::ServiceBorrowed("ow_skills::tree::Trees"))?;
        if let Some(st) = guard.get_mut(tree) {
            let r = st.reset(b_ignore_proficiencies)?;
            mutated = true;
            r
        } else {
            0
        }
    } else {
        0
    };
    let map_err = |vm: &Vm, e: VmError, did_mutate: bool| {
        let moved = (
            vm.space.heap.committed_writes(),
            vm.rng.draws(),
            vm.defs.load_transitions(),
            vm.class_code_loads(),
        ) != entry_marks;
        if did_mutate || moved { after_write(e) } else { e }
    };
    if let Some(tree) = tree_opt {
        let listeners_svc = install_listeners(vm)?;
        let mut idx = 0usize;
        loop {
            let listener = {
                let guard = listeners_svc
                    .try_borrow()
                    .map_err(|_| VmError::ServiceBorrowed("ow_skills::tree::TreeListeners"))?;
                guard.snapshot(tree).get(idx).copied()
            };
            let Some(listener) = listener else {
                break;
            };
            idx += 1;
            if let Err(e) = validate_reset_listener(vm, listener) {
                return Err(map_err(vm, e, mutated));
            }
            if let Err(e) = handle_skill_tree_reset(vm, listener, refund, &mut mutated) {
                return Err(map_err(vm, e, mutated));
            }
        }
    }
    if role == ROLE_AUTHORITY && !b_is_character_load {
        let (c_class, c_state) = {
            let o = vm.space.heap.get(controller)?;
            (o.class, o.state)
        };
        let found = match vm.find_loaded_method(c_class, "ClientResetSkillTree", c_state) {
            Some(f) => f,
            None => match vm.find_method(c_class, "ClientResetSkillTree", c_state) {
                Ok(f) => f,
                Err(e) => return Err(map_err(vm, e, mutated)),
            },
        };
        if let Some(func) = found
            && let Err(e) = vm.call(func, Some(controller), vec![Value::Bool(b_ignore_proficiencies)])
        {
            return Err(map_err(vm, e, mutated));
        }
    }
    Ok(refund)
}

/// Drains [`PendingSkillTreeLoads`] in FIFO order, resolving each request's `path` outside the native with `resolve`
/// and invoking `WillowPlayerController.RunStreamingDataEvent(EventName, EventInstigator, OtherEventParticipantObject,
/// IntParam, FloatParam)` on `request.player_context` (NATIVE_MAYA_SKILL_TREE_GAPS.md §2.4–§2.5; UNVERIFIED).
/// Returns the number of requests delivered.
pub fn deliver_pending_skill_tree_loads(
    vm: &mut Vm,
    mut resolve: impl FnMut(&mut Vm, &SkillTreeRequest) -> Result<Option<ObjRef>, VmError>,
) -> Result<usize, VmError> {
    let queue = pending(vm)?;
    let mut delivered = 0usize;
    loop {
        let next = {
            let mut guard = queue
                .try_borrow_mut()
                .map_err(|_| VmError::ServiceBorrowed("ow_skills::tree::init::PendingSkillTreeLoads"))?;
            if guard.requests.is_empty() {
                None
            } else {
                Some(guard.requests.remove(0))
            }
        };
        let Some(req) = next else {
            break;
        };
        let loaded_def = resolve(vm, &req)?;
        let (c_class, c_state) = {
            let o = vm.space.heap.get(req.player_context)?;
            (o.class, o.state)
        };
        let func = match vm.find_loaded_method(c_class, "RunStreamingDataEvent", c_state) {
            Some(found) => found,
            None => vm.find_method(c_class, "RunStreamingDataEvent", c_state)?,
        }
        .ok_or_else(|| {
            bad(format!(
                "{} has no RunStreamingDataEvent method",
                class_path(vm, req.player_context)
            ))
        })?;
        let event_name = vm.space.names.intern(&req.event);
        vm.call(
            func,
            Some(req.player_context),
            vec![
                Value::Name(event_name),
                Value::Object(req.payload),
                Value::Object(loaded_def),
                Value::Int(req.int_param),
                Value::Float(req.float_param),
            ],
        )?;
        delivered += 1;
    }
    Ok(delivered)
}

/// P4: the globals' `ThePlayerPawnDataManager`, None meaning no request. A world without globals answers its own
/// `NotYet`, unchanged.
fn pawn_data_manager(vm: &mut Vm) -> Result<Option<ObjRef>, VmError> {
    let globals = {
        let cx = EvalCx::new(vm);
        cx.world.globals()?
    };
    resident(vm, globals, "the engine globals")?;
    let p = declared(vm, globals, "ThePlayerPawnDataManager", "an object property", is_object)?;
    require_not_skipped(vm, globals, p, "ThePlayerPawnDataManager", WHAT)?;
    object_value(vm.space.read(globals, PropAddr::scalar(p))?, "ThePlayerPawnDataManager")
}

/// P5a: the controller's `PlayerClass`, read whether or not P4 found a manager; None means no player class.
fn player_class(vm: &Vm, controller: ObjRef) -> Result<Option<ObjRef>, VmError> {
    let p = declared(vm, controller, "PlayerClass", "an object property", is_object)?;
    require_not_skipped(vm, controller, p, "PlayerClass", WHAT)?;
    object_value(vm.space.read(controller, PropAddr::scalar(p))?, "PlayerClass")
}

/// P5b: the player class's `SkillTreePath`, read only when P4 gave a manager and P5a a player class.
fn skill_tree_path(vm: &Vm, class: ObjRef) -> Result<String, VmError> {
    resident(vm, class, "the player class")?;
    let p = declared(vm, class, "SkillTreePath", "a string property", is_str)?;
    require_not_skipped(vm, class, p, "SkillTreePath", WHAT)?;
    match vm.space.read(class, PropAddr::scalar(p))? {
        Value::Str(s) => Ok(s.to_string()),
        other => Err(bad(format!("SkillTreePath holds a {}, not a string", other.kind_name()))),
    }
}

/// P6, with A1 (never already loaded) and A2 (the immediate-load switch off): the note's "not loaded, switch off"
/// column of its request cases. A dotted path is one pending request; a dotless one (the empty string included) is nothing, as the game's
/// "not loaded" column drops it.
fn request_row(manager: Option<ObjRef>, path: Option<String>, controller: ObjRef) -> Option<SkillTreeRequest> {
    let (manager, path) = (manager?, path?);
    if !path.contains('.') {
        return None;
    }
    Some(SkillTreeRequest {
        path,
        player_context: controller,
        payload: None,
        instigator: controller,
        int_param: 0,
        float_param: 0.0,
        event: EVENT.to_string(),
        manager,
    })
}

/// W3 with A3: the request is recorded as pending, and nothing is delivered. The queue's borrow was taken before W1
/// (review r1 of #475), so this cannot fail.
fn record_request(queue: &mut PendingSkillTreeLoads, request: SkillTreeRequest) {
    queue.requests.push(request);
}

/// W4 with A4 and A5: the reset of the tree this call has just made (no definition, no listener) changes nothing,
/// its refund is 0, and no client event is sent. Nothing is written.
fn reset_new_tree(_vm: &mut Vm, _controller: ObjRef, _tree: ObjRef) -> Result<(), VmError> {
    Ok(())
}

/// A failure after the first write (the hub's rule): `ow_world::pools::after_partial_writes`, which adds the
/// "stopped after partial writes: " prefix unless the message already starts with it, keeping kind and record; any
/// other error passes unchanged. Nothing is rolled back.
fn after_write(e: VmError) -> VmError {
    ow_world::pools::after_partial_writes(e)
}

/// What the preflight decided.
struct Plan {
    tree_class: ow_object::ids::ClassId,
    tree_prop: PropId,
    request: Option<SkillTreeRequest>,
}

/// The tree class as setup resolved it (a VM service): the whole lookup result, kept so that P3 answers the original
/// error and never looks the class up again (review r2 of #475).
#[derive(Debug, Clone)]
pub struct TreeClassSetup(pub Result<ClassId, VmError>);

/// Setup: looks the tree class up once and keeps the result in the VM ([`TreeClassSetup`]). [`Pack`] runs it; a caller
/// of [`init_player_skill_tree`] without the pack runs it first.
pub fn setup(vm: &mut Vm) -> Result<(), VmError> {
    let resolved = vm.find_class(TREE_CLASS);
    match vm.service::<TreeClassSetup>() {
        Some(s) => {
            s.try_borrow_mut()
                .map_err(|_| VmError::ServiceBorrowed("ow_skills::tree::init::TreeClassSetup"))?
                .0 = resolved;
        }
        None => {
            vm.add_service(TreeClassSetup(resolved))?;
        }
    }
    Ok(())
}

/// The setup result; a VM whose setup never ran is a data error.
fn setup_result(vm: &Vm) -> Result<Result<ClassId, VmError>, VmError> {
    let s = vm
        .service::<TreeClassSetup>()
        .ok_or_else(|| bad("the tree class setup did not run (ow_skills::tree::init::setup)"))?;
    let r = s
        .try_borrow()
        .map_err(|_| VmError::ServiceBorrowed("ow_skills::tree::init::TreeClassSetup"))?
        .0
        .clone();
    Ok(r)
}

/// P3: the tree class as setup resolved it; a lookup setup could not make answers its original error, unchanged. The
/// tree field's declared class must accept it (review r1 of #475), else the heap's own typed `WrongClass` error,
/// before W1.
fn tree_class(vm: &mut Vm, resolved: Result<ClassId, VmError>, tree_prop: PropId) -> Result<ClassId, VmError> {
    let class = resolved?;
    if let Some(PropKind::Object { class: wanted }) = vm.space.classes.decl(tree_prop).map(|d| d.kind.clone())
        && !vm.space.classes.is_child_of(class, wanted)
    {
        return Err(HeapError::WrongClass { expected: wanted, found: class }.into());
    }
    Ok(class)
}

/// P1 to P6 in the note's order (module documentation) for a fresh tree (`PlayerSkillTree == None`).
/// Nothing is written and nothing is loaded.
fn preflight_fresh(
    vm: &mut Vm,
    controller: ObjRef,
    tree_prop: PropId,
    resolved: Result<ClassId, VmError>,
) -> Result<Plan, VmError> {
    let tree_class = tree_class(vm, resolved, tree_prop)?;
    let manager = pawn_data_manager(vm)?;
    let class = player_class(vm, controller)?;
    let path = match (manager, class) {
        (Some(_), Some(class)) => Some(skill_tree_path(vm, class)?),
        _ => None,
    };
    let request = request_row(manager, path, controller);
    Ok(Plan { tree_class, tree_prop, request })
}

/// `InitPlayerSkillTree()` on `controller` (module documentation).
/// - When `PlayerSkillTree` is already non-`None` (P2, NATIVE_MAYA_SKILL_TREE_GAPS.md §2.1 & §2.5): skips allocation,
///   globals/player-class reads, and streaming requests, and executes [`reset_skill_tree`]`(vm, controller, false, false)`.
/// - When `PlayerSkillTree` is `None`: allocates a new `PlayerSkillTree`, sets `outer` and `PlayerSkillTree`, and
///   records any dotted `SkillTreePath` request in [`PendingSkillTreeLoads`].
pub fn init_player_skill_tree(vm: &mut Vm, controller: ObjRef) -> Result<(), VmError> {
    resident(vm, controller, "the controller")?;
    let tree_prop = declared(vm, controller, "PlayerSkillTree", "an object property", is_object)?;
    require_not_skipped(vm, controller, tree_prop, "PlayerSkillTree", WHAT)?;
    if object_value(vm.space.read(controller, PropAddr::scalar(tree_prop))?, "PlayerSkillTree")?.is_some() {
        let _ = reset_skill_tree(vm, controller, false, false)?;
        return Ok(());
    }
    let resolved = setup_result(vm)?;
    let plan = preflight_fresh(vm, controller, tree_prop, resolved)?;
    // The queue's borrow, taken before W1 when there is a request (review r1 of #475).
    let queue = pending(vm)?;
    let mut held = match plan.request {
        Some(_) => Some(
            queue
                .try_borrow_mut()
                .map_err(|_| VmError::ServiceBorrowed("ow_skills::tree::init::PendingSkillTreeLoads"))?,
        ),
        None => None,
    };
    // W1: the first write.
    let tree = ow_vm::interp::instantiate_from_defaults(vm, plan.tree_class)?;
    let mut rest = |vm: &mut Vm| -> Result<(), VmError> {
        vm.space.heap.get_mut(tree)?.outer = Some(controller);
        vm.space.write(controller, PropAddr::scalar(plan.tree_prop), Value::Object(Some(tree)))?;
        if let (Some(request), Some(q)) = (plan.request.clone(), held.as_mut()) {
            record_request(q, request);
        }
        reset_new_tree(vm, controller, tree)
    };
    rest(vm).map_err(after_write)
}

fn bool_arg(c: &NativeCall<'_>, i: usize, name: &str) -> Result<bool, VmError> {
    match c.arg(i)? {
        Value::Bool(b) => Ok(*b),
        other => Err(bad_reset(format!(
            "{name}: expected a bool, found {}",
            other.kind_name()
        ))),
    }
}

/// Binds `InitPlayerSkillTree` and `ResetSkillTree` in `ParityMode::Off` by each declaration's key; Reference binds
/// nothing (module documentation).
#[derive(Debug, Clone, Copy, Default)]
pub struct Pack;

impl NativePack for Pack {
    fn register(&self, vm: &mut Vm) -> Result<(), VmError> {
        if vm.parity != ParityMode::Off {
            return Ok(());
        }
        pending(vm)?;
        install(vm)?;
        install_listeners(vm)?;
        // P3's class metadata, resolved at setup (reviews r1 and r2 of #475); its result, error included, is kept.
        setup(vm)?;
        // Uninitialized-safe tree query natives and iterators (`AllSkillsOfType`, `AllSkills`,
        // `HasTrainedASkillOfType`; NATIVE_L3_L5_TAIL.md §3, Off only, idempotent with `tree::Pack`).
        super::register_query_natives(vm)?;
        ow_combat::hit::bind(
            vm,
            PATH,
            Rc::new(move |c: &mut NativeCall<'_>| {
                let controller = c.this.ok_or_else(|| bad("called without a controller"))?;
                init_player_skill_tree(c.vm, controller)?;
                Ok(Value::None)
            }),
        )?;
        ow_combat::hit::bind(
            vm,
            RESET_PATH,
            Rc::new(move |c: &mut NativeCall<'_>| {
                let controller = c.this.ok_or_else(|| bad_reset("called without a controller"))?;
                let ignore_prof = bool_arg(c, 0, "bIgnoreProficiencies")?;
                let is_char_load = if c.has(1) {
                    match c.arg(1)? {
                        Value::Bool(b) => *b,
                        Value::None => false,
                        other => {
                            return Err(bad_reset(format!(
                                "bIsCharacterLoad: expected a bool, found {}",
                                other.kind_name()
                            )));
                        }
                    }
                } else {
                    false
                };
                let refund = reset_skill_tree(c.vm, controller, ignore_prof, is_char_load)?;
                Ok(Value::Int(refund))
            }),
        )?;
        super::register_initialize(vm)?;
        super::register_has_trained_a_skill_of_type(vm)
    }
}

#[cfg(test)]
#[path = "init_tests.rs"]
mod tests;
