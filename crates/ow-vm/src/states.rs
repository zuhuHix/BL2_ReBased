//! Owner: lane W5-STATES. AI-assisted (Claude Code). Object states: the State export body, the per-object state
//! frame, `GotoState`, `PushState` / `PopState`, `IsInState`, `Enable` / `Disable`, label jumps and the state-code
//! step, as `docs/verification/NATIVE_ENGINE_CORE.md` ("Object state machine", "Probe events", "State-code step")
//! describes them. Latent actions (`Sleep` and its poll) are [`crate::latent`]'s.
//!
//! **Two modes** (architecture 6.1, R3). Under `ParityMode::Reference` the C++ approximation stays where
//! `natives_core.rs` has it (a state name and the two events, a label logged and not run, the 8-level nesting
//! bound); state code is not run ([`process_state`] does nothing) and `PushState`, `PopState` and `Sleep` stay
//! unbound, as in the C++. Otherwise (`Off`) this module is the state machine, and `natives_core.rs` hands
//! `GotoState`, `IsInState`, `Enable` and `Disable` to it.
//!
//! **The state frame.** Each object gets one on first use (when the engine makes one for an object is not read;
//! UNVERIFIED): the active state (a State export, or none for the class itself), the state code position, the
//! latent action, the probe mask and the push stack. The object's `state` field in the heap holds the active
//! state's name, kept in step, so the interpreter's dispatch by state sees it.
//!
//! **States and their parents.** A state name resolves to the State export of the most derived class of the
//! object's chain that declares it; its parent is the State export its super reference names. Labels are looked up
//! in the state, then its parents; events (`BeginState`, `EndState`, `PushedState`, ...) in the state's functions,
//! then its parents', then the class chain (the record's function lookup). The interpreter's own dispatch
//! (`Vm::find_method`, W3-INTERP) looks a state up by name in each class of the chain and does not follow a parent
//! state of another name; that gap is W3-INTERP's (decision 2026-11-15-27, open items).
//!
//! **Probes.** All 32 engine probe events (ids 300 to 331; `NATIVE_VM_STATES_GAPS.md` section 1) are mapped
//! uniformly to bit `id - 300` (`All` at 331 has no wildcard behavior); any other name is not a probe. The mask of
//! a state frame is the set of probes the class chain or the active state chain defines a function for, as the
//! record describes it (the serialized probe mask is read but not used).
//!
//! **State code** runs through the interpreter (`interp::declare_state_code`): one frame with no locals per run,
//! started by [`process_state`] as a top-level call, so each run has the VM's step budget. A label in the running
//! state's code is a jump inside the run; a label in a parent state's code, a state change and a latent call end
//! the run, and [`process_state`] continues at the new position (at most five restarts on a state change per step,
//! the record's bound, and at most [`MAX_RUNS_PER_STEP`] runs in all, a Rust-only bound). A `foreach` loop runs
//! synchronously inside one top-level statement; post-loop resume fixup and yield checks run when the outermost
//! `IteratorPop` exits the loop (`NATIVE_VM_STATES_GAPS.md` section 4).
//!
//! Status: every rule here is the records' reading of the executable (`NATIVE_ENGINE_CORE.md`,
//! `NATIVE_AUTO_STATE.md`, `NATIVE_AI_MOVEMENT.md`, `NATIVE_VM_STATES_GAPS.md`) or, where marked, this port's;
//! none is confirmed in the running game (UNVERIFIED).

use std::cell::RefCell;
use std::fmt;
use std::rc::Rc;

use ow_core::{FixedHashMap, FixedHashSet, NotYet, ParityMode};
use ow_object::ids::{ClassId, FuncId, NameId, ObjRef, PropAddr, PropId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_package::PackageId;
use ow_package::package::Package;
use ow_package::reader::{ReadError, Reader};
use ow_package::tables;
use ow_script::function::{FunctionInfo, is_function_export};
use ow_script::ops::op;

use crate::api::{NativeCall, Vm};
use crate::error::VmError;
use crate::latent::LatentAction;

// ---------------------------------------------------------------------------------------------------------------
// The State export body
// ---------------------------------------------------------------------------------------------------------------

/// The end-of-script token a non-empty state script ends in (`ow_script::ops::op::END_OF_SCRIPT`).
const END_OF_SCRIPT: u8 = op::END_OF_SCRIPT;

/// The largest count the function map may hold (the class body's `count()` bound, `ow_object::class_body::MAX_COUNT`).
const MAX_COUNT: i32 = ow_object::class_body::MAX_COUNT;

/// A label table offset of all ones: the state has no label table (the public UE3 `MAXWORD` sentinel; checked on the
/// installed packages, see [`read_state_body`]).
pub const NO_LABEL_TABLE: u16 = 0xFFFF;

/// The part of a State export body the state machine uses.
///
/// The layout: the net index and an empty tagged-property block (only the `None` terminator) of a plain object,
/// then the struct part and the state part of the Class export body (`ow_object::class_body`, the C++
/// `decodeClassBody`, checked on every Class export of the nine code packages), up to the end of the state part,
/// where a State export ends. That a State export carries exactly these parts is a fit, not a recovered layout: it
/// was checked structurally on the installed packages (decision 2026-11-15-27: every State export of the
/// nine code packages ends exactly at its serial size, its script decodes, its label table offset is one past a
/// `LabelTable` token and every label lands on a statement). What the fields mean in the running game is UNVERIFIED.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StateBody {
    /// The parent state (the export table's super reference, which the body repeats), 0 for none.
    pub super_ref: i32,
    /// First child field export reference (head of the class's field chain), 0 for none.
    pub first_child: i32,
    /// `ScriptBytecodeSize`: the in-memory size of the state code.
    pub memory_size: u32,
    /// Offset of the state code inside the package data.
    pub script_offset: usize,
    /// The stored size of the state code (0: the state has no code).
    pub script_size: usize,
    /// The serialized probe mask (32 bits). Not used: the probe mask here is computed from the functions a class
    /// and a state define (NATIVE_ENGINE_CORE.md, "Probe events"), which is what the record describes.
    pub probe_mask: u32,
    /// One past the in-memory offset of the state code's `LabelTable` token (where its entries start),
    /// [`NO_LABEL_TABLE`] for none.
    pub label_table: u16,
    /// The state flags ([`STATE_AUTO`] = 2, [`STATE_SIMULATED`] = 4; UNVERIFIED in the running game).
    pub flags: u16,
}

/// Why a State export body did not read.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StateBodyError {
    /// The export index is outside the export table.
    IndexOutOfRange(i32),
    /// The export table gives a negative offset or size.
    NegativeOffsetOrSize,
    /// The tagged properties before the struct part are not empty (they are not walked).
    TaggedProperties,
    /// The body's super reference differs from the export table's.
    SuperDiffers,
    /// A negative script size.
    NegativeScriptSize,
    /// A non-empty script that does not end in `EndOfScript`.
    ScriptNotTerminated,
    /// The function map's count is outside `0..=MAX_COUNT`.
    CountOutOfRange,
    /// Bytes left after the state part.
    TrailingBytes,
    /// A read past the export or a bad name or reference.
    Read(ReadError),
}

impl fmt::Display for StateBodyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StateBodyError::IndexOutOfRange(i) => write!(f, "state export index {i} out of range"),
            StateBodyError::NegativeOffsetOrSize => f.write_str("state export has a negative offset or size"),
            StateBodyError::TaggedProperties => f.write_str("state body has tagged properties"),
            StateBodyError::SuperDiffers => f.write_str("state body super reference differs from the export table"),
            StateBodyError::NegativeScriptSize => f.write_str("state body has a negative script size"),
            StateBodyError::ScriptNotTerminated => f.write_str("state body script does not end in EndOfScript"),
            StateBodyError::CountOutOfRange => f.write_str("state body count out of range"),
            StateBodyError::TrailingBytes => f.write_str("state body has bytes after the state part"),
            StateBodyError::Read(_) => f.write_str("state body does not read"),
        }
    }
}

impl std::error::Error for StateBodyError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            StateBodyError::Read(e) => Some(e),
            _ => None,
        }
    }
}

impl From<ReadError> for StateBodyError {
    fn from(e: ReadError) -> Self {
        StateBodyError::Read(e)
    }
}

/// Reads the body of State export `index` of `package`: the struct part and the state part of the class body layout
/// (see [`StateBody`]), with every check the class body reader makes for those parts, and nothing after them.
pub fn read_state_body(package: &Package, index: i32) -> Result<StateBody, StateBodyError> {
    read_body(package, index, true)
}

/// Reads the struct part and the state part of Class export `index`: the layout `ow_object::class_body` reads (the
/// C++ `decodeClassBody`, checked on every Class export of the nine code packages), stopping after the state flags,
/// before the function map and the class part. `flags` are the class's own state flags.
pub fn read_class_state_part(package: &Package, index: i32) -> Result<StateBody, StateBodyError> {
    read_body(package, index, false)
}

/// `state_export`: a State export (a plain object's net index and an empty tagged-property block first, the
/// function map and the end checked); otherwise a Class export (the class body's first word first, nothing read
/// after the state flags).
fn read_body(package: &Package, index: i32, state_export: bool) -> Result<StateBody, StateBodyError> {
    let exported = usize::try_from(index)
        .ok()
        .filter(|&i| i >= 1)
        .and_then(|i| package.exports.get(i - 1))
        .ok_or(StateBodyError::IndexOutOfRange(index))?;
    let (Ok(start), Ok(size)) = (usize::try_from(exported.offset), usize::try_from(exported.size)) else {
        return Err(StateBodyError::NegativeOffsetOrSize);
    };
    let limit = start.checked_add(size).ok_or(ReadError::Truncated)?;
    let mut r = Reader::new(&package.data).with_limit(limit);
    r.set_pos(start);
    let imports = i32::try_from(package.imports.len()).map_err(|_| ReadError::InvalidReference)?;
    let exports = i32::try_from(package.exports.len()).map_err(|_| ReadError::InvalidReference)?;
    let reference = |r: &mut Reader<'_>| r.reference(imports, exports);

    // Base object part: the net index (the class body's first word), then the tagged properties, which must be
    // empty (only the `None` terminator). A State export with tagged properties is refused, not walked.
    r.i32()?; // net index (the class body's "unknown reference"), not range checked
    if state_export && tables::read_name(&mut r, &package.names)? != "None" {
        return Err(StateBodyError::TaggedProperties);
    }
    // Struct part (as `ow_object::class_body`).
    reference(&mut r)?; // next field of the field chain
    let super_ref = reference(&mut r)?;
    if super_ref != exported.super_ {
        return Err(StateBodyError::SuperDiffers);
    }
    reference(&mut r)?; // script-text slot
    let first_child = reference(&mut r)?; // first child
    reference(&mut r)?; // C++-text slot
    r.i32()?; // source line
    r.i32()?; // text position
    let memory_size = r.i32()?;
    let script_size = r.i32()?;
    let (Ok(memory_size), Ok(script_size)) = (u32::try_from(memory_size), usize::try_from(script_size)) else {
        return Err(StateBodyError::NegativeScriptSize);
    };
    r.require(script_size)?;
    let script_offset = r.pos();
    if script_size != 0 && r.byte(script_offset + script_size - 1)? != END_OF_SCRIPT {
        return Err(StateBodyError::ScriptNotTerminated);
    }
    r.skip(script_size)?;

    // State part.
    let probe_mask = r.u32()?;
    let label_table = u16_le(&mut r)?;
    let flags = u16_le(&mut r)?;
    if !state_export {
        return Ok(StateBody {
            super_ref,
            first_child,
            memory_size,
            script_offset,
            script_size,
            probe_mask,
            label_table,
            flags,
        });
    }
    let count = r.i32()?;
    if !(0..=MAX_COUNT).contains(&count) {
        return Err(StateBodyError::CountOutOfRange);
    }
    for _ in 0..count {
        // function map: (name, function export)
        tables::read_name(&mut r, &package.names)?;
        reference(&mut r)?;
    }
    if r.pos() != r.limit() {
        return Err(StateBodyError::TrailingBytes);
    }
    Ok(StateBody {
        super_ref,
        first_child,
        memory_size,
        script_offset,
        script_size,
        probe_mask,
        label_table,
        flags,
    })
}

/// Reads the `next_field` export reference of a field export in `package`, handling `Function`'s Gearbox
/// hidden-local header prefix before the base-object header (`NATIVE_VM_STATES_GAPS.md` section 2; UNVERIFIED).
fn read_next_field(package: &Package, index: i32) -> Result<i32, StateBodyError> {
    let exported = usize::try_from(index)
        .ok()
        .filter(|&i| i >= 1)
        .and_then(|i| package.exports.get(i - 1))
        .ok_or(StateBodyError::IndexOutOfRange(index))?;
    let (Ok(start), Ok(size)) = (usize::try_from(exported.offset), usize::try_from(exported.size)) else {
        return Err(StateBodyError::NegativeOffsetOrSize);
    };
    let limit = start.checked_add(size).ok_or(ReadError::Truncated)?;
    let mut r = Reader::new(&package.data).with_limit(limit);
    r.set_pos(start);
    let imports = i32::try_from(package.imports.len()).map_err(|_| ReadError::InvalidReference)?;
    let exports = i32::try_from(package.exports.len()).map_err(|_| ReadError::InvalidReference)?;
    if is_function_export(package, index) {
        let count = usize::from(u16_le(&mut r)?);
        let bytes = count.checked_mul(2).ok_or(ReadError::Truncated)?;
        r.skip(bytes)?;
    }
    r.i32()?; // net index
    r.skip(8)?; // empty tagged-properties None name
    Ok(r.reference(imports, exports)?)
}

fn u16_le(r: &mut Reader<'_>) -> Result<u16, ReadError> {
    let b = r.take(2)?;
    Ok(u16::from_le_bytes([b[0], b[1]]))
}

// ---------------------------------------------------------------------------------------------------------------
// Probes
// ---------------------------------------------------------------------------------------------------------------

/// All 32 engine probe events with their hardcoded name ids (`300..=331`, `NATIVE_VM_STATES_GAPS.md` section 1;
/// UNVERIFIED in the running game). A probe's bit in the mask is `1 << (id - 300)`; `All` (`331`) has no wildcard
/// behavior.
const PROBES: [(&str, u32); 32] = [
    ("Destroyed", 300),
    ("GainedChild", 301),
    ("LostChild", 302),
    ("HitWall", 303),
    ("Falling", 304),
    ("Landed", 305),
    ("Touch", 306),
    ("UnTouch", 307),
    ("Bump", 308),
    ("BeginState", 309),
    ("EndState", 310),
    ("BaseChange", 311),
    ("Attach", 312),
    ("Detach", 313),
    ("EncroachingOn", 314),
    ("EncroachedBy", 315),
    ("MayFall", 316),
    ("Tick", 317),
    ("SeePlayer", 318),
    ("EnemyNotVisible", 319),
    ("HearNoise", 320),
    ("UpdateEyeHeight", 321),
    ("SeeMonster", 322),
    ("SpecialHandling", 323),
    ("BotDesireability", 324),
    ("NotifyBump", 325),
    ("NotifyLanded", 326),
    ("NotifyHitWall", 327),
    ("PreBeginPlay", 328),
    ("PostBeginPlay", 329),
    ("UnusedProbe", 330),
    ("All", 331),
];

const BEGIN_STATE_BIT: u32 = 1 << (309 - 300);
const END_STATE_BIT: u32 = 1 << (310 - 300);

/// Returns `Some(1 << (id - 300))` when `name` is one of the 32 engine probe events (case-insensitive), or `None`
/// for any other function name.
fn probe(name: &str) -> Option<u32> {
    PROBES
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|&(_, id)| 1u32 << (id - 300))
}

// ---------------------------------------------------------------------------------------------------------------
// The state machine's data (a VM service)
// ---------------------------------------------------------------------------------------------------------------

/// How many restarts on a state change one state-code step makes (the record: "at most five").
pub const MAX_STATE_RESTARTS: u32 = 5;

/// How many restarts on a state change one action-sequence step makes: the fifth change ends the step
/// (NATIVE_AI_MOVEMENT.md, "The action-sequence state step"; lane W7-AI part 3, decision 2026-11-19-16).
pub const MAX_ACTION_SEQUENCE_RESTARTS: u32 = 4;

/// How many runs of state code one step makes in all (a Rust-only bound): a label in a parent state's code also
/// ends a run, so two states jumping to each other's labels with no latent call between would never stop.
pub const MAX_RUNS_PER_STEP: u32 = 64;

/// How deep the parent chain of a state may go (a Rust-only bound, which also stops a cycle).
pub const MAX_STATE_DEPTH: u32 = 64;

/// One state: the State export behind it (the package's filed id and the export index).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct StateKey {
    package: PackageId,
    export: i32,
}

/// What was read about one state (cached per State export).
#[derive(Debug)]
struct StateCode {
    key: StateKey,
    /// The state's name, as its package spells it.
    name: NameId,
    /// `Package.Class.State`, for messages.
    path: String,
    /// The class that declares it.
    owner: ClassId,
    parent: Option<StateKey>,
    /// Label -> statement index of the state's code, in table order.
    labels: Vec<(NameId, usize)>,
    /// Lower-cased names of the functions the state itself declares.
    functions: Vec<String>,
    /// The state's decoded state flags ([`STATE_AUTO`], [`STATE_SIMULATED`]).
    flags: u16,
    /// The state's code as a function the interpreter runs; `None` when the state has no code.
    code: Option<FuncId>,
}

/// A state code position: the state whose code runs, and the statement to run next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CodePos {
    state: StateKey,
    pc: usize,
}

/// One entry of the push stack.
#[derive(Debug, Clone)]
struct Pushed {
    node: Option<StateKey>,
    code: Option<CodePos>,
}

/// One object's state frame (the record's "state storage").
#[derive(Debug, Clone)]
struct StateFrame {
    /// The active state; `None` is the class itself (no state).
    node: Option<StateKey>,
    code: Option<CodePos>,
    latent: Option<LatentAction>,
    /// Bit `id - 300` per probe event (all 32 probe ids `300..=331`).
    probes: u32,
    stack: Vec<Pushed>,
    /// An `EndState` is being sent (the record's re-entrancy guard).
    in_end_state: bool,
    /// State changes so far (switches, pushes, pops): how "script changed state again" is seen.
    changes: u64,
    /// The code position was set (a label, a switch, a push or a pop) since the running state code last looked.
    moved: bool,
}

/// Why a run of state code ended before its end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stop {
    Moved,
    Latent,
    /// The step's gate flag was cleared (an action-sequence step's `bInitialized`).
    Gated,
}

/// The action-sequence gate flags (`bInitialized` required true, optional `bDoWorkFinished` required false).
#[derive(Debug, Clone, Copy)]
struct ActionGate {
    initialized: PropId,
    finished: Option<PropId>,
}

/// The bounds of one state-code step: the restarts a state change gets, and the action-sequence gate flags that
/// must stay open for code to run (checked at entry, before each run, and after each top-level statement).
#[derive(Debug, Clone, Copy)]
struct StepRule {
    restarts: u32,
    gate: Option<ActionGate>,
}

#[derive(Debug)]
struct Running {
    object: ObjRef,
    state: StateKey,
    stop: Option<Stop>,
    /// Push-stack length at the start of the current top-level statement (for post-`foreach` resume fixup).
    orig_stack_len: usize,
    /// Frame code position recorded at the start of the current top-level statement (identifies whether
    /// `stack[orig_stack_len]` was pushed from this `foreach` rather than after a mid-loop `GotoState`/`PopState`).
    orig_code: Option<CodePos>,
    /// The step's gate flags ([`StepRule`]).
    gate: Option<ActionGate>,
}

/// The state frames, the states read so far and the state code running (a VM service, added on first use).
#[derive(Debug, Default)]
pub(crate) struct StateMachine {
    frames: FixedHashMap<ObjRef, StateFrame>,
    states: FixedHashMap<StateKey, Rc<StateCode>>,
    running: Vec<Running>,
}

fn machine(vm: &mut Vm) -> Result<Rc<RefCell<StateMachine>>, VmError> {
    match vm.service::<StateMachine>() {
        Some(m) => Ok(m),
        None => vm.add_service(StateMachine::default()),
    }
}

/// Runs `f` on the state machine, borrowed only for `f` (never across a script call).
fn with<R>(vm: &mut Vm, f: impl FnOnce(&mut StateMachine) -> R) -> Result<R, VmError> {
    let m = machine(vm)?;
    let mut guard = m
        .try_borrow_mut()
        .map_err(|_| VmError::ServiceBorrowed("ow_vm::states::StateMachine"))?;
    Ok(f(&mut guard))
}

fn internal(message: impl Into<String>) -> VmError {
    VmError::Script {
        function: "ow_vm::states".to_string(),
        message: message.into(),
    }
}

fn decode_error(path: &str, e: &dyn std::error::Error) -> VmError {
    let mut text = format!("state {path}: {e}");
    let mut cause = e.source();
    while let Some(c) = cause {
        text.push_str(": ");
        text.push_str(&c.to_string());
        cause = c.source();
    }
    VmError::Decode(text)
}

fn decode_text(path: &str, why: &str) -> VmError {
    VmError::Decode(format!("state {path}: {why}"))
}

fn begin(vm: &mut Vm) -> NameId {
    vm.space.names.intern("Begin")
}

fn is_auto(vm: &Vm, name: NameId) -> bool {
    vm.space.names.text(name).eq_ignore_ascii_case("Auto")
}

fn class_text(vm: &Vm, class: ClassId) -> String {
    vm.space
        .classes
        .get_layout(class)
        .map_or("?", |l| l.path().name())
        .to_string()
}

/// The class and its super classes, most derived first (stops at a repeat).
fn chain(vm: &Vm, class: ClassId) -> Vec<ClassId> {
    let mut out = Vec::new();
    let mut cursor = Some(class);
    while let Some(c) = cursor {
        if out.contains(&c) {
            break;
        }
        out.push(c);
        cursor = vm.space.classes.get_layout(c).and_then(|l| l.super_class());
    }
    out
}

// ---------------------------------------------------------------------------------------------------------------
// Reading states
// ---------------------------------------------------------------------------------------------------------------

/// The State export the name `state` resolves to for an object of `class`: that of the most derived class of the
/// chain that declares it; `None` when no class of the chain does.
fn node_for(vm: &mut Vm, class: ClassId, state: NameId) -> Result<Option<StateKey>, VmError> {
    if state == NameId::NONE || !vm.class_declares_state(class, state)? {
        return Ok(None);
    }
    let lower = vm.space.names.text(state).to_ascii_lowercase();
    for c in chain(vm, class) {
        let found = vm.defs.code().key_of(c).and_then(|k| {
            let info = vm.defs.code().class(k);
            info.states().get(&lower).map(|s| StateKey {
                package: info.package,
                export: s.export,
            })
        });
        if let Some(key) = found {
            load_state(vm, key, c, 0)?;
            return Ok(Some(key));
        }
    }
    Ok(None)
}

fn loaded(vm: &mut Vm, key: StateKey) -> Result<Rc<StateCode>, VmError> {
    with(vm, |m| m.states.get(&key).cloned())?
        .ok_or_else(|| internal("a state used before it was read"))
}

/// Reads State export `key` (declared by `owner`) and its parents, once: the body, the label table, the state's
/// own functions, and its code declared to the interpreter.
fn load_state(
    vm: &mut Vm,
    key: StateKey,
    owner: ClassId,
    depth: u32,
) -> Result<Rc<StateCode>, VmError> {
    if let Some(done) = with(vm, |m| m.states.get(&key).cloned())? {
        return Ok(done);
    }
    let pkg = vm.defs.packages().shared(key.package);
    let Some(export) = usize::try_from(key.export)
        .ok()
        .filter(|&i| i >= 1)
        .and_then(|i| pkg.exports.get(i - 1))
    else {
        return Err(internal(format!(
            "state export {} is not in {}",
            key.export, pkg.name
        )));
    };
    let export_name = export.name.clone();
    let path = match pkg.path_of(key.export) {
        Ok(p) => format!("{}.{p}", pkg.name),
        Err(e) => return Err(decode_error(&export_name, &e)),
    };
    if depth >= MAX_STATE_DEPTH {
        return Err(decode_text(
            &path,
            &format!("its parent states nest deeper than {MAX_STATE_DEPTH} (or form a cycle)"),
        ));
    }
    let body = read_state_body(&pkg, key.export).map_err(|e| decode_error(&path, &e))?;
    let functions: Vec<String> = vm
        .defs
        .code()
        .key_of(owner)
        .and_then(|k| {
            let info = vm.defs.code().class(k);
            (info.package == key.package)
                .then(|| info.states().values().find(|s| s.export == key.export))
                .flatten()
                .map(|s| s.functions.keys().cloned().collect())
        })
        .unwrap_or_default();
    let parent = if body.super_ref == 0 {
        None
    } else {
        let (p, i, outer) = {
            let (code, store) = vm.defs.code_mut();
            let target = code
                .resolve_ref(store, key.package, body.super_ref)
                .filter(|&(p, i)| code.class_name(store, p, i) == "State");
            let Some((p, i)) = target else {
                return Err(decode_text(
                    &path,
                    "its parent does not resolve to a State export",
                ));
            };
            let outer = usize::try_from(i)
                .ok()
                .and_then(|i| store.get(p).exports.get(i.wrapping_sub(1)))
                .map_or(0, |e| e.outer);
            (p, i, outer)
        };
        let Some(parent_owner) = crate::interp::class_at(vm, p, outer, "state owner")? else {
            return Err(decode_text(&path, "its parent state's class does not load"));
        };
        let parent = StateKey { package: p, export: i };
        load_state(vm, parent, parent_owner, depth + 1)?;
        Some(parent)
    };
    let mut labels = Vec::new();
    let mut code = None;
    if body.script_size != 0 {
        let info = FunctionInfo {
            index: key.export,
            name: export_name.clone(),
            memory_size: body.memory_size,
            script_offset: body.script_offset,
            script_size: body.script_size,
            ..FunctionInfo::default()
        };
        let decoded =
            ow_script::decode::decode(&pkg, &info).map_err(|e| decode_error(&path, &e))?;
        if body.label_table != NO_LABEL_TABLE {
            let table = u32::from(body.label_table)
                .checked_sub(1)
                .and_then(|at| decoded.statement_at.get(&at))
                .and_then(|&i| decoded.statements.get(i))
                .filter(|s| s.op == op::LABEL_TABLE)
                .ok_or_else(|| {
                    decode_text(
                        &path,
                        "its label table offset is not one past a LabelTable token",
                    )
                })?;
            for (label, offset) in &table.labels {
                let at = u32::try_from(*offset)
                    .ok()
                    .and_then(|o| decoded.statement_at.get(&o))
                    .copied()
                    .ok_or_else(|| {
                        decode_text(&path, &format!("its label {label} does not land on a statement"))
                    })?;
                labels.push((vm.space.names.intern(label), at));
            }
        }
        let function_path = format!("{path}.<state code>");
        code = Some(crate::interp::declare_state_code(
            vm,
            key.package,
            owner,
            &function_path,
            info,
        )?);
    }
    let state = Rc::new(StateCode {
        key,
        name: vm.space.names.intern(&export_name),
        path,
        owner,
        parent,
        labels,
        functions,
        flags: body.flags,
        code,
    });
    with(vm, |m| m.states.insert(key, state.clone()))?;
    Ok(state)
}

/// The state and its parents, the state first (all read when the state was).
fn state_chain(vm: &mut Vm, node: Option<StateKey>) -> Result<Vec<Rc<StateCode>>, VmError> {
    let mut out: Vec<Rc<StateCode>> = Vec::new();
    let mut cursor = node;
    while let Some(key) = cursor {
        if out.iter().any(|s| s.key == key) || out.len() >= MAX_STATE_DEPTH as usize {
            break;
        }
        let s = loaded(vm, key)?;
        cursor = s.parent;
        out.push(s);
    }
    Ok(out)
}

/// The probes the class chain defines a function for.
fn class_probes(vm: &mut Vm, class: ClassId) -> Result<u32, VmError> {
    let mut mask = 0;
    for (name, id) in PROBES {
        if vm.find_method(class, name, None)?.is_some() {
            mask |= 1 << (id - 300);
        }
    }
    Ok(mask)
}

/// The probe mask of an object of `class` in `node`: the probes the class chain or the state chain defines.
fn mask_for(vm: &mut Vm, class: ClassId, node: Option<StateKey>) -> Result<u32, VmError> {
    let mut mask = class_probes(vm, class)?;
    for s in state_chain(vm, node)? {
        for (name, id) in PROBES {
            if s.functions.iter().any(|f| f.eq_ignore_ascii_case(name)) {
                mask |= 1 << (id - 300);
            }
        }
    }
    Ok(mask)
}

// ---------------------------------------------------------------------------------------------------------------
// Frames
// ---------------------------------------------------------------------------------------------------------------

fn ensure_frame(vm: &mut Vm, o: ObjRef) -> Result<(), VmError> {
    if with(vm, |m| m.frames.contains_key(&o))? {
        return Ok(());
    }
    let (class, named) = {
        let object = vm.space.heap.get(o)?;
        (object.class, object.state)
    };
    // A state name set before the frame existed (not by this module) is resolved; an undeclared one is dropped.
    let node = match named {
        Some(n) => node_for(vm, class, n)?,
        None => None,
    };
    let probes = mask_for(vm, class, node)?;
    let name = match node {
        Some(k) => Some(loaded(vm, k)?.name),
        None => None,
    };
    vm.space.heap.get_mut(o)?.state = name;
    vm.space.heap.note_write();
    with(vm, |m| {
        m.frames.entry(o).or_insert(StateFrame {
            node,
            code: None,
            latent: None,
            probes,
            stack: Vec::new(),
            in_end_state: false,
            changes: 0,
            moved: false,
        });
    })
}

/// Runs `f` on the object's frame, made first if it has none.
fn frame<R>(vm: &mut Vm, o: ObjRef, f: impl FnOnce(&mut StateFrame) -> R) -> Result<R, VmError> {
    ensure_frame(vm, o)?;
    with(vm, |m| m.frames.get_mut(&o).map(f))?.ok_or_else(|| internal("a state frame vanished"))
}

/// Makes `node` the active state with code position `code`: the latent action cleared, the probe mask rebuilt, the
/// heap's state name set, a state change counted.
fn set_node(
    vm: &mut Vm,
    o: ObjRef,
    node: Option<StateKey>,
    code: Option<CodePos>,
) -> Result<(), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let probes = mask_for(vm, class, node)?;
    let name = match node {
        Some(k) => Some(loaded(vm, k)?.name),
        None => None,
    };
    frame(vm, o, |fr| {
        fr.node = node;
        fr.code = code;
        fr.latent = None;
        fr.probes = probes;
        fr.changes = fr.changes.wrapping_add(1);
        fr.moved = true;
    })?;
    vm.space.heap.get_mut(o)?.state = name;
    vm.space.heap.note_write();
    Ok(())
}

fn changes(vm: &mut Vm, o: ObjRef) -> Result<u64, VmError> {
    frame(vm, o, |fr| fr.changes)
}

/// The function `name` as an event sent to `o` sees it: the active state's own functions, then its parents', then
/// the class chain (the record's function lookup). This is the Off-mode lookup over this module's state frame;
/// [`send_world_event`] also gives the Reference one.
pub fn find_event(vm: &mut Vm, o: ObjRef, name: &str) -> Result<Option<FuncId>, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let node = frame(vm, o, |fr| fr.node)?;
    let lower = name.to_ascii_lowercase();
    for s in state_chain(vm, node)? {
        if s.functions.contains(&lower)
            && let Some(f) = vm.find_method(s.owner, name, Some(s.name))?
        {
            return Ok(Some(f));
        }
    }
    vm.find_method(class, name, None)
}

/// [`find_event`] without loading or writing anything, for a write-free preflight (lane IMPL-MESH-REST, review r1 of
/// #570): the active state's own functions, then its parents', then the class chain, as [`find_event`] walks them,
/// through the states and class code already read. `None` where the answer would need a load or a write: a state
/// not read yet, a class of a chain whose code is not loaded ([`Vm::find_loaded_method`]), or an object with no
/// state frame whose heap names a state (making the frame resolves that name).
pub fn find_loaded_event(vm: &Vm, o: ObjRef, name: &str) -> Result<Option<Option<FuncId>>, VmError> {
    let object = vm.space.heap.get(o)?;
    let class = object.class;
    let machine = vm.service::<StateMachine>();
    let framed = match &machine {
        Some(m) => m
            .try_borrow()
            .map_err(|_| VmError::ServiceBorrowed("StateMachine"))?
            .frames
            .get(&o)
            .map(|fr| fr.node),
        None => None,
    };
    let node = match (framed, object.state) {
        (Some(node), _) => node,
        (None, None) => None,
        (None, Some(_)) => return Ok(None),
    };
    let lower = name.to_ascii_lowercase();
    let mut seen: Vec<StateKey> = Vec::new();
    let mut cursor = node;
    while let Some(key) = cursor {
        if seen.contains(&key) || seen.len() >= MAX_STATE_DEPTH as usize {
            break;
        }
        seen.push(key);
        let state_entry = match &machine {
            Some(m) => m
                .try_borrow()
                .map_err(|_| VmError::ServiceBorrowed("StateMachine"))?
                .states
                .get(&key)
                .cloned(),
            None => None,
        };
        let Some(s) = state_entry else {
            return Ok(None);
        };
        if s.functions.contains(&lower) {
            match vm.find_loaded_method(s.owner, name, Some(s.name)) {
                None => return Ok(None),
                Some(Some(f)) => return Ok(Some(Some(f))),
                Some(None) => {}
            }
        }
        cursor = s.parent;
    }
    Ok(vm.find_loaded_method(class, name, None))
}

/// Sends event `name` to `o` with `args` for the world (the destroy sequence, the actor tick); whether it was sent.
/// Outside `ParityMode::Reference` it goes through [`find_event`] and, for a probe event (ids `300..=331`), the
/// frame's mask. Under Reference it is the C++ lookup by the heap's state name, with no mask. A missing event is
/// silent (`false`).
pub fn send_world_event(
    vm: &mut Vm,
    o: ObjRef,
    name: &str,
    args: Vec<Value>,
) -> Result<bool, VmError> {
    if vm.parity == ParityMode::Reference {
        let (class, state) = {
            let object = vm.space.heap.get(o)?;
            (object.class, object.state)
        };
        let Some(f) = vm.find_method(class, name, state)? else {
            return Ok(false);
        };
        vm.call(f, Some(o), args)?;
        return Ok(true);
    }
    send_event(vm, o, name, args, probe(name))
}

/// Sends event `name` to `o` with `args`, if the object defines it and, for a probe event (`gate`), its frame's mask
/// has the probe's bit; whether it was sent. A missing event is silent.
fn send_event(
    vm: &mut Vm,
    o: ObjRef,
    name: &str,
    args: Vec<Value>,
    gate: Option<u32>,
) -> Result<bool, VmError> {
    if let Some(bit) = gate
        && frame(vm, o, |fr| fr.probes & bit)? == 0
    {
        return Ok(false);
    }
    let Some(f) = find_event(vm, o, name)? else {
        return Ok(false);
    };
    vm.call(f, Some(o), args)?;
    Ok(true)
}

/// The position of label `label` in the code of `node` or of its parents.
fn find_label(
    vm: &mut Vm,
    node: Option<StateKey>,
    label: NameId,
) -> Result<Option<CodePos>, VmError> {
    for s in state_chain(vm, node)? {
        if let Some(&(_, pc)) = s.labels.iter().find(|(n, _)| *n == label) {
            return Ok(Some(CodePos { state: s.key, pc }));
        }
    }
    Ok(None)
}

/// Applies a `GotoState` or `PushState` label: state code resumes there on the next step. A label not found leaves
/// no code to run (silent for the default `Begin`, logged with the record's text for an explicit one; that the code
/// position is cleared is this port's reading, UNVERIFIED). The latent action is cleared (UNVERIFIED).
fn apply_label(
    vm: &mut Vm,
    o: ObjRef,
    label: NameId,
    explicit: bool,
    what: &str,
) -> Result<(), VmError> {
    let node = frame(vm, o, |fr| fr.node)?;
    let found = find_label(vm, node, label)?;
    frame(vm, o, |fr| {
        fr.code = found;
        fr.latent = None;
        fr.moved = true;
    })?;
    if found.is_none() && explicit {
        let state = match node {
            Some(k) => {
                let name = loaded(vm, k)?.name;
                vm.space.names.text(name).into_owned()
            }
            None => "None".to_string(),
        };
        let label = vm.space.names.text(label).into_owned();
        vm.log
            .push(format!("{what} ({state} {label}): Label not found"));
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------
// GotoState, PushState, PopState
// ---------------------------------------------------------------------------------------------------------------

/// What the state change routine reports (the record's 0, 1 and 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Change {
    /// 0: the new state is none.
    NoState,
    /// 1: changed.
    Done,
    /// 2: script changed state again during `EndState` or `BeginState`; that change stands.
    Superseded,
}

/// `Object.GotoState(NewState, Label, bForceEvents, bKeepStack)` outside `ParityMode::Reference`
/// (NATIVE_ENGINE_CORE.md, "Object.GotoState"); `natives_core.rs` calls it.
pub(crate) fn goto_state_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let Some(this) = c.this else {
        return Ok(Value::None);
    };
    let requested = if c.has(0) {
        Some(name_arg(c, 0)?)
    } else {
        None
    };
    let label = if c.has(1) {
        name_arg(c, 1)?
    } else {
        NameId::NONE
    };
    let force = c.has(2) && c.arg(2)?.truth(&c.vm.space.names);
    let keep = c.has(3) && c.arg(3)?.truth(&c.vm.space.names);
    goto_state(c.vm, this, requested, label, force, keep)?;
    Ok(Value::None)
}

/// `GotoState` on `o`: `requested` `None` is an omitted `NewState` (stay in the current state); `label`
/// `NameId::NONE` is the default `Begin`.
fn goto_state(
    vm: &mut Vm,
    o: ObjRef,
    requested: Option<NameId>,
    label: NameId,
    force: bool,
    keep_stack: bool,
) -> Result<(), VmError> {
    // Off: `Auto`'s refusals come before any write, so it is resolved before the frame is made (lane IMPL-AUTO-STATE).
    if vm.parity == ParityMode::Off
        && let Some(t) = requested
        && is_auto(vm, t)
    {
        let class = vm.space.heap.get(o)?.class;
        auto_state(vm, class)?;
    }
    ensure_frame(vm, o)?;
    let current = vm.space.heap.get(o)?.state.unwrap_or(NameId::NONE);
    let target = requested.unwrap_or(current);
    let explicit = label != NameId::NONE;
    let label = if explicit { label } else { begin(vm) };
    // The same state, not forced: no events, only the label.
    if target == current && !force {
        return apply_label(vm, o, label, explicit, "GotoState");
    }
    match change_state(vm, o, target, force, keep_stack)? {
        Change::Done => apply_label(vm, o, label, explicit, "GotoState"),
        Change::Superseded => Ok(()),
        Change::NoState => {
            // None and Auto are silent; another name was not found. The wording is this port's: the record says
            // only "a not-found style warning".
            if target != NameId::NONE && !is_auto(vm, target) {
                let class = vm.space.heap.get(o)?.class;
                let text = vm.space.names.text(target).into_owned();
                let line = format!(
                    "GotoState ({text}): state not found in {}",
                    class_text(vm, class)
                );
                vm.log.push(line);
            }
            Ok(())
        }
    }
}

/// The auto bit of the state flags (`NATIVE_AUTO_STATE.md` section 1, `NATIVE_VM_STATES_GAPS.md` section 2:
/// value 2; UNVERIFIED in the running game).
pub const STATE_AUTO: u16 = 2;
/// The simulated bit of the state flags (`NATIVE_VM_STATES_GAPS.md` section 3: value 4, allows non-authority
/// actors with `Role < 3` to run state code and latent polls; UNVERIFIED in the running game).
pub const STATE_SIMULATED: u16 = 4;

/// Orders `declared` `State` exports of one class in engine field-list order (`first_child` through `next_field`
/// when `first_child != 0`, handling `Function`'s hidden-local header prefix and guarding cycles), falling back to
/// descending export-index order when `first_child == 0` (`NATIVE_VM_STATES_GAPS.md` section 2; UNVERIFIED).
fn class_states_in_order(
    pkg: &Package,
    first_child: i32,
    declared: &[i32],
) -> Result<Vec<i32>, VmError> {
    if declared.len() <= 1 {
        return Ok(declared.to_vec());
    }
    if first_child == 0 {
        let mut out = declared.to_vec();
        out.sort_unstable_by(|a, b| b.cmp(a));
        return Ok(out);
    }
    let mut out = Vec::with_capacity(declared.len());
    let mut seen = FixedHashSet::default();
    let mut cur = first_child;
    let max_steps = pkg.exports.len();
    while cur > 0 && seen.len() < max_steps && seen.insert(cur) {
        if declared.contains(&cur) {
            out.push(cur);
        }
        cur = read_next_field(pkg, cur)
            .map_err(|e| decode_error(&format!("{}:{cur}", pkg.name), &e))?;
    }
    if out.len() < declared.len() {
        let mut rest: Vec<i32> = declared
            .iter()
            .copied()
            .filter(|e| !out.contains(e))
            .collect();
        rest.sort_unstable_by(|a, b| b.cmp(a));
        out.extend(rest);
    }
    Ok(out)
}

/// Total `GotoState('Auto')` resolution in `ParityMode::Off` (`NATIVE_VM_STATES_GAPS.md` section 2; UNVERIFIED in
/// the running game):
/// - Inspect the object's most-derived class first. If it has a package export, decode its class state part (a
///   malformed class body returns `VmError::Decode` write-free). If its own state flags contain [`STATE_AUTO`],
///   immediately return `Ok(None)` without walking child or inherited states. A synthetic runtime class without a
///   package export treats its own auto flag as clear.
/// - Otherwise walk the inheritance chain from most-derived to root, visiting each class's own declared `State`
///   exports in engine field-list order (`first_child` through `next_field`, or descending export-index order when
///   `first_child == 0`), and return the first `State` export whose flags contain [`STATE_AUTO`].
/// - If no class in the chain declares an auto state, return `Ok(None)` silently.
fn auto_state(vm: &mut Vm, class: ClassId) -> Result<Option<StateKey>, VmError> {
    // Loads the chain's code, so its states are listed.
    let auto = vm.space.names.intern("Auto");
    vm.class_declares_state(class, auto)?;
    let mut own_first_child = 0;
    if let Some((package, export)) = vm.defs.code().key_of(class).map(|k| {
        let info = vm.defs.code().class(k);
        (info.package, info.export)
    }) {
        let pkg = vm.defs.packages().shared(package);
        let body = read_class_state_part(&pkg, export)
            .map_err(|e| decode_error(&format!("{}:{export}", pkg.name), &e))?;
        if body.flags & STATE_AUTO != 0 {
            return Ok(None);
        }
        own_first_child = body.first_child;
    }
    for c in chain(vm, class) {
        let Some((package, class_export, states)) = vm.defs.code().key_of(c).map(|k| {
            let info = vm.defs.code().class(k);
            let states: Vec<i32> = info.states().values().map(|s| s.export).collect();
            (info.package, info.export, states)
        }) else {
            continue;
        };
        if states.is_empty() {
            continue;
        }
        let pkg = vm.defs.packages().shared(package);
        let first_child = if states.len() <= 1 {
            0
        } else if c == class {
            own_first_child
        } else {
            read_class_state_part(&pkg, class_export)
                .ok()
                .map_or(0, |b| b.first_child)
        };
        let ordered = class_states_in_order(&pkg, first_child, &states)?;
        for export in ordered {
            let body = read_state_body(&pkg, export)
                .map_err(|e| decode_error(&format!("{}:{export}", pkg.name), &e))?;
            if body.flags & STATE_AUTO != 0 {
                let key = StateKey { package, export };
                load_state(vm, key, c, 0)?;
                return Ok(Some(key));
            }
        }
    }
    Ok(None)
}

/// The state change routine (the record's steps 1 to 7; every object has a frame here, so step 1 never fails).
fn change_state(
    vm: &mut Vm,
    o: ObjRef,
    target: NameId,
    force: bool,
    keep_stack: bool,
) -> Result<Change, VmError> {
    // 2. Resolve the target. An unknown name falls back to the class (no state) and the name to None.
    let class = vm.space.heap.get(o)?.class;
    let new_node = if is_auto(vm, target) {
        auto_state(vm, class)?
    } else {
        node_for(vm, class, target)?
    };
    let new_name = match new_node {
        Some(k) => loaded(vm, k)?.name,
        None => NameId::NONE,
    };
    // 3. Unless bKeepStack, every pushed state is popped (PoppedState each, when there is an active state).
    if !keep_stack {
        let mut popped = 0u32;
        while !frame(vm, o, |fr| fr.stack.is_empty())? {
            if popped >= MAX_STATE_DEPTH {
                return Err(internal(format!(
                    "GotoState popped more than {MAX_STATE_DEPTH} states without emptying the stack"
                )));
            }
            popped += 1;
            pop_one(vm, o, true)?;
        }
    }
    // 4. EndState(new name) on the old state, probe-gated, not from inside another EndState.
    let old_name = vm.space.heap.get(o)?.state.unwrap_or(NameId::NONE);
    let before = changes(vm, o)?;
    let in_end = frame(vm, o, |fr| fr.in_end_state)?;
    if (force || (old_name != NameId::NONE && new_name != old_name)) && !in_end {
        frame(vm, o, |fr| fr.in_end_state = true)?;
        let sent = send_event(
            vm,
            o,
            "EndState",
            vec![Value::Name(new_name)],
            Some(END_STATE_BIT),
        );
        frame(vm, o, |fr| fr.in_end_state = false)?;
        sent?;
        if changes(vm, o)? != before {
            return Ok(Change::Superseded);
        }
    }
    // 5. The switch.
    set_node(vm, o, new_node, None)?;
    let switched = changes(vm, o)?;
    // 6. BeginState(old name), unless not forced and the new state is none.
    if !force && new_name == NameId::NONE {
        return Ok(Change::NoState);
    }
    if new_name != old_name || force {
        send_event(
            vm,
            o,
            "BeginState",
            vec![Value::Name(old_name)],
            Some(BEGIN_STATE_BIT),
        )?;
        if changes(vm, o)? != switched {
            return Ok(Change::Superseded);
        }
    }
    // 7.
    Ok(if new_name == NameId::NONE {
        Change::NoState
    } else {
        Change::Done
    })
}

/// Pops the top pushed state: `PoppedState()` to the leaving state, the entry restored (state and code position),
/// then `ContinuedState()` to the resumed one. Inside `GotoState`'s clear (`in_goto`) `PoppedState` is sent only
/// when there is an active state and `ContinuedState` is not sent; that the clear restores each entry as the pop
/// routine does is this port's reading of the record's "popping every pushed state" (UNVERIFIED).
fn pop_one(vm: &mut Vm, o: ObjRef, in_goto: bool) -> Result<(), VmError> {
    let node = frame(vm, o, |fr| fr.node)?;
    if !in_goto || node.is_some() {
        send_event(vm, o, "PoppedState", Vec::new(), None)?;
    }
    // The event may itself have popped.
    let Some(top) = frame(vm, o, |fr| fr.stack.pop())? else {
        return Ok(());
    };
    set_node(vm, o, top.node, top.code)?;
    if !in_goto {
        send_event(vm, o, "ContinuedState", Vec::new(), None)?;
    }
    Ok(())
}

/// `Object.PushState(NewState, NewLabel)` (outside Reference only; Reference keeps it unbound, as the C++).
fn push_state_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let Some(this) = c.this else {
        return Ok(Value::None);
    };
    let target = name_arg(c, 0)?;
    let label = if c.has(1) {
        name_arg(c, 1)?
    } else {
        NameId::NONE
    };
    push_state(c.vm, this, target, label)?;
    Ok(Value::None)
}

fn push_state(vm: &mut Vm, o: ObjRef, target: NameId, label: NameId) -> Result<(), VmError> {
    ensure_frame(vm, o)?;
    let class = vm.space.heap.get(o)?.class;
    let Some(node) = node_for(vm, class, target)? else {
        // Own wording: the record says only that a resolvable state is needed.
        let text = vm.space.names.text(target).into_owned();
        let line = format!("PushState ({text}): state not found in {}", class_text(vm, class));
        vm.log.push(line);
        return Ok(());
    };
    let (current, on_stack) = frame(vm, o, |fr| {
        (fr.node, fr.stack.iter().any(|p| p.node == Some(node)))
    })?;
    // The record: "if the new state is not the current one: ... then jump to the label". That a push of the current
    // state does nothing at all, the label jump included, is this port's reading of that sentence (UNVERIFIED).
    if on_stack || current == Some(node) {
        return Ok(());
    }
    send_event(vm, o, "PausedState", Vec::new(), None)?;
    // When state code runs the PushState, its position is already the statement after it (or patched at `end_foreach`
    // when inside a `foreach`).
    frame(vm, o, |fr| {
        let entry = Pushed {
            node: fr.node,
            code: fr.code,
        };
        fr.stack.push(entry);
    })?;
    set_node(vm, o, Some(node), None)?;
    let switched = changes(vm, o)?;
    send_event(vm, o, "PushedState", Vec::new(), None)?;
    if changes(vm, o)? != switched {
        return Ok(());
    }
    let explicit = label != NameId::NONE;
    let label = if explicit { label } else { begin(vm) };
    apply_label(vm, o, label, explicit, "PushState")
}

/// `Object.PopState(bPopAll)` (outside Reference only).
fn pop_state_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let Some(this) = c.this else {
        return Ok(Value::None);
    };
    let all = c.has(0) && c.arg(0)?.truth(&c.vm.space.names);
    let mut popped = 0u32;
    loop {
        if frame(c.vm, this, |fr| fr.stack.is_empty())? {
            break;
        }
        if popped >= MAX_STATE_DEPTH {
            return Err(internal(format!(
                "PopState popped more than {MAX_STATE_DEPTH} states without emptying the stack"
            )));
        }
        popped += 1;
        pop_one(c.vm, this, false)?;
        if !all {
            break;
        }
    }
    Ok(Value::None)
}

// ---------------------------------------------------------------------------------------------------------------
// IsInState, Enable, Disable, probes
// ---------------------------------------------------------------------------------------------------------------

/// Strictly load-free, write-free `IsInState(test_name)` query over the object's active state and its parent chain:
/// - `Ok(Some(true))`: `o` is in `test_name` or a state derived from `test_name` (any case).
/// - `Ok(Some(false))`: `o` has no active state, or its active state chain is completely resolved and does not
///   include `test_name` (or the world has no package state metadata and the direct state name does not match).
/// - `Ok(None)`: `o` has a non-matching state name in a package-backed world whose state export or parent chain is
///   not yet loaded into the VM's state machine (caller should refuse write-free with `NotRead` rather than guess).
pub fn is_in_state_load_free(vm: &Vm, o: ObjRef, test_name: &str) -> Result<Option<bool>, VmError> {
    let entry = vm.space.heap.get(o)?;
    let class = entry.class;
    let Some(state_name) = entry.state else {
        return Ok(Some(false));
    };
    if state_name == NameId::NONE {
        return Ok(Some(false));
    }
    let Some(state_text) = vm.space.names.get(state_name) else {
        return Err(internal(format!("unknown state NameId {state_name:?}")));
    };
    if state_text.eq_ignore_ascii_case(test_name) {
        return Ok(Some(true));
    }

    let walk_cached = |m: &StateMachine, start: StateKey| -> Option<bool> {
        let mut seen = Vec::new();
        let mut cursor = Some(start);
        while let Some(k) = cursor {
            if seen.contains(&k) || seen.len() >= MAX_STATE_DEPTH as usize {
                return Some(false);
            }
            seen.push(k);
            let s = m.states.get(&k)?;
            if vm
                .space
                .names
                .get(s.name)
                .is_some_and(|n| n.eq_ignore_ascii_case(test_name))
            {
                return Some(true);
            }
            cursor = s.parent;
        }
        Some(false)
    };

    let m_service = vm.service::<StateMachine>();
    if let Some(ref svc) = m_service {
        let m = svc
            .try_borrow()
            .map_err(|_| VmError::ServiceBorrowed("ow_vm::states::StateMachine"))?;
        if let Some(fr) = m.frames.get(&o)
            && let Some(node) = fr.node
            && m.states.get(&node).is_some_and(|s| s.name == state_name)
        {
            return Ok(walk_cached(&m, node));
        }
    }

    if vm.defs.code().classes().next().is_none() {
        return Ok(Some(false));
    }

    let lower = state_text.to_ascii_lowercase();
    for c in chain(vm, class) {
        let Some(ckey) = vm.defs.code().key_of(c) else {
            continue;
        };
        let info = vm.defs.code().class(ckey);
        if let Some(s) = info.states().get(&lower) {
            let key = StateKey {
                package: info.package,
                export: s.export,
            };
            if let Some(ref svc) = m_service {
                let m = svc
                    .try_borrow()
                    .map_err(|_| VmError::ServiceBorrowed("ow_vm::states::StateMachine"))?;
                return Ok(walk_cached(&m, key));
            }
            return Ok(None);
        }
    }

    Ok(Some(false))
}

/// `Object.IsInState(TestState, bTestStateStack)` outside Reference: the active state or one of its parents, or
/// with `bTestStateStack` a pushed state. The frame is made first, as the other state natives do.
pub(crate) fn is_in_state_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let Some(this) = c.this else {
        return Ok(Value::Bool(false));
    };
    let test = name_arg(c, 0)?;
    let stack = c.has(1) && c.arg(1)?.truth(&c.vm.space.names);
    let vm = &mut *c.vm;
    // As GotoState, PushState, Enable and Disable do: a state name set before the frame existed is resolved first,
    // so IsInState and GetStateName agree whatever the order of the calls.
    ensure_frame(vm, this)?;
    let Some((node, pushed)) = with(vm, |m| {
        m.frames.get(&this).map(|fr| {
            let pushed: Vec<StateKey> = fr.stack.iter().filter_map(|p| p.node).collect();
            (fr.node, pushed)
        })
    })?
    else {
        return Ok(Value::Bool(false));
    };
    if state_chain(vm, node)?.iter().any(|s| s.name == test) {
        return Ok(Value::Bool(true));
    }
    if stack {
        for key in pushed {
            if loaded(vm, key)?.name == test {
                return Ok(Value::Bool(true));
            }
        }
    }
    Ok(Value::Bool(false))
}

/// `Object.Enable(ProbeFunc)` (`on`) and `Object.Disable(ProbeFunc)` outside Reference: set or clear the probe's
/// bit (all 32 probe ids `300..=331`; `All` has no wildcard behavior); `Enable` only when the class or the active
/// state defines the function. Another name is logged with the record's text.
pub(crate) fn enable_native(c: &mut NativeCall<'_>, on: bool) -> Result<Value, VmError> {
    let name = name_arg(c, 0)?;
    let text = c.vm.space.names.text(name).into_owned();
    let Some(this) = c.this else {
        return Ok(Value::None);
    };
    match probe(&text) {
        None => {
            let what = if on { "Enable" } else { "Disable" };
            c.vm
                .log
                .push(format!("{what}: '{text}' is not a probe function"));
            Ok(Value::None)
        }
        Some(bit) => {
            let vm = &mut *c.vm;
            if on {
                let class = vm.space.heap.get(this)?.class;
                let node = frame(vm, this, |fr| fr.node)?;
                let implemented = mask_for(vm, class, node)?;
                frame(vm, this, |fr| fr.probes |= bit & implemented)?;
            } else {
                frame(vm, this, |fr| fr.probes &= !bit)?;
            }
            Ok(Value::None)
        }
    }
}

/// Whether the engine sends event `name` to `object` now (the record's probe rule, for the world's events such as
/// `Tick` and `Touch`): a probe (ids `300..=331`) only when the object has no state frame or its mask has the bit;
/// any other event always. Under `ParityMode::Reference` always (the C++ has no probe mask).
pub fn probe_enabled(vm: &mut Vm, object: ObjRef, name: &str) -> Result<bool, VmError> {
    if vm.parity == ParityMode::Reference {
        return Ok(true);
    }
    match probe(name) {
        None => Ok(true),
        Some(bit) => {
            let bits = with(vm, |m| m.frames.get(&object).map(|fr| fr.probes & bit))?;
            Ok(bits.is_none_or(|b| b != 0))
        }
    }
}

/// Drops `object`'s state frame. Every path that frees objects should call it (the world's destroy, and the sweep's
/// `release_unreferenced`): a frame kept for a freed handle is never read again, but it holds memory.
pub fn forget(vm: &mut Vm, object: ObjRef) -> Result<(), VmError> {
    with(vm, |m| {
        m.frames.remove(&object);
    })
}

/// A name argument: a name, the text of a string (interned), or none for an omitted one.
fn name_arg(c: &mut NativeCall<'_>, i: usize) -> Result<NameId, VmError> {
    let value = c.arg(i)?.clone();
    match value {
        Value::Name(n) => Ok(n),
        Value::Str(s) => Ok(c.vm.space.names.intern(&s)),
        Value::None => Ok(NameId::NONE),
        _ => Err(VmError::BadArgument {
            function: c.vm.function_path(c.function),
            index: i,
            reason: "expected a name",
        }),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// State code
// ---------------------------------------------------------------------------------------------------------------

/// One state-code step of `object` with the tick's `delta` (the record's "State-code step" and
/// `NATIVE_VM_STATES_GAPS.md` section 3; the world calls it as step 2 of the actor tick). Nothing without a frame
/// or code, when the object is destroyed (`destroyed` or `bDeleteMe`), or when an actor has `Role < 3` and its
/// active state lacks [`STATE_SIMULATED`] (checked once at entry before latent polling). A pending latent action is
/// polled first and, still pending, ends the step. Then state code runs until it ends, a latent call yields, or the
/// state changes more than [`MAX_STATE_RESTARTS`] times. Under `ParityMode::Reference` nothing runs (the C++ runs
/// no state code).
///
/// Each run is a call through `Vm::call`: from the top level it gets a fresh step budget, and it shows in a call
/// trace and the census as `<state path>.<state code>`.
pub fn process_state(vm: &mut Vm, object: ObjRef, delta: f32) -> Result<(), VmError> {
    step(vm, object, delta, StepRule { restarts: MAX_STATE_RESTARTS, gate: None })
}

/// One action-sequence state step of `action` with `delta` (`NATIVE_AI_MOVEMENT.md`, "The action-sequence state
/// step", and `NATIVE_VM_STATES_GAPS.md` section 3; lane W7-AI part 3, decision 2026-11-19-16): as [`process_state`],
/// with no `Role` check, the fifth state change in one step ending it ([`MAX_ACTION_SEQUENCE_RESTARTS`] restarts),
/// and code (and latent polling) gated on `bInitialized` being true and `bDoWorkFinished` (when declared) being
/// false (checked at entry, before each run, and after each top-level statement). The note's guard (more than a
/// million statements in one step clears the code and ends the step) is not that rule here: the VM's per-run step
/// budget stands in for it, stricter, and ends the run with a step-limit error instead. The parent notice when the
/// code runs out is the caller's. UNVERIFIED in the running game.
pub fn process_action_sequence(vm: &mut Vm, action: ObjRef, delta: f32) -> Result<(), VmError> {
    let class = vm.space.heap.get(action)?.class;
    let initialized = vm.space.prop(class, "bInitialized").ok_or_else(|| VmError::Script {
        function: "action-sequence state step".to_string(),
        message: "the object declares no bInitialized (not an action sequence)".to_string(),
    })?;
    let finished = vm.space.prop(class, "bDoWorkFinished");
    if vm.parity != ParityMode::Reference {
        require_scalar_bool(vm, initialized, "action-sequence bInitialized")?;
        if let Some(fin) = finished {
            require_scalar_bool(vm, fin, "action-sequence bDoWorkFinished")?;
        }
    }
    step(
        vm,
        action,
        delta,
        StepRule {
            restarts: MAX_ACTION_SEQUENCE_RESTARTS,
            gate: Some(ActionGate {
                initialized,
                finished,
            }),
        },
    )
}

fn require_scalar_bool(vm: &Vm, prop: PropId, label: &str) -> Result<(), VmError> {
    let is_scalar_bool = vm
        .space
        .classes
        .decl(prop)
        .is_some_and(|decl| matches!(decl.kind, PropKind::Bool) && decl.array_dim == 1);
    if !is_scalar_bool {
        return Err(internal(&format!("{label} property is not a scalar bool")));
    }
    Ok(())
}

fn require_not_skipped(vm: &Vm, o: ObjRef, prop: PropId, label: &str) -> Result<(), VmError> {
    if vm.defs.is_skipped_or_inherited(&vm.space, o, prop) {
        return Err(NotYet::not_read(
            format!("ow_vm::states: {label} was skipped on decode (tainted default)"),
            "docs/verification/NATIVE_VM_STATES_GAPS.md",
        )
        .into());
    }
    Ok(())
}

/// Whether `o` is destroyed or marked `bDeleteMe`.
fn is_destroyed(vm: &Vm, o: ObjRef) -> Result<bool, VmError> {
    let obj = vm.space.heap.get(o)?;
    if obj.destroyed {
        return Ok(true);
    }
    if let Some(p) = vm.space.prop(obj.class, "bDeleteMe") {
        require_scalar_bool(vm, p, "actor bDeleteMe")?;
        require_not_skipped(vm, o, p, "actor bDeleteMe")?;
        if matches!(vm.space.read(o, PropAddr::scalar(p))?, Value::Bool(true)) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether `o`'s action-sequence gate flags are open (no gate: always).
fn gate_open(vm: &Vm, o: ObjRef, gate: Option<ActionGate>) -> Result<bool, VmError> {
    let Some(g) = gate else {
        return Ok(true);
    };
    require_not_skipped(vm, o, g.initialized, "action-sequence bInitialized")?;
    if !matches!(vm.space.read(o, PropAddr::scalar(g.initialized))?, Value::Bool(true)) {
        return Ok(false);
    }
    if let Some(fin) = g.finished {
        require_not_skipped(vm, o, fin, "action-sequence bDoWorkFinished")?;
        if matches!(vm.space.read(o, PropAddr::scalar(fin))?, Value::Bool(true)) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether `o` still has state code to run (a code position).
pub fn has_state_code(vm: &mut Vm, o: ObjRef) -> Result<bool, VmError> {
    with(vm, |m| m.frames.get(&o).is_some_and(|fr| fr.code.is_some()))
}

fn step(vm: &mut Vm, object: ObjRef, delta: f32, rule: StepRule) -> Result<(), VmError> {
    if vm.parity == ParityMode::Reference || is_destroyed(vm, object)? {
        return Ok(());
    }
    let Some((node, code)) = with(vm, |m| m.frames.get(&object).map(|fr| (fr.node, fr.code)))? else {
        return Ok(());
    };
    if code.is_none() {
        return Ok(());
    }
    if rule.gate.is_none() && !authority_allows_step(vm, object, node)? {
        return Ok(());
    }
    if !gate_open(vm, object, rule.gate)? {
        return Ok(());
    }
    if crate::latent::poll(vm, object, delta)? {
        return Ok(());
    }
    let mut restarts = 0;
    for _ in 0..MAX_RUNS_PER_STEP {
        if is_destroyed(vm, object)? || !gate_open(vm, object, rule.gate)? {
            return Ok(());
        }
        let next = with(vm, |m| {
            m.frames.get_mut(&object).and_then(|fr| {
                fr.moved = false;
                fr.code.map(|c| (c, fr.changes, fr.stack.len()))
            })
        })?;
        let Some((pos, before, stack_len)) = next else {
            return Ok(());
        };
        let Some(function) = loaded(vm, pos.state)?.code else {
            frame(vm, object, |fr| fr.code = None)?;
            return Ok(());
        };
        with(vm, |m| {
            m.running.push(Running {
                object,
                state: pos.state,
                stop: None,
                orig_stack_len: stack_len,
                orig_code: Some(pos),
                gate: rule.gate,
            })
        })?;
        let ran = vm.call(function, Some(object), Vec::new());
        let stop = with(vm, |m| m.running.pop().and_then(|r| r.stop))?;
        ran?;
        match stop {
            Some(Stop::Latent | Stop::Gated) => return Ok(()),
            Some(Stop::Moved) => {
                if latent_pending(vm, object)? {
                    return Ok(());
                }
                if changes(vm, object)? != before {
                    if restarts == rule.restarts {
                        return Ok(());
                    }
                    restarts += 1;
                }
            }
            None => {
                let (moved, latent) = with(vm, |m| {
                    m.frames
                        .get(&object)
                        .map_or((false, false), |fr| (fr.moved, fr.latent.is_some()))
                })?;
                if !moved && !latent {
                    frame(vm, object, |fr| fr.code = None)?;
                    return Ok(());
                }
                if latent {
                    return Ok(());
                }
                if changes(vm, object)? != before {
                    if restarts == rule.restarts {
                        return Ok(());
                    }
                    restarts += 1;
                }
            }
        }
    }
    let at = with(vm, |m| m.frames.get(&object).and_then(|fr| fr.code))?;
    let state = match at {
        Some(pos) => loaded(vm, pos.state)?.path.clone(),
        None => "?".to_string(),
    };
    Err(internal(format!(
        "the state code of {state} ran {MAX_RUNS_PER_STEP} times in one step without a latent call (a Rust-only \
         bound)"
    )))
}

/// Authority and simulated-state entry gate for `Actor.ProcessState` (`NATIVE_VM_STATES_GAPS.md` section 3;
/// UNVERIFIED in the running game):
/// - Objects declaring no `Role` property bypass this gate (`true`).
/// - A `Role` property that is not a scalar byte fails write-free with a data error (`VmError::Script`).
/// - `Role >= 3` (`ROLE_Authority`) allows execution (`true`).
/// - `Role < 3` (`ROLE_None`, `ROLE_SimulatedProxy`, `ROLE_AutonomousProxy`) allows execution only when the active
///   state node carries [`STATE_SIMULATED`] (`4`); otherwise returns `false` (silent no-op).
fn authority_allows_step(vm: &mut Vm, o: ObjRef, node: Option<StateKey>) -> Result<bool, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let Some(role) = vm.space.prop(class, "Role") else {
        return Ok(true);
    };
    let is_scalar_byte = vm
        .space
        .classes
        .decl(role)
        .is_some_and(|decl| matches!(decl.kind, PropKind::Byte { .. }) && decl.array_dim == 1);
    if !is_scalar_byte {
        return Err(internal("actor Role property is not a scalar byte"));
    }
    require_not_skipped(vm, o, role, "actor Role")?;
    let role_byte = match vm.space.read(o, PropAddr::scalar(role))? {
        Value::Byte(b) => *b,
        _ => return Err(internal("actor Role value is not a byte")),
    };
    if role_byte >= 3 {
        return Ok(true);
    }
    let Some(key) = node else {
        return Ok(false);
    };
    Ok(loaded(vm, key)?.flags & STATE_SIMULATED != 0)
}

/// The interpreter's seam: the statement `o`'s state code starts at (its frame's code position).
pub(crate) fn resume_at(vm: &mut Vm, o: ObjRef) -> Result<usize, VmError> {
    with(vm, |m| {
        let running = m.running.last().filter(|r| r.object == o)?;
        let pos = m.frames.get(&o)?.code?;
        (pos.state == running.state).then_some(pos.pc)
    })?
    .ok_or_else(|| internal("state code started without a code position"))
}

/// The interpreter's seam: statement `pc` of `o`'s state code is about to run. Outside a `foreach` (`no_loop`
/// true), records the current push-stack length and advances the frame's code position to `pc + 1` (where a latent
/// call resumes, and what a `PushState` saves). Inside a `foreach` (`no_loop` false), leaves both untouched until
/// the outermost `IteratorPop` calls [`end_foreach`] (`NATIVE_VM_STATES_GAPS.md` section 4; UNVERIFIED).
pub(crate) fn at_statement(vm: &mut Vm, o: ObjRef, pc: usize, no_loop: bool) -> Result<(), VmError> {
    if !no_loop {
        return Ok(());
    }
    with(vm, |m| {
        let Some(running) = m.running.last_mut().filter(|r| r.object == o) else {
            return;
        };
        if let Some(fr) = m.frames.get_mut(&o) {
            let next_pos = Some(CodePos {
                state: running.state,
                pc: pc + 1,
            });
            running.orig_stack_len = fr.stack.len();
            running.orig_code = next_pos;
            fr.code = next_pos;
        }
    })
}

/// The interpreter's seam when the outermost `IteratorPop` empties the `foreach` stack and advances to `after_pc`
/// (`NATIVE_VM_STATES_GAPS.md` section 4; UNVERIFIED):
/// - If a `PushState` ran during the `foreach` from this loop's own state and remained on the stack
///   (`stack.len() > orig_stack_len && stack[orig_stack_len].code == orig_code`), patches `stack[orig_stack_len].code`
///   to `(running_state, after_pc)`.
/// - If the state frame was not moved during the `foreach`, OR a `PushState` + `PopState` pair inside the `foreach`
///   restored `fr.code` back to `orig_code` (`pc + 1`, the first statement inside the loop body), commits `fr.code` to
///   `(running_state, after_pc)` so execution does not re-enter the loop body with an empty iterator stack.
pub(crate) fn end_foreach(vm: &mut Vm, o: ObjRef, after_pc: usize) -> Result<(), VmError> {
    with(vm, |m| {
        let Some((state, orig_stack_len, orig_code)) = m
            .running
            .last()
            .filter(|r| r.object == o)
            .map(|r| (r.state, r.orig_stack_len, r.orig_code))
        else {
            return;
        };
        if let Some(fr) = m.frames.get_mut(&o) {
            let after = Some(CodePos { state, pc: after_pc });
            if fr.stack.len() > orig_stack_len && fr.stack[orig_stack_len].code == orig_code {
                fr.stack[orig_stack_len].code = after;
            }
            if !fr.moved || (orig_code.is_some() && fr.code == orig_code) {
                fr.code = after;
            }
        }
    })
}

/// The interpreter's seam, after each statement of `o`'s state code: whether the run ends here (the object was
/// destroyed, the action gate closed, the code position was moved, or a latent action is pending). While any
/// `foreach` iterator is active (`no_loop` false), returns `false` so the loop runs synchronously to its outermost
/// `IteratorPop` (`NATIVE_VM_STATES_GAPS.md` section 4; UNVERIFIED).
pub(crate) fn yields(vm: &mut Vm, o: ObjRef, no_loop: bool) -> Result<bool, VmError> {
    if !no_loop {
        return Ok(false);
    }
    let gate = with(vm, |m| m.running.last().filter(|r| r.object == o).and_then(|r| r.gate))?;
    let destroyed = is_destroyed(vm, o)?;
    let (moved, latent) = with(vm, |m| {
        m.frames
            .get(&o)
            .map_or((true, false), |fr| (fr.moved, fr.latent.is_some()))
    })?;
    let stop = if destroyed || !gate_open(vm, o, gate)? {
        Stop::Gated
    } else if moved {
        Stop::Moved
    } else if latent {
        Stop::Latent
    } else {
        return Ok(false);
    };
    with(vm, |m| {
        if let Some(r) = m.running.last_mut() {
            r.stop = Some(stop);
        }
    })?;
    Ok(true)
}

/// The interpreter's seam for a `GotoLabel` in `o`'s state code: the label is looked up in the active state and its
/// parents. Outside a `foreach` (`no_loop` true), a label in the running state's code is an immediate jump
/// (`Some(statement)`); in another state's code or missing, the run ends and the step continues there (`None`).
/// Inside a `foreach` (`no_loop` false), sets the state frame's `code` and `moved` flag without jumping out of the
/// active loop; the label takes effect at the outermost `IteratorPop` (`NATIVE_VM_STATES_GAPS.md` section 4;
/// UNVERIFIED). A label not found is logged and leaves no code to run (UNVERIFIED).
pub(crate) fn goto_label(
    vm: &mut Vm,
    o: ObjRef,
    label: &Value,
    no_loop: bool,
) -> Result<Option<usize>, VmError> {
    let label = match label {
        Value::Name(n) => *n,
        Value::Str(s) => {
            let s = s.clone();
            vm.space.names.intern(&s)
        }
        _ => return Err(internal("a GotoLabel whose label is not a name")),
    };
    let running = with(vm, |m| {
        m.running.last().filter(|r| r.object == o).map(|r| r.state)
    })?
    .ok_or_else(|| internal("a GotoLabel outside running state code"))?;
    let node = frame(vm, o, |fr| fr.node)?;
    let found = find_label(vm, node, label)?;
    if no_loop
        && let Some(pos) = found
        && pos.state == running
    {
        frame(vm, o, |fr| fr.code = Some(pos))?;
        return Ok(Some(pos.pc));
    }
    if found.is_none() {
        let text = vm.space.names.text(label).into_owned();
        vm.log.push(format!("GotoLabel ({text}): Label not found"));
    }
    frame(vm, o, |fr| {
        fr.code = found;
        fr.moved = true;
    })?;
    if no_loop {
        with(vm, |m| {
            if let Some(r) = m.running.last_mut() {
                r.stop = Some(Stop::Moved);
            }
        })?;
    }
    Ok(None)
}

/// Whether `o`'s state code is the code running now (for latent natives).
pub(crate) fn running_code_of(vm: &mut Vm, o: ObjRef) -> Result<bool, VmError> {
    with(vm, |m| m.running.last().is_some_and(|r| r.object == o))
}

/// `GotoLabel` executed from inside a regular (non-state) function on receiver `o`
/// (`NATIVE_VM_INTERP_EVAL_GAPS.md` §2.2, UNVERIFIED): acts exclusively on `o`'s active `StateFrame`
/// (repositioning on match, clearing code cursor on miss, clearing any pending latent action) without
/// altering the calling function's cursor. A receiver without an active `StateFrame` is a no-op (logs
/// `"GotoLabel (<label>): Label not found"`).
pub(crate) fn goto_label_in_function(vm: &mut Vm, o: ObjRef, label: &Value) -> Result<(), VmError> {
    let label = match label {
        Value::Name(n) => *n,
        Value::Str(s) => {
            let s = s.clone();
            vm.space.names.intern(&s)
        }
        Value::None => NameId::NONE,
        _ => return Err(internal("a GotoLabel whose label is not a name")),
    };
    let text = vm.space.names.text(label).into_owned();
    let Some(machine) = vm.service::<StateMachine>() else {
        vm.log.push(format!("GotoLabel ({text}): Label not found"));
        return Ok(());
    };
    let node = {
        let m = machine
            .try_borrow()
            .map_err(|_| VmError::ServiceBorrowed("ow_vm::states::StateMachine"))?;
        m.frames.get(&o).map(|fr| fr.node)
    };
    let Some(node) = node else {
        vm.log.push(format!("GotoLabel ({text}): Label not found"));
        return Ok(());
    };
    let found = if label == NameId::NONE || text.is_empty() || text.eq_ignore_ascii_case("none") {
        None
    } else {
        find_label(vm, node, label)?
    };
    if found.is_none() {
        vm.log.push(format!("GotoLabel ({text}): Label not found"));
    }
    frame(vm, o, |fr| {
        fr.latent = None;
        fr.code = found;
        fr.moved = true;
    })?;
    Ok(())
}

/// `o`'s pending latent action (none without a state frame).
pub fn latent_of(vm: &mut Vm, o: ObjRef) -> Result<Option<LatentAction>, VmError> {
    with(vm, |m| m.frames.get(&o).and_then(|fr| fr.latent))
}

/// Whether `o` waits on a latent action (its state code does not continue until the poll clears it).
pub fn latent_pending(vm: &mut Vm, o: ObjRef) -> Result<bool, VmError> {
    Ok(latent_of(vm, o)?.is_some())
}

/// Sets `o`'s latent action.
pub(crate) fn set_latent(
    vm: &mut Vm,
    o: ObjRef,
    action: Option<LatentAction>,
) -> Result<(), VmError> {
    frame(vm, o, |fr| fr.latent = action)
}

/// Registers the state natives the C++ does not bind (`PushState`, `PopState`), outside `ParityMode::Reference`
/// only (under Reference they stay unbound, as in the C++). `natives_core::register` calls it.
pub(crate) fn register(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity == ParityMode::Reference {
        return Ok(());
    }
    vm.register_native("Object.PushState(name,name)", Rc::new(push_state_native))?;
    vm.register_native("Object.PopState(bool)", Rc::new(pop_state_native))
}

// ---------------------------------------------------------------------------------------------------------------
// Tests: the record's rules on an invented "Core" package (AGENTS.md rule 9) whose State exports carry real bodies
// (code, label tables, a parent), built with `ow_package::testkit`.
// ---------------------------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};

    use ow_attr::AttributeSystem;
    use ow_defs::DefStore;
    use ow_defs::identity::IdentityPolicy;
    use ow_object::heap::ObjectSpace;
    use ow_package::testkit::script::{Asm, CPF_OPT, FunctionSpec, Param, ScriptToy};
    use ow_package::testkit::reflect::{ClassBodySpec, class_body};
    use ow_package::testkit::{Export, ints};

    use super::*;
    use crate::api::StubPolicy;
    use crate::natives_core;

    const FUNC_FINAL: u32 = 0x1;
    const FUNC_DEFINED: u32 = 0x2;
    const FUNC_NATIVE: u32 = 0x400;
    const FUNC_PUBLIC: u32 = 0x20000;
    const VIRTUAL: u32 = FUNC_DEFINED | FUNC_PUBLIC;
    const NATIVE: u32 = FUNC_NATIVE | FUNC_FINAL | FUNC_PUBLIC;
    const OPERATOR: u32 = FUNC_NATIVE | 0x1000 | 0x23000;

    fn param(kind: &str, name: &str, flags: u64) -> Param {
        Param {
            flags,
            ..Param::new(kind, name)
        }
    }

    /// The properties the events write.
    #[derive(Clone, Copy)]
    struct Ids {
        trace: i32,
        arg: i32,
    }

    /// `Trace = Trace $ text`.
    fn append(a: &mut Asm, trace: i32, text: &str) {
        let mut constant = vec![0x1F];
        constant.extend_from_slice(text.as_bytes());
        constant.push(0);
        a.stmt().raw(&[0x0F]).instance(trace).native(112, |a| {
            a.instance(trace).raw(&constant);
        });
    }

    /// A call of `function` whose single argument is the name `name` (index from `PackageBuilder::name`).
    fn call_with_name(a: &mut Asm, function: i32, name: i32) {
        a.stmt().final_function(function, |a| {
            a.raw(&[0x21]).i32(name).i32(0);
        });
    }

    /// The label table (at the end, after the code) and `EndOfScript`; returns the body and the label table
    /// offset (one past the `LabelTable` token).
    fn finish(t: &mut ScriptToy, mut a: Asm, labels: &[(&str, u32)]) -> (Asm, u16) {
        let at = a.here();
        a.stmt().raw(&[0x0C]);
        for &(name, offset) in labels {
            let f = t.p.fname(name, 0);
            a.raw(&f).i32(i32::try_from(offset).unwrap());
        }
        let none = t.none;
        a.raw(&none).i32(0);
        a.end();
        (a, u16::try_from(at + 1).unwrap())
    }

    /// A State export of `owner` with parent `parent` (0 for none) and code `code` (a body and its label table
    /// offset), in the layout [`read_state_body`] reads.
    fn state(t: &mut ScriptToy, owner: i32, name: &str, parent: i32, code: Option<&(Asm, u16)>) -> i32 {
        state_full(t, owner, name, parent, code, 0)
    }

    /// [`state`] with state flags `flags` and optional `next_field` link (`0` for none).
    fn state_linked(
        t: &mut ScriptToy,
        owner: i32,
        name: &str,
        parent: i32,
        code: Option<&(Asm, u16)>,
        flags: u16,
        next_field: i32,
    ) -> i32 {
        let none = t.none;
        let mut payload = ints(&[0]);
        payload.extend_from_slice(&none);
        payload.extend_from_slice(&ints(&[next_field, parent, 0, 0, 0, 0, 0]));
        let (script, memory, label) = match code {
            Some((a, label)) => (a.bytes.clone(), a.memory_size(), *label),
            None => (Vec::new(), 0, NO_LABEL_TABLE),
        };
        payload.extend_from_slice(&ints(&[
            i32::try_from(memory).unwrap(),
            i32::try_from(script.len()).unwrap(),
        ]));
        payload.extend_from_slice(&script);
        payload.extend_from_slice(&0u32.to_le_bytes());
        payload.extend_from_slice(&label.to_le_bytes());
        payload.extend_from_slice(&flags.to_le_bytes());
        payload.extend_from_slice(&ints(&[0]));
        let mut export = Export::new(t.import("State"), name, payload);
        export.outer = owner;
        export.super_ = parent;
        t.p.add_export_with(export)
    }

    /// [`state`] with state flags `flags`.
    fn state_full(
        t: &mut ScriptToy,
        owner: i32,
        name: &str,
        parent: i32,
        code: Option<&(Asm, u16)>,
        flags: u16,
    ) -> i32 {
        state_linked(t, owner, name, parent, code, flags, 0)
    }

    /// A State export of `owner` with no code and state flags `flags`.
    fn state_flags(t: &mut ScriptToy, owner: i32, name: &str, flags: u16) -> i32 {
        state_full(t, owner, name, 0, None, flags)
    }

    /// An event of `owner` that appends `text` to `Trace` (and, with `keep`, stores its name argument in `Arg`).
    fn event(t: &mut ScriptToy, ids: Ids, owner: i32, name: &str, text: &str, arg: Option<&str>, keep: bool) {
        let params: Vec<Param> = arg.iter().map(|a| param("Name", a, 0)).collect();
        t.function(owner, name, &params, None, &[], &FunctionSpec::new(VIRTUAL, name), |f| {
            let mut a = Asm::new();
            append(&mut a, ids.trace, text);
            if keep && let Some(p) = arg {
                a.stmt().raw(&[0x0F]).instance(ids.arg).local(f.get(p));
            }
            a.stmt().return_nothing();
            a.end();
            Some(a)
        });
    }

    fn native(t: &mut ScriptToy, owner: i32, name: &str, params: &[Param], result: Option<&str>, number: u16) -> i32 {
        let mut s = FunctionSpec::new(NATIVE, name);
        s.native = number;
        t.function(owner, name, params, result.map(|r| (r, 0)), &[], &s, |_| None).function
    }

    /// The invented package: `Object` (natives, empty `BeginState` / `EndState`), `Actor` (`LatentFloat`,
    /// `Sleep`), `Mach` (states A to Q), `Remote` (an actor with a `Role`).
    fn package() -> Vec<u8> {
        let mut t = ScriptToy::with_imports(&[
            "Class",
            "Function",
            "State",
            "StrProperty",
            "NameProperty",
            "FloatProperty",
            "BoolProperty",
            "ByteProperty",
            "IntProperty",
            "ArrayProperty",
        ]);
        let object = t.class("Object", 0);
        let mut concat = FunctionSpec::new(OPERATOR, "$");
        concat.native = 112;
        t.function(
            object,
            "Concat_StrStr",
            &[param("Str", "A", 0), param("Str", "B", 0)],
            Some(("Str", 0)),
            &[],
            &concat,
            |_| None,
        );
        let goto = native(
            &mut t,
            object,
            "GotoState",
            &[
                param("Name", "NewState", CPF_OPT),
                param("Name", "Label", CPF_OPT),
                param("Bool", "bForceEvents", CPF_OPT),
                param("Bool", "bKeepStack", CPF_OPT),
            ],
            None,
            113,
        );
        let push = native(
            &mut t,
            object,
            "PushState",
            &[param("Name", "NewState", 0), param("Name", "NewLabel", CPF_OPT)],
            None,
            0,
        );
        let pop = native(&mut t, object, "PopState", &[param("Bool", "bPopAll", CPF_OPT)], None, 0);
        let is_in_state = native(
            &mut t,
            object,
            "IsInState",
            &[param("Name", "TestState", 0), param("Bool", "bTestStateStack", CPF_OPT)],
            Some("Bool"),
            0,
        );
        native(&mut t, object, "Enable", &[param("Name", "ProbeFunc", 0)], None, 0);
        native(&mut t, object, "Disable", &[param("Name", "ProbeFunc", 0)], None, 0);
        native(&mut t, object, "GetStateName", &[], Some("Name"), 0);
        for (name, arg) in [("BeginState", "PreviousStateName"), ("EndState", "NextStateName")] {
            t.function(
                object,
                name,
                &[param("Name", arg, 0)],
                None,
                &[],
                &FunctionSpec::new(VIRTUAL, name),
                |_| {
                    let mut a = Asm::new();
                    a.stmt().return_nothing();
                    a.end();
                    Some(a)
                },
            );
        }
        let actor = t.class("Actor", object);
        t.prop("Float", actor, "LatentFloat", 0, 0);
        let sleep = native(&mut t, actor, "Sleep", &[param("Float", "Seconds", 0)], None, 256);
        let mach = t.class("Mach", actor);
        let trace = t.prop("Str", mach, "Trace", 0, 0);
        let arg = t.prop("Name", mach, "Arg", 0, 0);
        // Items: array<int>, its inner property adopted after the array exists; Item: the loop variable.
        let inner = t.prop("Int", 0, "ItemsInner", 0, 0);
        let items = t.prop("Array", mach, "Items", 0, inner);
        t.p.set_outer(inner, items);
        let item = t.prop("Int", mach, "Item", 0, 0);
        // The action-sequence step's gates and destruction flag.
        let initialized = t.prop("Bool", mach, "bInitialized", 0, 0);
        let _finished = t.prop("Bool", mach, "bDoWorkFinished", 0, 0);
        let _delete_me = t.prop("Bool", mach, "bDeleteMe", 0, 0);
        let ids = Ids { trace, arg };
        for (name, text) in [
            ("PausedState", "Pa;"),
            ("PushedState", "Pu;"),
            ("PoppedState", "Po;"),
            ("ContinuedState", "Co;"),
            ("Bump", "Bp;"),
        ] {
            event(&mut t, ids, mach, name, text, None, false);
        }

        // A: Begin: "1"; Sleep(Seconds); "2"; goto 'Next'; "x"; Stop. Next: "3"; Stop.
        let next = t.p.name("Next");
        let code_a = {
            let mut a = Asm::new();
            let a_begin = a.here();
            append(&mut a, trace, "1");
            a.stmt().final_function(sleep, |a| {
                a.float_const(0.375);
            });
            append(&mut a, trace, "2");
            a.stmt().raw(&[0x0D, 0x21]).i32(next).i32(0);
            append(&mut a, trace, "x");
            a.stmt().raw(&[0x08]);
            let a_next = a.here();
            append(&mut a, trace, "3");
            a.stmt().raw(&[0x08]);
            finish(&mut t, a, &[("Begin", a_begin), ("Next", a_next)])
        };
        let state_a = state(&mut t, mach, "A", 0, Some(&code_a));
        event(&mut t, ids, state_a, "BeginState", "bA;", Some("PreviousStateName"), true);
        event(&mut t, ids, state_a, "EndState", "eA;", Some("NextStateName"), true);
        t.function(
            state_a,
            "Tick",
            &[param("Float", "DeltaTime", 0)],
            None,
            &[],
            &FunctionSpec::new(VIRTUAL, "Tick"),
            |_| {
                let mut a = Asm::new();
                a.stmt().return_nothing();
                a.end();
                Some(a)
            },
        );

        // B extends A: Begin: "B"; goto 'Next' (A's label); Stop. No events of its own.
        let code_b = {
            let mut a = Asm::new();
            let begin = a.here();
            append(&mut a, trace, "B");
            a.stmt().raw(&[0x0D, 0x21]).i32(next).i32(0);
            a.stmt().raw(&[0x08]);
            finish(&mut t, a, &[("Begin", begin)])
        };
        state(&mut t, mach, "B", state_a, Some(&code_b));

        // C: BeginState goes to A. D: EndState goes to B. Both without code.
        let (name_a, name_b) = (t.p.name("A"), t.p.name("B"));
        let state_c = state(&mut t, mach, "C", 0, None);
        t.function(
            state_c,
            "BeginState",
            &[param("Name", "PreviousStateName", 0)],
            None,
            &[],
            &FunctionSpec::new(VIRTUAL, "BeginState"),
            |_| {
                let mut a = Asm::new();
                append(&mut a, trace, "bC;");
                call_with_name(&mut a, goto, name_a);
                a.stmt().return_nothing();
                a.end();
                Some(a)
            },
        );
        let state_d = state(&mut t, mach, "D", 0, None);
        event(&mut t, ids, state_d, "BeginState", "bD;", Some("PreviousStateName"), false);
        t.function(
            state_d,
            "EndState",
            &[param("Name", "NextStateName", 0)],
            None,
            &[],
            &FunctionSpec::new(VIRTUAL, "EndState"),
            |_| {
                let mut a = Asm::new();
                append(&mut a, trace, "eD;");
                call_with_name(&mut a, goto, name_b);
                a.stmt().return_nothing();
                a.end();
                Some(a)
            },
        );

        // L1 / L2: each one's code goes to the other.
        let (name_l1, name_l2) = (t.p.name("L1"), t.p.name("L2"));
        for (name, text, other) in [("L1", "1", name_l2), ("L2", "2", name_l1)] {
            let code = {
                let mut a = Asm::new();
                let begin = a.here();
                append(&mut a, trace, text);
                call_with_name(&mut a, goto, other);
                a.stmt().raw(&[0x08]);
                finish(&mut t, a, &[("Begin", begin)])
            };
            state(&mut t, mach, name, 0, Some(&code));
        }

        // P: Begin: "p"; PushState('Q'); "r"; Stop. Q: Begin: "q"; PopState(); "never"; Stop.
        let name_q = t.p.name("Q");
        let code_p = {
            let mut a = Asm::new();
            let begin = a.here();
            append(&mut a, trace, "p");
            call_with_name(&mut a, push, name_q);
            append(&mut a, trace, "r");
            a.stmt().raw(&[0x08]);
            finish(&mut t, a, &[("Begin", begin)])
        };
        state(&mut t, mach, "P", 0, Some(&code_p));
        let code_q = {
            let mut a = Asm::new();
            let begin = a.here();
            append(&mut a, trace, "q");
            a.stmt().final_function(pop, |_| {});
            append(&mut a, trace, "never");
            a.stmt().raw(&[0x08]);
            finish(&mut t, a, &[("Begin", begin)])
        };
        state(&mut t, mach, "Q", 0, Some(&code_q));

        // R: Begin: goto 'Missing'; "never"; Stop.
        let missing = t.p.name("Missing");
        let code_r = {
            let mut a = Asm::new();
            let begin = a.here();
            a.stmt().raw(&[0x0D, 0x21]).i32(missing).i32(0);
            append(&mut a, trace, "never");
            a.stmt().raw(&[0x08]);
            finish(&mut t, a, &[("Begin", begin)])
        };
        state(&mut t, mach, "R", 0, Some(&code_r));

        // F: Begin: foreach Items(Item) { if (IsInState('Q')) Trace $= "Q"; else Trace $= "F"; PushState('Q'); }
        //           Trace $= "after"; Stop.
        let code_f = {
            let mut a = Asm::new();
            let begin = a.here();
            a.stmt().raw(&[0x58]).instance(items).instance(item).raw(&[0]);
            a.instance(item);
            let end_patch = a.bytes.len();
            a.w(0);
            let else_patch = a.stmt().raw(&[0x07]);
            let else_at = else_patch.bytes.len();
            a.w(0).final_function(is_in_state, |a| {
                a.raw(&[0x21]).i32(name_q).i32(0);
            });
            append(&mut a, trace, "Q");
            a.stmt().raw(&[0x06]);
            let after_if_at = a.bytes.len();
            a.w(0);
            let else_here = u16::try_from(a.here()).unwrap();
            a.bytes[else_at..else_at + 2].copy_from_slice(&else_here.to_le_bytes());
            append(&mut a, trace, "F");
            let after_if_here = u16::try_from(a.here()).unwrap();
            a.bytes[after_if_at..after_if_at + 2].copy_from_slice(&after_if_here.to_le_bytes());
            call_with_name(&mut a, push, name_q);
            a.stmt().raw(&[0x31]);
            let end = u16::try_from(a.here()).unwrap();
            a.stmt().raw(&[0x30]);
            a.bytes[end_patch..end_patch + 2].copy_from_slice(&end.to_le_bytes());
            append(&mut a, trace, "after");
            a.stmt().raw(&[0x08]);
            finish(&mut t, a, &[("Begin", begin)])
        };
        state(&mut t, mach, "F", 0, Some(&code_f));

        // G: Begin: foreach Items(Item) { Trace $= "g"; bInitialized = false; } Trace $= "after"; Stop.
        let code_g = {
            let mut a = Asm::new();
            let begin = a.here();
            a.stmt().raw(&[0x58]).instance(items).instance(item).raw(&[0]);
            a.instance(item);
            let at = a.bytes.len();
            a.w(0);
            append(&mut a, trace, "g");
            a.stmt().raw(&[0x14]).instance(initialized).raw(&[0x28]);
            a.stmt().raw(&[0x31]);
            let end = u16::try_from(a.here()).unwrap();
            a.stmt().raw(&[0x30]);
            a.bytes[at..at + 2].copy_from_slice(&end.to_le_bytes());
            append(&mut a, trace, "after");
            a.stmt().raw(&[0x08]);
            finish(&mut t, a, &[("Begin", begin)])
        };
        state(&mut t, mach, "G", 0, Some(&code_g));

        // FSleep: Begin: foreach Items(Item) { Trace $= "i"; Sleep(0.375); } Trace $= "after"; Stop.
        let code_fsleep = {
            let mut a = Asm::new();
            let begin = a.here();
            a.stmt().raw(&[0x58]).instance(items).instance(item).raw(&[0]);
            a.instance(item);
            let at = a.bytes.len();
            a.w(0);
            append(&mut a, trace, "i");
            a.stmt().final_function(sleep, |a| {
                a.float_const(0.375);
            });
            a.stmt().raw(&[0x31]);
            let end = u16::try_from(a.here()).unwrap();
            a.stmt().raw(&[0x30]);
            a.bytes[at..at + 2].copy_from_slice(&end.to_le_bytes());
            append(&mut a, trace, "after");
            a.stmt().raw(&[0x08]);
            finish(&mut t, a, &[("Begin", begin)])
        };
        state(&mut t, mach, "FSleep", 0, Some(&code_fsleep));

        // RTarget: Begin: Trace $= "rt"; Stop.
        let name_rtarget = t.p.name("RTarget");
        let code_rtarget = {
            let mut a = Asm::new();
            let begin = a.here();
            append(&mut a, trace, "rt");
            a.stmt().raw(&[0x08]);
            finish(&mut t, a, &[("Begin", begin)])
        };
        state(&mut t, mach, "RTarget", 0, Some(&code_rtarget));

        // FPushGoto: Begin: foreach Items(Item) { PushState('Q'); GotoState('RTarget'); } Trace $= "never"; Stop.
        let code_fpushgoto = {
            let mut a = Asm::new();
            let begin = a.here();
            a.stmt().raw(&[0x58]).instance(items).instance(item).raw(&[0]);
            a.instance(item);
            let at = a.bytes.len();
            a.w(0);
            call_with_name(&mut a, push, name_q);
            call_with_name(&mut a, goto, name_rtarget);
            a.stmt().raw(&[0x31]);
            let end = u16::try_from(a.here()).unwrap();
            a.stmt().raw(&[0x30]);
            a.bytes[at..at + 2].copy_from_slice(&end.to_le_bytes());
            append(&mut a, trace, "never");
            a.stmt().raw(&[0x08]);
            finish(&mut t, a, &[("Begin", begin)])
        };
        state(&mut t, mach, "FPushGoto", 0, Some(&code_fpushgoto));

        // FGotoPush: Begin: foreach Items(Item) { GotoState('RTarget'); PushState('Q'); } Trace $= "never"; Stop.
        // Proves end_foreach does NOT overwrite RTarget's pushed resume position with FGotoPush's after_pc.
        let code_fgotopush = {
            let mut a = Asm::new();
            let begin = a.here();
            a.stmt().raw(&[0x58]).instance(items).instance(item).raw(&[0]);
            a.instance(item);
            let at = a.bytes.len();
            a.w(0);
            call_with_name(&mut a, goto, name_rtarget);
            call_with_name(&mut a, push, name_q);
            a.stmt().raw(&[0x31]);
            let end = u16::try_from(a.here()).unwrap();
            a.stmt().raw(&[0x30]);
            a.bytes[at..at + 2].copy_from_slice(&end.to_le_bytes());
            append(&mut a, trace, "never");
            a.stmt().raw(&[0x08]);
            finish(&mut t, a, &[("Begin", begin)])
        };
        state(&mut t, mach, "FGotoPush", 0, Some(&code_fgotopush));

        // FGotoStop: Begin: foreach Items(Item) { GotoState('RTarget'); Stop; } Trace $= "never"; Stop.
        // Proves Stop inside foreach after GotoState does not wipe the moved target's code position.
        let code_fgotostop = {
            let mut a = Asm::new();
            let begin = a.here();
            a.stmt().raw(&[0x58]).instance(items).instance(item).raw(&[0]);
            a.instance(item);
            let at = a.bytes.len();
            a.w(0);
            call_with_name(&mut a, goto, name_rtarget);
            a.stmt().raw(&[0x08]);
            a.stmt().raw(&[0x31]);
            let end = u16::try_from(a.here()).unwrap();
            a.stmt().raw(&[0x30]);
            a.bytes[at..at + 2].copy_from_slice(&end.to_le_bytes());
            append(&mut a, trace, "never");
            a.stmt().raw(&[0x08]);
            finish(&mut t, a, &[("Begin", begin)])
        };
        state(&mut t, mach, "FGotoStop", 0, Some(&code_fgotostop));

        // FGotoLabel: Begin: foreach Items(Item) { Trace $= "l"; goto 'Target'; } Trace $= "skip"; Stop.
        //             Target: Trace $= "T"; Stop.
        let target_lbl = t.p.name("Target");
        let code_fgotolabel = {
            let mut a = Asm::new();
            let begin = a.here();
            a.stmt().raw(&[0x58]).instance(items).instance(item).raw(&[0]);
            a.instance(item);
            let at = a.bytes.len();
            a.w(0);
            append(&mut a, trace, "l");
            a.stmt().raw(&[0x0D, 0x21]).i32(target_lbl).i32(0);
            a.stmt().raw(&[0x31]);
            let end = u16::try_from(a.here()).unwrap();
            a.stmt().raw(&[0x30]);
            a.bytes[at..at + 2].copy_from_slice(&end.to_le_bytes());
            append(&mut a, trace, "skip");
            a.stmt().raw(&[0x08]);
            let target_at = a.here();
            append(&mut a, trace, "T");
            a.stmt().raw(&[0x08]);
            finish(&mut t, a, &[("Begin", begin), ("Target", target_at)])
        };
        state(&mut t, mach, "FGotoLabel", 0, Some(&code_fgotolabel));

        // FGotoParentLabel (extends A): Begin: foreach Items(Item) { Trace $= "p"; goto 'Next'; } Trace $= "skip"; Stop.
        let code_fgotoparent = {
            let mut a = Asm::new();
            let begin = a.here();
            a.stmt().raw(&[0x58]).instance(items).instance(item).raw(&[0]);
            a.instance(item);
            let at = a.bytes.len();
            a.w(0);
            append(&mut a, trace, "p");
            a.stmt().raw(&[0x0D, 0x21]).i32(next).i32(0);
            a.stmt().raw(&[0x31]);
            let end = u16::try_from(a.here()).unwrap();
            a.stmt().raw(&[0x30]);
            a.bytes[at..at + 2].copy_from_slice(&end.to_le_bytes());
            append(&mut a, trace, "skip");
            a.stmt().raw(&[0x08]);
            finish(&mut t, a, &[("Begin", begin)])
        };
        state(&mut t, mach, "FGotoParentLabel", state_a, Some(&code_fgotoparent));

        // FBreakSleep: Begin: foreach Items(Item) { Trace $= "b"; Sleep(0.375); break; } Trace $= "after"; Stop.
        let code_fbreaksleep = {
            let mut a = Asm::new();
            let begin = a.here();
            a.stmt().raw(&[0x58]).instance(items).instance(item).raw(&[0]);
            a.instance(item);
            let at = a.bytes.len();
            a.w(0);
            append(&mut a, trace, "b");
            a.stmt().final_function(sleep, |a| {
                a.float_const(0.375);
            });
            a.stmt().raw(&[0x06]);
            let brk = a.bytes.len();
            a.w(0);
            a.stmt().raw(&[0x31]);
            let end = u16::try_from(a.here()).unwrap();
            a.stmt().raw(&[0x30]);
            a.bytes[at..at + 2].copy_from_slice(&end.to_le_bytes());
            a.bytes[brk..brk + 2].copy_from_slice(&end.to_le_bytes());
            append(&mut a, trace, "after");
            a.stmt().raw(&[0x08]);
            finish(&mut t, a, &[("Begin", begin)])
        };
        state(&mut t, mach, "FBreakSleep", 0, Some(&code_fbreaksleep));

        // FBreakPush: Begin: foreach Items(Item) { Trace $= "b"; PushState('Q'); break; } Trace $= "after"; Stop.
        let code_fbreakpush = {
            let mut a = Asm::new();
            let begin = a.here();
            a.stmt().raw(&[0x58]).instance(items).instance(item).raw(&[0]);
            a.instance(item);
            let at = a.bytes.len();
            a.w(0);
            append(&mut a, trace, "b");
            call_with_name(&mut a, push, name_q);
            a.stmt().raw(&[0x06]);
            let brk = a.bytes.len();
            a.w(0);
            a.stmt().raw(&[0x31]);
            let end = u16::try_from(a.here()).unwrap();
            a.stmt().raw(&[0x30]);
            a.bytes[at..at + 2].copy_from_slice(&end.to_le_bytes());
            a.bytes[brk..brk + 2].copy_from_slice(&end.to_le_bytes());
            append(&mut a, trace, "after");
            a.stmt().raw(&[0x08]);
            finish(&mut t, a, &[("Begin", begin)])
        };
        state(&mut t, mach, "FBreakPush", 0, Some(&code_fbreakpush));

        // PopOnPush: PushedState appends "pP;" and immediately calls PopState().
        let name_pop_on_push = t.p.name("PopOnPush");
        let s_pop_on_push = state(&mut t, mach, "PopOnPush", 0, None);
        t.function(
            s_pop_on_push,
            "PushedState",
            &[],
            None,
            &[],
            &FunctionSpec::new(VIRTUAL, "PushedState"),
            |_| {
                let mut a = Asm::new();
                append(&mut a, trace, "pP;");
                a.stmt().final_function(pop, |_| {});
                a.stmt().return_nothing();
                a.end();
                Some(a)
            },
        );

        // FPushPopEvent: Begin: foreach Items(Item) { Trace $= "x"; PushState('PopOnPush'); } Trace $= "after"; Stop.
        let code_fpushpopevent = {
            let mut a = Asm::new();
            let begin = a.here();
            a.stmt().raw(&[0x58]).instance(items).instance(item).raw(&[0]);
            a.instance(item);
            let at = a.bytes.len();
            a.w(0);
            append(&mut a, trace, "x");
            call_with_name(&mut a, push, name_pop_on_push);
            a.stmt().raw(&[0x31]);
            let end = u16::try_from(a.here()).unwrap();
            a.stmt().raw(&[0x30]);
            a.bytes[at..at + 2].copy_from_slice(&end.to_le_bytes());
            append(&mut a, trace, "after");
            a.stmt().raw(&[0x08]);
            finish(&mut t, a, &[("Begin", begin)])
        };
        state(&mut t, mach, "FPushPopEvent", 0, Some(&code_fpushpopevent));

        // FPushThenPop: Begin: foreach Items(Item) { Trace $= "i"; PushState('Q'); PopState(); } Trace $= "after"; Stop.
        let code_fpushthenpop = {
            let mut a = Asm::new();
            let begin = a.here();
            a.stmt().raw(&[0x58]).instance(items).instance(item).raw(&[0]);
            a.instance(item);
            let at = a.bytes.len();
            a.w(0);
            append(&mut a, trace, "i");
            call_with_name(&mut a, push, name_q);
            a.stmt().final_function(pop, |_| {});
            a.stmt().raw(&[0x31]);
            let end = u16::try_from(a.here()).unwrap();
            a.stmt().raw(&[0x30]);
            a.bytes[at..at + 2].copy_from_slice(&end.to_le_bytes());
            append(&mut a, trace, "after");
            a.stmt().raw(&[0x08]);
            finish(&mut t, a, &[("Begin", begin)])
        };
        state(&mut t, mach, "FPushThenPop", 0, Some(&code_fpushthenpop));

        // SimA (STATE_SIMULATED = 4): Begin: "s1"; Sleep(0.375); "s2"; Stop.
        let code_sima = {
            let mut a = Asm::new();
            let begin = a.here();
            append(&mut a, trace, "s1");
            a.stmt().final_function(sleep, |a| {
                a.float_const(0.375);
            });
            append(&mut a, trace, "s2");
            a.stmt().raw(&[0x08]);
            finish(&mut t, a, &[("Begin", begin)])
        };
        state_full(&mut t, mach, "SimA", 0, Some(&code_sima), STATE_SIMULATED);

        // SimToPlain (STATE_SIMULATED = 4): Begin: "sp"; GotoState('A'); Stop.
        let code_simtoplain = {
            let mut a = Asm::new();
            let begin = a.here();
            append(&mut a, trace, "sp");
            call_with_name(&mut a, goto, name_a);
            a.stmt().raw(&[0x08]);
            finish(&mut t, a, &[("Begin", begin)])
        };
        state_full(&mut t, mach, "SimToPlain", 0, Some(&code_simtoplain), STATE_SIMULATED);

        // X / Y: each one's BeginState goes to the other (no end).
        let (name_x, name_y) = (t.p.name("X"), t.p.name("Y"));
        for (name, other) in [("X", name_y), ("Y", name_x)] {
            let s = state(&mut t, mach, name, 0, None);
            t.function(
                s,
                "BeginState",
                &[param("Name", "PreviousStateName", 0)],
                None,
                &[],
                &FunctionSpec::new(VIRTUAL, "BeginState"),
                |_| {
                    let mut a = Asm::new();
                    call_with_name(&mut a, goto, other);
                    a.stmt().return_nothing();
                    a.end();
                    Some(a)
                },
            );
        }

        // The auto-state classes (lane IMPL-AUTO-STATE, NATIVE_AUTO_STATE.md section 5): real class bodies with their
        // own state flags (bit 1, value 2, is the auto bit), each declaring the states listed.
        let auto_class = |t: &mut ScriptToy, name: &str, parent: i32, flags: u16| -> i32 {
            let mut body = class_body(&mut t.p, &ClassBodySpec::new(parent, 0, 0));
            // The state flags follow ten words, the (empty) script, the probe mask and the label table offset.
            body[46..48].copy_from_slice(&flags.to_le_bytes());
            let mut export = Export::new(t.import("Class"), name, body);
            export.super_ = parent;
            t.p.add_export_with(export)
        };
        // Plain: bit clear and no auto state anywhere in its chain (the census oracle broken).
        auto_class(&mut t, "Plain", mach, 0);
        // AutoFlagged: the class flagged auto, no auto state (no state).
        auto_class(&mut t, "AutoFlagged", mach, 2);
        // Flagged: bit clear, its own auto state Z (BeginState "bZ;", code Begin: "z"; Stop), and the two events the
        // spawn raises: PostBeginPlay "p;", SetInitialState "s;" GotoState('Auto') "S;".
        let flagged = auto_class(&mut t, "Flagged", mach, 0);
        let code_z = {
            let mut a = Asm::new();
            let begin = a.here();
            append(&mut a, trace, "z");
            a.stmt().raw(&[0x08]);
            finish(&mut t, a, &[("Begin", begin)])
        };
        let state_z = state_full(&mut t, flagged, "Z", 0, Some(&code_z), 2);
        event(&mut t, ids, state_z, "BeginState", "bZ;", Some("PreviousStateName"), false);
        event(&mut t, ids, flagged, "PostBeginPlay", "p;", None, false);
        let name_auto = t.p.name("Auto");
        t.function(flagged, "SetInitialState", &[], None, &[], &FunctionSpec::new(VIRTUAL, "SetInitialState"), |_| {
            let mut a = Asm::new();
            append(&mut a, trace, "s;");
            call_with_name(&mut a, goto, name_auto);
            append(&mut a, trace, "S;");
            a.stmt().return_nothing();
            a.end();
            Some(a)
        });
        // AutoChild: bit clear, no state of its own: the parent's Z.
        auto_class(&mut t, "AutoChild", flagged, 0);
        // AutoOverride: its own auto state Y wins over the parent's Z.
        let over = auto_class(&mut t, "AutoOverride", flagged, 0);
        state_flags(&mut t, over, "Y", 2);
        // ShadowZ: a non-auto state of the same name Z; the walk goes on to the parent's auto Z.
        let shadow = auto_class(&mut t, "ShadowZ", flagged, 0);
        let shadow_z = state_flags(&mut t, shadow, "Z", 0);
        event(&mut t, ids, shadow_z, "BeginState", "bShadow;", Some("PreviousStateName"), false);
        // TwoAutos: two auto states in one class with first_child == 0 (descending export order picks W).
        let two = auto_class(&mut t, "TwoAutos", mach, 0);
        state_flags(&mut t, two, "V", 2);
        state_flags(&mut t, two, "W", 2);
        // FieldOrderAutos: first_child -> Function (with hidden_locals) -> FirstAuto (lower export) -> SecondAuto
        // (higher export), proving field-list order overrides descending export-index order.
        let fo_class = auto_class(&mut t, "FieldOrderAutos", mach, 0);
        let fo_second = state_linked(&mut t, fo_class, "SecondAuto", 0, None, 2, 0);
        let fo_first = state_linked(&mut t, fo_class, "FirstAuto", 0, None, 2, fo_second);
        let mut helper_spec = FunctionSpec::new(VIRTUAL, "FieldOrderHelper");
        helper_spec.hidden_locals = vec![0x10, 0x20];
        helper_spec.header_words[3] = fo_first; // next_field -> FirstAuto
        let fo_fn = t
            .function(fo_class, "FieldOrderHelper", &[], None, &[], &helper_spec, |_| {
                let mut a = Asm::new();
                a.stmt().return_nothing();
                a.end();
                Some(a)
            })
            .function;
        let mut fo_body = class_body(
            &mut t.p,
            &ClassBodySpec {
                first_child: fo_fn,
                ..ClassBodySpec::new(mach, 0, 0)
            },
        );
        fo_body[46..48].copy_from_slice(&0u16.to_le_bytes());
        t.p.set_payload(fo_class, fo_body);
        // AutoClassWithAuto: the class flagged auto and an auto state declared (class auto bit short-circuits).
        let both = auto_class(&mut t, "AutoClassWithAuto", mach, 2);
        state_flags(&mut t, both, "X", 2);
        // AutoFlaggedChild: the class flagged auto, extending Flagged which declares auto state Z.
        auto_class(&mut t, "AutoFlaggedChild", flagged, 2);

        let remote = t.class("Remote", mach);
        t.prop("Byte", remote, "Role", 0, 0);
        // AutoOnly (STATE_AUTO = 2, non-simulated): Begin: "ao"; Stop.
        let code_autoonly = {
            let mut a = Asm::new();
            let begin = a.here();
            append(&mut a, trace, "ao");
            a.stmt().raw(&[0x08]);
            finish(&mut t, a, &[("Begin", begin)])
        };
        state_full(&mut t, remote, "AutoOnly", 0, Some(&code_autoonly), STATE_AUTO);
        // AutoSim (STATE_AUTO | STATE_SIMULATED = 6) declared on Remote so Mach/Plain stay free of auto states.
        let code_autosim = {
            let mut a = Asm::new();
            let begin = a.here();
            append(&mut a, trace, "as");
            a.stmt().raw(&[0x08]);
            finish(&mut t, a, &[("Begin", begin)])
        };
        state_full(&mut t, remote, "AutoSim", 0, Some(&code_autosim), STATE_AUTO | STATE_SIMULATED);
        let bad_role = t.class("BadRole", mach);
        t.prop("Int", bad_role, "Role", 0, 0);
        t.build()
    }

    struct Run {
        vm: Vm,
        dir: PathBuf,
    }

    impl Drop for Run {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    static NEXT: AtomicU32 = AtomicU32::new(0);

    fn start_on(bytes: &[u8], mode: ParityMode) -> Run {
        let dir = std::env::temp_dir().join(format!(
            "ow-vm-states-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let defs = DefStore::from_synthetic(
            &dir,
            &[("Core.upk", bytes)],
            IdentityPolicy::FirstInScanOrder,
            mode,
        )
        .unwrap();
        let mut vm = Vm::new(
            ObjectSpace::new(),
            defs,
            Rc::new(AttributeSystem::new_empty()),
            mode,
        )
        .with_stub_policy(StubPolicy::refuse_all());
        natives_core::register(&mut vm).unwrap();
        Run { vm, dir }
    }

    fn start(mode: ParityMode) -> Run {
        start_on(&package(), mode)
    }

    /// A quarter second: exact in binary, so the latent arithmetic below is exact.
    const DT: f32 = 0.25;

    impl Run {
        fn object(&mut self, class: &str) -> ObjRef {
            let c = self.vm.find_class(class).unwrap();
            self.vm.instantiate(c, "").unwrap()
        }

        fn mach(&mut self) -> ObjRef {
            self.object("Core.Mach")
        }

        fn name(&mut self, text: &str) -> Value {
            Value::Name(self.vm.space.names.intern(text))
        }

        fn call(&mut self, path: &str, this: ObjRef, args: Vec<Value>) -> Result<Value, VmError> {
            let f = self.vm.find_function(path)?;
            Ok(self.vm.call(f, Some(this), args)?.ret)
        }

        fn goto(&mut self, this: ObjRef, args: &[&str]) {
            let args: Vec<Value> = args.iter().map(|a| self.name(a)).collect();
            self.call("Core.Object.GotoState", this, args).unwrap();
        }

        fn goto_with(&mut self, this: ObjRef, state: &str, force: bool, keep: bool) {
            let state = self.name(state);
            let args = vec![state, Value::None, Value::Bool(force), Value::Bool(keep)];
            self.call("Core.Object.GotoState", this, args).unwrap();
        }

        fn prop(&self, o: ObjRef, name: &str) -> Value {
            let class = self.vm.space.heap.get(o).unwrap().class;
            let prop = self.vm.space.prop(class, name).unwrap();
            self.vm.space.read(o, PropAddr::scalar(prop)).unwrap().clone()
        }

        fn trace(&self, o: ObjRef) -> String {
            match self.prop(o, "Trace") {
                Value::Str(s) => s.to_string(),
                other => panic!("Trace is {other:?}"),
            }
        }

        fn state(&self, o: ObjRef) -> String {
            match self.vm.space.heap.get(o).unwrap().state {
                Some(n) => self.vm.space.names.text(n).into_owned(),
                None => "None".to_string(),
            }
        }

        fn in_state(&mut self, o: ObjRef, state: &str, stack: bool) -> bool {
            let state = self.name(state);
            let v = self
                .call("Core.Object.IsInState", o, vec![state, Value::Bool(stack)])
                .unwrap();
            v == Value::Bool(true)
        }

        fn step(&mut self, o: ObjRef) {
            process_state(&mut self.vm, o, DT).unwrap();
        }

        fn arg(&self, o: ObjRef) -> String {
            match self.prop(o, "Arg") {
                Value::Name(n) => self.vm.space.names.text(n).into_owned(),
                other => panic!("Arg is {other:?}"),
            }
        }
    }

    // ---- the State export body -----------------------------------------------------------------------------

    #[test]
    fn a_state_body_reads_its_code_label_table_and_parent() {
        let pkg = Package::from_decoded(PathBuf::new(), "Core".into(), package()).unwrap();
        let mut seen = 0;
        for i in 1..=pkg.exports.len() as i32 {
            let e = &pkg.exports[i as usize - 1];
            let is_state = e.class < 0 && pkg.imports[(-e.class - 1) as usize].name == "State";
            if is_state && e.name == "B" {
                let body = read_state_body(&pkg, i).unwrap();
                assert_ne!(body.super_ref, 0);
                assert!(body.script_size > 0);
                assert_ne!(body.label_table, NO_LABEL_TABLE);
                assert_eq!(pkg.data[body.script_offset + body.script_size - 1], op::END_OF_SCRIPT);
                seen += 1;
            }
        }
        assert_eq!(seen, 1);
    }

    /// A one-export package whose State export has `payload`.
    fn one_state(payload: Vec<u8>, super_: i32) -> Package {
        let mut t = ScriptToy::with_imports(&["Class", "State"]);
        let class = t.class("Holder", 0);
        let mut export = Export::new(t.import("State"), "S", payload);
        export.outer = class;
        export.super_ = super_;
        t.p.add_export_with(export);
        Package::from_decoded(PathBuf::new(), "Core".into(), t.build()).unwrap()
    }

    fn body(tagged: bool, super_: i32, script: &[u8], trailing: &[u8]) -> Vec<u8> {
        let mut t = ScriptToy::with_imports(&["Class", "State"]);
        let none = t.none;
        let other = t.p.fname("Other", 0);
        let mut payload = ints(&[0]);
        payload.extend_from_slice(if tagged { &other } else { &none });
        payload.extend_from_slice(&ints(&[0, super_, 0, 0, 0, 0, 0]));
        let len = i32::try_from(script.len()).unwrap();
        payload.extend_from_slice(&ints(&[len, len]));
        payload.extend_from_slice(script);
        payload.extend_from_slice(&0u32.to_le_bytes());
        payload.extend_from_slice(&NO_LABEL_TABLE.to_le_bytes());
        payload.extend_from_slice(&0u16.to_le_bytes());
        payload.extend_from_slice(&ints(&[0]));
        payload.extend_from_slice(trailing);
        payload
    }

    #[test]
    fn a_state_body_is_checked_as_the_class_body_parts_are() {
        // The names "Other" and "None" sit at different indices in the two builders' tables, so each package is
        // built with its own (the body builder's table is not the package's); only the shape is asserted here.
        let ok = one_state(body(false, 0, &[0x08, 0x53], &[]), 0);
        let found = (1..=ok.exports.len() as i32).find(|&i| ok.exports[i as usize - 1].name == "S").unwrap();
        let read = read_state_body(&ok, found).unwrap();
        assert_eq!((read.script_size, read.memory_size, read.label_table), (2, 2, NO_LABEL_TABLE));
        assert_eq!(
            read_state_body(&one_state(body(false, 0, &[0x08, 0x53], &[0]), 0), found),
            Err(StateBodyError::TrailingBytes)
        );
        assert_eq!(
            read_state_body(&one_state(body(false, 0, &[0x08, 0x08], &[]), 0), found),
            Err(StateBodyError::ScriptNotTerminated)
        );
        assert_eq!(
            read_state_body(&one_state(body(false, 1, &[0x08, 0x53], &[]), 0), found),
            Err(StateBodyError::SuperDiffers)
        );
        assert_eq!(read_state_body(&ok, 99), Err(StateBodyError::IndexOutOfRange(99)));
        let truncated = {
            let mut p = body(false, 0, &[0x08, 0x53], &[]);
            p.truncate(p.len() - 2);
            one_state(p, 0)
        };
        let e = read_state_body(&truncated, found).unwrap_err();
        assert!(matches!(e, StateBodyError::Read(_)), "{e:?}");
        assert!(std::error::Error::source(&e).is_some());
    }

    #[test]
    fn a_state_body_with_tagged_properties_is_refused() {
        // The tagged-property name must be None: build the package so that "Other" is a valid name in it.
        let mut t = ScriptToy::with_imports(&["Class", "State"]);
        let class = t.class("Holder", 0);
        let other = t.p.fname("Other", 0);
        let none = t.none;
        let mut payload = ints(&[0]);
        payload.extend_from_slice(&other);
        payload.extend_from_slice(&none);
        payload.extend_from_slice(&ints(&[0, 0, 0, 0, 0, 0, 0, 2, 2]));
        payload.extend_from_slice(&[0x08, 0x53]);
        payload.extend_from_slice(&[0; 8]);
        payload.extend_from_slice(&ints(&[0]));
        let mut export = Export::new(t.import("State"), "S", payload);
        export.outer = class;
        let index = t.p.add_export_with(export);
        let pkg = Package::from_decoded(PathBuf::new(), "Core".into(), t.build()).unwrap();
        assert_eq!(read_state_body(&pkg, index), Err(StateBodyError::TaggedProperties));
    }

    // ---- GotoState ------------------------------------------------------------------------------------------

    #[test]
    fn goto_state_ends_the_old_state_switches_then_begins_the_new_one() {
        let mut r = start(ParityMode::Off);
        let m = r.mach();
        r.goto(m, &["A"]);
        assert_eq!(r.trace(m), "bA;");
        assert_eq!(r.arg(m), "None", "BeginState gets the previous state");
        assert_eq!(r.state(m), "A");
        let got = r.call("Core.Object.GetStateName", m, vec![]).unwrap();
        assert_eq!(got, r.name("A"));
        // The same state, not forced: no events.
        r.goto(m, &["A"]);
        assert_eq!(r.trace(m), "bA;");
        // A -> B: EndState(B) on A, then BeginState(A) on B, which B inherits from its parent A.
        r.goto(m, &["B"]);
        assert_eq!(r.trace(m), "bA;eA;bA;");
        assert_eq!(r.arg(m), "A");
        assert!(r.in_state(m, "B", false));
        assert!(r.in_state(m, "A", false), "a child state is in its parent");
        assert!(!r.in_state(m, "P", false));
        // Forced: both events although the state stays B.
        r.goto_with(m, "B", true, false);
        assert_eq!(r.trace(m), "bA;eA;bA;eA;bA;");
        // To None: EndState(None) only; no state afterwards.
        r.goto(m, &["None"]);
        assert_eq!(r.trace(m), "bA;eA;bA;eA;bA;eA;");
        assert_eq!(r.arg(m), "None");
        assert_eq!(r.state(m), "None");
        assert!(r.vm.log.is_empty(), "{:?}", r.vm.log);
    }

    #[test]
    fn an_unknown_state_ends_the_old_one_and_leaves_no_state() {
        let mut r = start(ParityMode::Off);
        let m = r.mach();
        r.goto(m, &["A"]);
        r.goto(m, &["Nope"]);
        assert_eq!(r.trace(m), "bA;eA;");
        assert_eq!(r.arg(m), "None", "EndState gets None: the unknown name is reset");
        assert_eq!(r.state(m), "None");
        assert_eq!(r.vm.log, vec!["GotoState (Nope): state not found in Mach".to_string()]);
    }

    #[test]
    fn a_state_change_inside_begin_state_or_end_state_wins() {
        let mut r = start(ParityMode::Off);
        // BeginState of C goes to A: C ends once (the class-level EndState), A begins; the outer change stops.
        let n = r.mach();
        r.goto(n, &["C"]);
        assert_eq!(r.trace(n), "bC;bA;");
        assert_eq!(r.state(n), "A");
        assert_eq!(r.arg(n), "C");
        // EndState of D goes to B; that change stands, the outer one to A is dropped.
        let d = r.mach();
        r.goto(d, &["D"]);
        r.goto(d, &["A"]);
        assert_eq!(r.trace(d), "bD;eD;bA;");
        assert_eq!(r.state(d), "B");
        assert_eq!(r.arg(d), "D");
    }

    /// `GotoState('Auto')` in Off, the result and the trace, through the VM.
    fn goto_auto(r: &mut Run, class: &str) -> (Result<(), VmError>, String, String) {
        let o = r.object(class);
        let auto = r.name("Auto");
        let f = r.vm.find_function("Core.Object.GotoState").unwrap();
        let result = r.vm.call(f, Some(o), vec![auto]).map(|_| ());
        let state = r.state(o);
        let trace = r.trace(o);
        (result, state, trace)
    }

    /// Class flagged auto gets no state silently, even if it or an ancestor also declares an auto state
    /// (NATIVE_VM_STATES_GAPS.md section 2).
    #[test]
    fn goto_state_auto_is_no_state_for_a_class_flagged_auto() {
        let mut r = start(ParityMode::Off);
        let o = r.object("Core.AutoFlagged");
        r.goto(o, &["A"]);
        r.goto(o, &["Auto"]);
        assert_eq!(r.trace(o), "bA;eA;", "EndState(None) on A, no BeginState");
        assert_eq!(r.arg(o), "None");
        assert_eq!(r.state(o), "None");
        assert!(r.vm.log.is_empty(), "Auto is silent: {:?}", r.vm.log);
        for class in ["Core.AutoClassWithAuto", "Core.AutoFlaggedChild"] {
            let (result, state, trace) = goto_auto(&mut r, class);
            result.unwrap();
            assert_eq!((state.as_str(), trace.as_str()), ("None", ""), "{class}");
            assert!(r.vm.log.is_empty(), "{class}: {:?}", r.vm.log);
        }
    }

    /// Auto resolution picks the class's own auto state, a parent's for a child without one, the child's own over the
    /// parent's, skips a child's non-auto state of the same name, resolves silently to None when no auto state exists,
    /// and resolves multi-auto classes by field-list order (or descending export index when `first_child == 0`).
    #[test]
    fn goto_state_auto_takes_the_first_auto_state_of_the_chain() {
        let mut r = start(ParityMode::Off);
        let (result, state, trace) = goto_auto(&mut r, "Core.Flagged");
        result.unwrap();
        assert_eq!((state.as_str(), trace.as_str()), ("Z", "bZ;"));
        let (result, state, trace) = goto_auto(&mut r, "Core.AutoChild");
        result.unwrap();
        assert_eq!((state.as_str(), trace.as_str()), ("Z", "bZ;"), "the parent's auto state");
        let (result, state, _) = goto_auto(&mut r, "Core.AutoOverride");
        result.unwrap();
        assert_eq!(state, "Y", "the child's own auto state wins");
        let (result, state, trace) = goto_auto(&mut r, "Core.ShadowZ");
        result.unwrap();
        assert_eq!(state, "Z");
        assert_eq!(trace, "bZ;", "the parent's auto Z, not the child's non-auto Z");
        // Plain: class auto bit clear, no auto state anywhere in chain -> silent None.
        let (result, state, trace) = goto_auto(&mut r, "Core.Plain");
        result.unwrap();
        assert_eq!((state.as_str(), trace.as_str()), ("None", ""));
        assert!(r.vm.log.is_empty(), "{:?}", r.vm.log);
        // TwoAutos (first_child == 0): descending export-index fallback picks W (exported after V).
        let (result, state, _) = goto_auto(&mut r, "Core.TwoAutos");
        result.unwrap();
        assert_eq!(state, "W", "descending export-index order when first_child == 0");
        // FieldOrderAutos (first_child -> Function(hidden_locals) -> FirstAuto -> SecondAuto): picks FirstAuto.
        let (result, state, _) = goto_auto(&mut r, "Core.FieldOrderAutos");
        result.unwrap();
        assert_eq!(state, "FirstAuto", "first_child -> next_field order wins over export index");
    }

    /// Synthetic runtime class without a package export treats its own auto flag as clear and walks ancestors.
    #[test]
    fn goto_state_auto_handles_synthetic_runtime_class_without_export() {
        let mut r = start(ParityMode::Off);
        let flagged = r.vm.find_class("Core.Flagged").unwrap();
        let synth_flagged = r
            .vm
            .space
            .classes
            .define("Core.SynthFlagged", Some(flagged), vec![])
            .unwrap();
        let o = r.vm.instantiate(synth_flagged, "").unwrap();
        r.goto(o, &["Auto"]);
        assert_eq!(r.state(o), "Z");
        assert_eq!(r.trace(o), "bZ;");

        let plain = r.vm.find_class("Core.Plain").unwrap();
        let synth_plain = r
            .vm
            .space
            .classes
            .define("Core.SynthPlain", Some(plain), vec![])
            .unwrap();
        let p = r.vm.instantiate(synth_plain, "").unwrap();
        r.goto(p, &["Auto"]);
        assert_eq!(r.state(p), "None");
        assert!(r.vm.log.is_empty(), "{:?}", r.vm.log);
    }

    /// Item 4: the auto state's BeginState is raised inside SetInitialState (after PostBeginPlay, the spawn's order),
    /// and its code runs only at the next state-code step, from the Begin label.
    #[test]
    fn the_auto_state_begins_inside_set_initial_state_and_its_code_waits_for_the_step() {
        let mut r = start(ParityMode::Off);
        let o = r.object("Core.Flagged");
        for name in ["PostBeginPlay", "SetInitialState"] {
            let f = r.vm.find_function(&format!("Core.Flagged.{name}")).unwrap();
            r.vm.call(f, Some(o), vec![]).unwrap();
        }
        assert_eq!(r.trace(o), "p;s;bZ;S;", "BeginState inside SetInitialState, after PostBeginPlay");
        assert_eq!(r.state(o), "Z");
        r.step(o);
        assert_eq!(r.trace(o), "p;s;bZ;S;z", "the Begin label's code at the next state-code step");
    }

    #[test]
    fn goto_state_auto_returns_decode_error_write_free_when_class_body_is_unreadable() {
        // Mach has the testkit's 16-byte stand-in class body.
        let mut r = start(ParityMode::Off);
        let m = r.mach();
        let auto = r.name("Auto");
        let f = r.vm.find_function("Core.Object.GotoState").unwrap();
        let writes = r.vm.space.heap.committed_writes();
        let err = r.vm.call(f, Some(m), vec![auto]).unwrap_err();
        assert!(matches!(err, VmError::Decode(_)), "expected Decode, got {err:?}");
        assert_eq!(r.vm.space.heap.committed_writes(), writes, "write-free preflight");
        assert_eq!(r.state(m), "None");
    }

    #[test]
    fn an_explicit_label_not_found_is_logged_and_the_default_begin_is_silent() {
        let mut r = start(ParityMode::Off);
        let m = r.mach();
        r.goto(m, &["C"]);
        assert!(r.vm.log.is_empty(), "C has no code and no Begin: silent");
        r.goto(m, &["A", "Nowhere"]);
        assert_eq!(r.vm.log, vec!["GotoState (A Nowhere): Label not found".to_string()]);
        // No code to run.
        let before = r.trace(m);
        r.step(m);
        assert_eq!(r.trace(m), before);
    }

    // ---- state code, labels and Sleep -----------------------------------------------------------------------

    #[test]
    fn state_code_runs_from_begin_sleeps_and_follows_labels() {
        let mut r = start(ParityMode::Off);
        let m = r.mach();
        r.goto(m, &["A"]);
        assert_eq!(r.trace(m), "bA;", "state code runs on the next step, not in GotoState");
        // Step 1: "1", then Sleep(0.375) yields.
        r.step(m);
        assert_eq!(r.trace(m), "bA;1");
        assert_eq!(r.prop(m, "LatentFloat"), Value::Float(0.375));
        // Step 2: 0.375 - 0.25 = 0.125, exactly half the delta: not below it, still sleeping.
        r.step(m);
        assert_eq!(r.prop(m, "LatentFloat"), Value::Float(0.125));
        assert_eq!(r.trace(m), "bA;1");
        // Step 3: -0.125 is below half the delta: the sleep ends and the code continues in this step: "2", the
        // jump to Next ("x" skipped), "3", Stop.
        r.step(m);
        assert_eq!(r.prop(m, "LatentFloat"), Value::Float(-0.125));
        assert_eq!(r.trace(m), "bA;123");
        // The code ran out: further steps do nothing.
        r.step(m);
        assert_eq!(r.trace(m), "bA;123");
        // GotoState to the same state restarts its code at Begin (no events).
        r.goto(m, &["A"]);
        r.step(m);
        assert_eq!(r.trace(m), "bA;1231");
        // An explicit label of the same state.
        r.goto(m, &["A", "Next"]);
        r.step(m);
        assert_eq!(r.trace(m), "bA;12313", "the label also ends the pending sleep");
    }

    #[test]
    fn a_label_in_a_parent_state_continues_in_the_parent_code_in_the_same_step() {
        let mut r = start(ParityMode::Off);
        let m = r.mach();
        r.goto(m, &["B"]);
        r.step(m);
        assert_eq!(r.trace(m), "bA;B3", "B's Begin, then A's Next (B has no Next)");
        assert_eq!(r.state(m), "B", "a label does not change the state");
    }

    #[test]
    fn a_label_not_found_by_goto_label_stops_the_code() {
        let mut r = start(ParityMode::Off);
        let m = r.mach();
        r.goto(m, &["R"]);
        r.step(m);
        assert_eq!(r.trace(m), "");
        assert_eq!(r.vm.log, vec!["GotoLabel (Missing): Label not found".to_string()]);
        r.step(m);
        assert_eq!(r.trace(m), "");
    }

    #[test]
    fn a_state_change_in_state_code_restarts_at_most_five_times_a_step() {
        let mut r = start(ParityMode::Off);
        let m = r.mach();
        r.goto(m, &["L1"]);
        r.step(m);
        assert_eq!(r.trace(m), "121212", "one run and five restarts");
        assert_eq!(r.state(m), "L1", "the sixth change happened; its code waits for the next step");
        r.step(m);
        assert_eq!(r.trace(m), "121212121212");
    }

    #[test]
    fn sleep_is_refused_outside_state_code() {
        let mut r = start(ParityMode::Off);
        let m = r.mach();
        let f = r.vm.find_function("Core.Actor.Sleep").unwrap();
        let e = r.vm.call(f, Some(m), vec![Value::Float(1.0)]).unwrap_err();
        assert!(matches!(e, VmError::Script { .. }), "{e:?}");
    }

    #[test]
    fn a_destroyed_object_or_one_without_code_does_nothing() {
        let mut r = start(ParityMode::Off);
        let m = r.mach();
        r.step(m);
        r.goto(m, &["A"]);
        r.vm.space.heap.get_mut(m).unwrap().destroyed = true;
        r.step(m);
        assert_eq!(r.trace(m), "bA;");
    }

    #[test]
    fn non_authority_actor_runs_only_simulated_states_and_skips_non_simulated_silently() {
        let mut r = start(ParityMode::Off);
        // Role 0, 1, 2 in non-simulated state A (flags 0): silent no-op, 0 writes, pending Sleep untouched.
        for role_val in [0u8, 1, 2] {
            let o = r.object("Core.Remote");
            let class = r.vm.space.heap.get(o).unwrap().class;
            let role = r.vm.space.prop(class, "Role").unwrap();
            r.vm.space.write(o, PropAddr::scalar(role), Value::Byte(role_val)).unwrap();
            r.goto(o, &["A"]);
            let writes = r.vm.space.heap.committed_writes();
            r.step(o);
            assert_eq!(r.trace(o), "bA;", "role {role_val} skips non-simulated A");
            assert_eq!(r.vm.space.heap.committed_writes(), writes, "0 heap writes");

            // Non-simulated state AutoOnly (flags 2): silent no-op, 0 writes.
            let o_auto = r.object("Core.Remote");
            r.vm.space.write(o_auto, PropAddr::scalar(role), Value::Byte(role_val)).unwrap();
            r.goto(o_auto, &["AutoOnly"]);
            let writes = r.vm.space.heap.committed_writes();
            r.step(o_auto);
            assert_eq!(r.trace(o_auto), "", "role {role_val} skips non-simulated AutoOnly (flags=2)");
            assert_eq!(r.vm.space.heap.committed_writes(), writes, "0 heap writes");

            // Role 3 starts Sleep(0.375), then demoted to role_val: Sleep's LatentFloat is NOT decremented.
            r.vm.space.write(o, PropAddr::scalar(role), Value::Byte(3)).unwrap();
            r.step(o);
            assert_eq!(r.trace(o), "bA;1");
            assert_eq!(r.prop(o, "LatentFloat"), Value::Float(0.375));
            r.vm.space.write(o, PropAddr::scalar(role), Value::Byte(role_val)).unwrap();
            let writes = r.vm.space.heap.committed_writes();
            r.step(o);
            assert_eq!(r.prop(o, "LatentFloat"), Value::Float(0.375), "latent poll skipped");
            assert_eq!(r.vm.space.heap.committed_writes(), writes, "0 heap writes");
        }

        // Role 0, 1, 2 in simulated states SimA (flags 4) and AutoSim (flags 6): poll Sleep and run normally.
        for role_val in [0u8, 1, 2] {
            let o = r.object("Core.Remote");
            let class = r.vm.space.heap.get(o).unwrap().class;
            let role = r.vm.space.prop(class, "Role").unwrap();
            r.vm.space.write(o, PropAddr::scalar(role), Value::Byte(role_val)).unwrap();
            r.goto(o, &["SimA"]);
            r.step(o);
            assert_eq!(r.trace(o), "s1", "role {role_val} runs simulated SimA");
            assert_eq!(r.prop(o, "LatentFloat"), Value::Float(0.375));
            r.step(o);
            assert_eq!(r.prop(o, "LatentFloat"), Value::Float(0.125));
            r.step(o);
            assert_eq!(r.trace(o), "s1s2", "role {role_val} finishes Sleep in SimA");

            let o2 = r.object("Core.Remote");
            r.vm.space.write(o2, PropAddr::scalar(role), Value::Byte(role_val)).unwrap();
            r.goto(o2, &["AutoSim"]);
            r.step(o2);
            assert_eq!(r.trace(o2), "as", "role {role_val} runs flags=6 AutoSim");
        }

        // Non-authority actor transitioning from simulated SimToPlain -> non-simulated A finishes this step's
        // restart loop, then stops ticking on the next tick.
        let o = r.object("Core.Remote");
        let class = r.vm.space.heap.get(o).unwrap().class;
        let role = r.vm.space.prop(class, "Role").unwrap();
        r.vm.space.write(o, PropAddr::scalar(role), Value::Byte(1)).unwrap();
        r.goto(o, &["SimToPlain"]);
        r.step(o);
        assert_eq!(r.state(o), "A");
        assert_eq!(r.trace(o), "spbA;1", "entry gate checked once per step");
        assert_eq!(r.prop(o, "LatentFloat"), Value::Float(0.375));
        let writes = r.vm.space.heap.committed_writes();
        r.step(o);
        assert_eq!(r.prop(o, "LatentFloat"), Value::Float(0.375), "next tick skips non-simulated A");
        assert_eq!(r.vm.space.heap.committed_writes(), writes);

        // Non-byte Role property returns a write-free data error (not NotRead).
        let bad = r.object("Core.BadRole");
        r.goto(bad, &["A"]);
        let writes = r.vm.space.heap.committed_writes();
        let err = process_state(&mut r.vm, bad, DT).unwrap_err();
        assert!(matches!(err, VmError::Script { .. }), "expected Script data error, got {err:?}");
        assert_eq!(r.vm.space.heap.committed_writes(), writes);
    }

    #[test]
    fn delete_me_and_do_work_finished_gate_state_steps() {
        let mut r = start(ParityMode::Off);
        let m = r.mach();
        let class = r.vm.space.heap.get(m).unwrap().class;
        let del = r.vm.space.prop(class, "bDeleteMe").unwrap();
        r.goto(m, &["A"]);
        r.vm.space.write(m, PropAddr::scalar(del), Value::Bool(true)).unwrap();
        r.step(m);
        assert_eq!(r.trace(m), "bA;", "bDeleteMe skips state step");

        let a = r.mach();
        let init = r.vm.space.prop(class, "bInitialized").unwrap();
        let fin = r.vm.space.prop(class, "bDoWorkFinished").unwrap();
        r.vm.space.write(a, PropAddr::scalar(init), Value::Bool(true)).unwrap();
        r.vm.space.write(a, PropAddr::scalar(fin), Value::Bool(true)).unwrap();
        r.goto(a, &["A"]);
        process_action_sequence(&mut r.vm, a, DT).unwrap();
        assert_eq!(r.trace(a), "bA;", "bDoWorkFinished skips action-sequence step");
    }

    #[test]
    fn is_in_state_and_get_state_name_agree_on_a_state_set_before_the_frame() {
        let mut r = start(ParityMode::Off);
        // A declared state written into the heap before any state native ran: IsInState resolves it first.
        let m = r.mach();
        let a = r.vm.space.names.intern("A");
        r.vm.space.heap.get_mut(m).unwrap().state = Some(a);
        assert!(r.in_state(m, "A", false));
        let got = r.call("Core.Object.GetStateName", m, vec![]).unwrap();
        assert_eq!(got, r.name("A"));
        // An undeclared one is dropped by the frame: IsInState and GetStateName then both say no state.
        let n = r.mach();
        let nope = r.vm.space.names.intern("Nope");
        r.vm.space.heap.get_mut(n).unwrap().state = Some(nope);
        assert!(!r.in_state(n, "Nope", false));
        let got = r.call("Core.Object.GetStateName", n, vec![]).unwrap();
        assert_eq!(got, Value::Name(NameId::NONE));
    }

    #[test]
    fn state_changes_that_never_settle_give_the_typed_depth_error() {
        // X's BeginState goes to Y, Y's to X: the call depth limit, on the VM's stack-sized thread.
        let message = crate::interp::on_vm_stack(|| {
            let mut r = start(ParityMode::Off);
            let m = r.mach();
            let x = r.name("X");
            let f = r.vm.find_function("Core.Object.GotoState").unwrap();
            match r.vm.call(f, Some(m), vec![x]) {
                Err(VmError::Script { message, .. }) => message,
                other => format!("unexpected: {other:?}"),
            }
        })
        .unwrap();
        assert!(message.starts_with("call depth limit reached"), "{message}");
    }

    #[test]
    fn foreach_in_state_code_handles_push_sleep_gate_clear_goto_label_and_break() {
        let mut r = start(ParityMode::Off);
        let set_items = |r: &mut Run, o: ObjRef, vals: &[i32]| {
            let class = r.vm.space.heap.get(o).unwrap().class;
            let items = r.vm.space.prop(class, "Items").unwrap();
            r.vm.space
                .write(
                    o,
                    PropAddr::scalar(items),
                    Value::array(vals.iter().copied().map(Value::Int).collect()),
                )
                .unwrap();
        };

        // 1. Sleep inside 2-element foreach: both iterations run synchronously in tick 1, sleep polls cleanly,
        //    resumes at "after" (never re-running loop).
        let o = r.mach();
        set_items(&mut r, o, &[1, 2]);
        r.goto(o, &["FSleep"]);
        r.step(o);
        assert_eq!(r.trace(o), "ii");
        assert_eq!(r.prop(o, "LatentFloat"), Value::Float(0.375));
        assert!(latent_pending(&mut r.vm, o).unwrap());
        r.step(o);
        assert_eq!(r.trace(o), "ii");
        assert_eq!(r.prop(o, "LatentFloat"), Value::Float(0.125));
        r.step(o);
        assert_eq!(r.trace(o), "iiafter");
        assert!(!has_state_code(&mut r.vm, o).unwrap());

        // 2. PushState inside 2-element foreach: iteration 1 pushes Q, iteration 2 sees Q live, at loop exit
        //    saved resume position is patched to "after", Q runs and PopState returns to "after".
        let o = r.mach();
        set_items(&mut r, o, &[1, 2]);
        r.goto(o, &["F"]);
        r.step(o);
        assert_eq!(r.trace(o), "FPa;Pu;QqPo;Co;after");
        assert_eq!(r.state(o), "F");
        assert!(!has_state_code(&mut r.vm, o).unwrap());

        // 3. PushState followed by GotoState (without bKeepStack) inside the same foreach: stack cleared,
        //    no out-of-bounds patch, restarts cleanly in RTarget.
        let o = r.mach();
        set_items(&mut r, o, &[1, 2]);
        r.goto(o, &["FPushGoto"]);
        r.step(o);
        assert_eq!(r.state(o), "RTarget");
        assert!(r.trace(o).ends_with("rt"), "{}", r.trace(o));
        assert!(!r.trace(o).contains("never"), "{}", r.trace(o));

        // 4. bInitialized cleared inside 2-element foreach of process_action_sequence: both iterations complete,
        //    step ends at "after", re-opening bInitialized resumes at "after".
        let o = r.mach();
        set_items(&mut r, o, &[1, 2]);
        let class = r.vm.space.heap.get(o).unwrap().class;
        let gate = r.vm.space.prop(class, "bInitialized").unwrap();
        r.vm.space.write(o, PropAddr::scalar(gate), Value::Bool(true)).unwrap();
        r.goto(o, &["G"]);
        process_action_sequence(&mut r.vm, o, DT).unwrap();
        assert_eq!(r.trace(o), "gg");
        assert_eq!(r.prop(o, "bInitialized"), Value::Bool(false));
        assert!(has_state_code(&mut r.vm, o).unwrap());
        process_action_sequence(&mut r.vm, o, DT).unwrap();
        assert_eq!(r.trace(o), "gg", "still gated");
        r.vm.space.write(o, PropAddr::scalar(gate), Value::Bool(true)).unwrap();
        process_action_sequence(&mut r.vm, o, DT).unwrap();
        assert_eq!(r.trace(o), "ggafter");
        assert!(!has_state_code(&mut r.vm, o).unwrap());

        // 5. GotoLabel inside 2-element foreach (same state and parent state).
        let o = r.mach();
        set_items(&mut r, o, &[1, 2]);
        r.goto(o, &["FGotoLabel"]);
        r.step(o);
        assert_eq!(r.trace(o), "llT");
        assert!(!has_state_code(&mut r.vm, o).unwrap());

        let o = r.mach();
        set_items(&mut r, o, &[1, 2]);
        r.goto(o, &["FGotoParentLabel"]);
        r.step(o);
        assert_eq!(r.trace(o), "bA;pp3");
        assert!(!has_state_code(&mut r.vm, o).unwrap());

        // 6. break (IteratorPop) after Sleep and after PushState inside foreach.
        let o = r.mach();
        set_items(&mut r, o, &[1, 2]);
        r.goto(o, &["FBreakSleep"]);
        r.step(o);
        assert_eq!(r.trace(o), "b");
        assert!(latent_pending(&mut r.vm, o).unwrap());
        r.step(o);
        r.step(o);
        assert_eq!(r.trace(o), "bafter");

        let o = r.mach();
        set_items(&mut r, o, &[1, 2]);
        r.goto(o, &["FBreakPush"]);
        r.step(o);
        assert_eq!(r.trace(o), "bPa;Pu;qPo;Co;after");
        assert_eq!(r.state(o), "FBreakPush");

        // 7. GotoState('RTarget') followed by PushState('Q') inside foreach: end_foreach must NOT overwrite
        //    RTarget's pushed resume entry with FGotoPush's post-loop code position.
        let o = r.mach();
        set_items(&mut r, o, &[1]);
        r.goto(o, &["FGotoPush"]);
        r.step(o);
        assert_eq!(r.state(o), "RTarget");
        assert!(r.trace(o).contains("qPo;Co;rt"), "{}", r.trace(o));
        assert!(!r.trace(o).contains("never"), "{}", r.trace(o));

        // 8. GotoState('RTarget') followed by Stop inside foreach: step() must not wipe RTarget's code position.
        let o = r.mach();
        set_items(&mut r, o, &[1]);
        r.goto(o, &["FGotoStop"]);
        r.step(o);
        assert_eq!(r.state(o), "RTarget");
        assert!(r.trace(o).ends_with("rt"), "{}", r.trace(o));
        assert!(!r.trace(o).contains("never"), "{}", r.trace(o));

        // 9. Hydrogen r1 High: PushState + PopState inside foreach (both via PushedState calling PopState and via
        //    explicit PushState + PopState in the loop body) restores fr.code to orig_code with fr.moved = true;
        //    end_foreach must advance fr.code to `after` instead of re-entering the loop body with an empty iterator.
        let o = r.mach();
        set_items(&mut r, o, &[1, 2]);
        r.goto(o, &["FPushPopEvent"]);
        r.step(o);
        assert_eq!(r.state(o), "FPushPopEvent");
        assert_eq!(r.trace(o), "xPa;pP;Po;Co;xPa;pP;Po;Co;after");
        // A second step must do nothing (Stop reached cleanly, never re-entering the loop body).
        r.step(o);
        assert_eq!(r.trace(o), "xPa;pP;Po;Co;xPa;pP;Po;Co;after");

        let o = r.mach();
        set_items(&mut r, o, &[1, 2]);
        r.goto(o, &["FPushThenPop"]);
        r.step(o);
        assert_eq!(r.state(o), "FPushThenPop");
        assert_eq!(r.trace(o), "iPa;Pu;Po;Co;iPa;Pu;Po;Co;after");
        r.step(o);
        assert_eq!(r.trace(o), "iPa;Pu;Po;Co;iPa;Pu;Po;Co;after");
    }

    /// `find_loaded_event` (review r1 of #570): in state B (extends A), `EndState` is A's, found through the parent
    /// state, as `find_event` finds it; a lookup by B's name alone on the class chain would give Object's. Nothing is
    /// read or written by asking, and an object with no frame whose heap names a state is `None`.
    #[test]
    fn find_loaded_event_follows_the_parent_states_and_writes_nothing() {
        let mut r = start(ParityMode::Off);
        let m = r.mach();
        assert_eq!(find_loaded_event(&r.vm, m, "EndState").unwrap(), Some(r.vm.find_method(r.vm.space.heap.get(m).unwrap().class, "EndState", None).unwrap()), "no state: the class chain");
        r.goto(m, &["B"]);
        let writes = r.vm.space.heap.committed_writes();
        let found = find_loaded_event(&r.vm, m, "EndState").unwrap();
        assert_eq!(r.vm.space.heap.committed_writes(), writes, "write-free");
        let event = find_event(&mut r.vm, m, "EndState").unwrap();
        assert_eq!(found, Some(event));
        assert_eq!(r.vm.function(event.unwrap()).unwrap().path.as_str(), "Core.Mach.A.EndState", "the parent state's");
        let class = r.vm.space.heap.get(m).unwrap().class;
        let b = r.vm.space.names.intern("B");
        let by_name = r.vm.find_loaded_method(class, "EndState", Some(b)).unwrap();
        assert_ne!(by_name, event, "the state name alone misses the parent state");
        let fresh = r.mach();
        r.vm.space.heap.get_mut(fresh).unwrap().state = Some(b);
        assert_eq!(find_loaded_event(&r.vm, fresh, "EndState").unwrap(), None, "the frame would resolve the name");
    }

    #[test]
    fn the_world_functions_send_events_and_report_latent_actions() {
        let mut r = start(ParityMode::Off);
        let m = r.mach();
        assert!(!latent_pending(&mut r.vm, m).unwrap());
        r.goto(m, &["A"]);
        r.step(m);
        assert!(latent_pending(&mut r.vm, m).unwrap());
        assert_eq!(latent_of(&mut r.vm, m).unwrap(), Some(LatentAction::Sleep));
        // A state event through the state chain, a missing one, a gated probe, and a newly settled probe (Bump).
        assert!(find_event(&mut r.vm, m, "EndState").unwrap().is_some());
        let b = r.name("B");
        assert!(send_world_event(&mut r.vm, m, "PausedState", vec![]).unwrap());
        assert!(!send_world_event(&mut r.vm, m, "NoSuchEvent", vec![]).unwrap());
        let end = r.name("EndState");
        r.call("Core.Object.Disable", m, vec![end]).unwrap();
        assert!(!send_world_event(&mut r.vm, m, "EndState", vec![b]).unwrap());
        assert!(send_world_event(&mut r.vm, m, "Bump", vec![]).unwrap());
        let bump = r.name("Bump");
        r.call("Core.Object.Disable", m, vec![bump.clone()]).unwrap();
        assert!(!send_world_event(&mut r.vm, m, "Bump", vec![]).unwrap());
        r.call("Core.Object.Enable", m, vec![bump]).unwrap();
        assert!(send_world_event(&mut r.vm, m, "Bump", vec![]).unwrap());
        assert_eq!(r.trace(m), "bA;1Pa;Bp;Bp;");
        forget(&mut r.vm, m).unwrap();
        assert!(!latent_pending(&mut r.vm, m).unwrap());
    }

    // ---- the installed game (local, ignored) ----------------------------------------------------------------

    type Counts = std::collections::BTreeMap<String, u64>;

    fn bump(n: &mut Counts, key: &str) {
        *n.entry(key.to_string()).or_insert(0) += 1;
    }

    /// Counts how a serialized probe mask (restricted to the ten named probes) compares with the probe functions an
    /// export declares: all of them (`own.0`), and only those with a script (`own.1`).
    fn compare_mask(n: &mut Counts, kind: &str, serialized: u32, own: (u32, u32)) {
        let known: u32 = PROBES.iter().map(|&(_, id)| 1u32 << (id - 300)).sum();
        let s = serialized & known;
        bump(n, &format!("{kind}: compared"));
        if serialized & !known != 0 {
            bump(n, &format!("{kind}: serialized bits outside the ten named probes"));
        }
        if s == own.0 {
            bump(n, &format!("{kind}: serialized == declared probe functions"));
        }
        if s == own.1 {
            bump(n, &format!("{kind}: serialized == declared probe functions with a body"));
        }
        if s != own.0 && s != own.1 {
            bump(n, &format!("{kind}: serialized differs from both"));
        }
        if own.0 != own.1 {
            bump(n, &format!("{kind}: declares a probe function without a body"));
        }
    }

    /// The structural check behind the fitted State layout, and the serialized probe masks against the probe
    /// functions each state and class declares, on the installed code packages (`OW_COOKED`, else the default Steam
    /// folder). Prints counts only and writes nothing. Run with
    /// `cargo test -p ow-vm --lib -- --ignored --nocapture installed`.
    #[test]
    #[ignore = "reads the installed game"]
    fn installed_state_exports_meet_the_fitted_layout() {
        use ow_script::function::{is_function_export, read_function};
        let cooked = std::env::var("OW_COOKED").unwrap_or_else(|_| {
            "C:/Program Files (x86)/Steam/steamapps/common/Borderlands 2/WillowGame/CookedPCConsole".to_string()
        });
        let mut n = Counts::new();
        for package in ow_object::reflect::CODE_PACKAGES {
            let path = std::path::Path::new(&cooked).join(format!("{package}.upk"));
            let pkg = Package::load(&path).unwrap();
            let class_of = |i: i32| -> String {
                match pkg.exports[i as usize - 1].class {
                    0 => "Class".to_string(),
                    c if c < 0 => pkg.imports[(-c - 1) as usize].name.clone(),
                    c => pkg.exports[c as usize - 1].name.clone(),
                }
            };
            // The probe bits of the functions `owner` declares (all of them, and those with a script).
            let declared = |owner: i32| -> (u32, u32) {
                let (mut all, mut with_body) = (0, 0);
                for i in 1..=pkg.exports.len() as i32 {
                    let e = &pkg.exports[i as usize - 1];
                    if e.outer != owner || !is_function_export(&pkg, i) {
                        continue;
                    }
                    if let Some(bit) = probe(&e.name) {
                        all |= bit;
                        if read_function(&pkg, i).is_ok_and(|f| f.has_script()) {
                            with_body |= bit;
                        }
                    }
                }
                (all, with_body)
            };
            for i in 1..=pkg.exports.len() as i32 {
                match class_of(i).as_str() {
                    "State" => {
                        bump(&mut n, "state: exports");
                        let Ok(body) = read_state_body(&pkg, i) else {
                            bump(&mut n, "state: body does not read");
                            continue;
                        };
                        bump(&mut n, "state: body ends at the exact size");
                        compare_mask(&mut n, "state probe mask", body.probe_mask, declared(i));
                        if body.script_size == 0 {
                            continue;
                        }
                        let info = FunctionInfo {
                            index: i,
                            memory_size: body.memory_size,
                            script_offset: body.script_offset,
                            script_size: body.script_size,
                            ..FunctionInfo::default()
                        };
                        let Ok(code) = ow_script::decode::decode(&pkg, &info) else {
                            bump(&mut n, "state: code does not decode");
                            continue;
                        };
                        bump(&mut n, "state: code decodes");
                        if body.label_table == NO_LABEL_TABLE {
                            bump(&mut n, "state: no label table");
                            continue;
                        }
                        let table = u32::from(body.label_table)
                            .checked_sub(1)
                            .and_then(|at| code.statement_at.get(&at))
                            .and_then(|&s| code.statements.get(s))
                            .filter(|s| s.op == op::LABEL_TABLE);
                        let Some(table) = table else {
                            bump(&mut n, "state: label table offset misses");
                            continue;
                        };
                        bump(&mut n, "state: label table offset one past a LabelTable token");
                        for (_, offset) in &table.labels {
                            let lands = u32::try_from(*offset)
                                .is_ok_and(|o| code.statement_at.contains_key(&o));
                            bump(
                                &mut n,
                                if lands {
                                    "state: label on a statement"
                                } else {
                                    "state: label off a statement"
                                },
                            );
                        }
                    }
                    "Class" => match read_class_state_part(&pkg, i) {
                        Ok(body) => {
                            compare_mask(&mut n, "class probe mask", body.probe_mask, declared(i))
                        }
                        Err(_) => bump(&mut n, "class: state part does not read"),
                    },
                    _ => {}
                }
            }
        }
        for (k, v) in &n {
            println!("{k}: {v}");
        }
    }

    // ---- PushState and PopState -----------------------------------------------------------------------------

    #[test]
    fn push_state_pauses_and_pop_state_resumes_where_the_code_was() {
        let mut r = start(ParityMode::Off);
        let m = r.mach();
        r.goto(m, &["P"]);
        // P: "p", PushState('Q') (Paused, Pushed), restart in Q: "q", PopState() (Popped, Continued), restart in P
        // after the PushState: "r", Stop.
        r.step(m);
        assert_eq!(r.trace(m), "pPa;Pu;qPo;Co;r");
        assert_eq!(r.state(m), "P");
    }

    #[test]
    fn the_push_stack_counts_for_is_in_state_and_goto_state_empties_it() {
        let mut r = start(ParityMode::Off);
        let m = r.mach();
        r.goto(m, &["P"]);
        let (q, p) = (r.name("Q"), r.name("P"));
        r.call("Core.Object.PushState", m, vec![q.clone()]).unwrap();
        assert_eq!(r.trace(m), "Pa;Pu;");
        assert_eq!(r.state(m), "Q");
        assert!(!r.in_state(m, "P", false));
        assert!(r.in_state(m, "P", true));
        // A state already on the stack, or the current one, is not pushed again.
        r.call("Core.Object.PushState", m, vec![q]).unwrap();
        r.call("Core.Object.PushState", m, vec![p]).unwrap();
        assert_eq!(r.trace(m), "Pa;Pu;");
        // bKeepStack keeps it.
        r.goto_with(m, "A", false, true);
        assert!(r.in_state(m, "P", true));
        // Without it, every pushed state is popped (PoppedState, no ContinuedState) before EndState.
        r.goto(m, &["B"]);
        assert!(!r.in_state(m, "P", true));
        assert_eq!(r.trace(m), "Pa;Pu;bA;Po;bA;");
        assert_eq!(r.state(m), "B");
    }

    #[test]
    fn pop_state_with_pop_all_empties_the_stack() {
        let mut r = start(ParityMode::Off);
        let m = r.mach();
        r.goto(m, &["C"]);
        let (p, q) = (r.name("P"), r.name("Q"));
        r.call("Core.Object.PushState", m, vec![p]).unwrap();
        r.call("Core.Object.PushState", m, vec![q]).unwrap();
        assert_eq!(r.state(m), "Q");
        r.call("Core.Object.PopState", m, vec![Value::Bool(true)]).unwrap();
        assert_eq!(r.state(m), "A", "C's BeginState went to A before the pushes");
        assert!(r.trace(m).ends_with("Po;Co;Po;Co;"), "{}", r.trace(m));
        // Nothing pushed: nothing happens.
        r.call("Core.Object.PopState", m, vec![]).unwrap();
        assert_eq!(r.state(m), "A");
    }

    // ---- Enable, Disable and the probe mask -----------------------------------------------------------------

    #[test]
    fn disable_gates_a_probe_until_the_next_switch_and_enable_needs_a_definition() {
        let mut r = start(ParityMode::Off);
        let m = r.mach();
        // No frame yet: every event is sent.
        assert!(probe_enabled(&mut r.vm, m, "Tick").unwrap());
        r.goto(m, &["A"]);
        assert!(probe_enabled(&mut r.vm, m, "Tick").unwrap(), "A defines Tick");
        let tick = r.name("Tick");
        r.call("Core.Object.Disable", m, vec![tick.clone()]).unwrap();
        assert!(!probe_enabled(&mut r.vm, m, "Tick").unwrap());
        r.call("Core.Object.Enable", m, vec![tick.clone()]).unwrap();
        assert!(probe_enabled(&mut r.vm, m, "Tick").unwrap());
        // EndState disabled: A -> B sends no EndState; the switch rebuilds the mask, so BeginState is sent.
        let end = r.name("EndState");
        r.call("Core.Object.Disable", m, vec![end]).unwrap();
        r.goto(m, &["B"]);
        assert_eq!(r.trace(m), "bA;bA;");
        // In P nothing defines Tick: Enable cannot set it.
        r.goto(m, &["P"]);
        r.call("Core.Object.Enable", m, vec![tick]).unwrap();
        assert!(!probe_enabled(&mut r.vm, m, "Tick").unwrap());
        // Not a probe: logged with the record's text; any other event is always sent.
        let foo = r.name("Foo");
        r.call("Core.Object.Enable", m, vec![foo]).unwrap();
        assert_eq!(r.vm.log, vec!["Enable: 'Foo' is not a probe function".to_string()]);
        assert!(probe_enabled(&mut r.vm, m, "Foo").unwrap());
        r.vm.log.clear();

        // All 22 newly settled probe names (300..=331): accepted without NotRead and without warning log.
        r.goto(m, &["A"]);
        let newly_settled = [
            "HitWall",
            "Falling",
            "Landed",
            "Bump",
            "BaseChange",
            "Attach",
            "Detach",
            "EncroachingOn",
            "EncroachedBy",
            "MayFall",
            "SeePlayer",
            "EnemyNotVisible",
            "HearNoise",
            "UpdateEyeHeight",
            "SeeMonster",
            "SpecialHandling",
            "BotDesireability",
            "NotifyBump",
            "NotifyLanded",
            "NotifyHitWall",
            "UnusedProbe",
            "All",
        ];
        for name in newly_settled {
            let v = r.name(name);
            r.call("Core.Object.Disable", m, vec![v.clone()]).unwrap();
            assert!(!probe_enabled(&mut r.vm, m, name).unwrap(), "{name} disabled");
            r.call("Core.Object.Enable", m, vec![v]).unwrap();
            let expected = name == "Bump"; // Mach declares Bump; the others are unimplemented on Mach/A.
            assert_eq!(probe_enabled(&mut r.vm, m, name).unwrap(), expected, "{name} enable");
            assert_eq!(send_world_event(&mut r.vm, m, name, vec![]).unwrap(), expected, "{name} send");
        }
        assert!(r.vm.log.is_empty(), "none of the 22 probes should log: {:?}", r.vm.log);

        // All (331) has NO wildcard behavior: Disable('All') leaves Tick/EndState enabled, and Enable('All') does
        // not re-enable Tick/EndState after they were disabled.
        let all = r.name("All");
        let tick = r.name("Tick");
        let end = r.name("EndState");
        assert!(probe_enabled(&mut r.vm, m, "Tick").unwrap());
        assert!(probe_enabled(&mut r.vm, m, "EndState").unwrap());
        r.call("Core.Object.Disable", m, vec![all.clone()]).unwrap();
        assert!(probe_enabled(&mut r.vm, m, "Tick").unwrap(), "Disable('All') must not disable Tick");
        assert!(probe_enabled(&mut r.vm, m, "EndState").unwrap(), "Disable('All') must not disable EndState");
        r.call("Core.Object.Disable", m, vec![tick]).unwrap();
        r.call("Core.Object.Disable", m, vec![end]).unwrap();
        r.call("Core.Object.Enable", m, vec![all]).unwrap();
        assert!(!probe_enabled(&mut r.vm, m, "Tick").unwrap(), "Enable('All') must not enable Tick");
        assert!(!probe_enabled(&mut r.vm, m, "EndState").unwrap(), "Enable('All') must not enable EndState");
    }

    // ---- Reference mode keeps the C++ stand-in --------------------------------------------------------------

    #[test]
    fn under_reference_no_state_code_runs_and_the_new_natives_stay_unbound() {
        let mut r = start(ParityMode::Reference);
        let m = r.mach();
        r.goto(m, &["A"]);
        assert_eq!(r.trace(m), "bA;");
        process_state(&mut r.vm, m, DT).unwrap();
        assert_eq!(r.trace(m), "bA;", "the C++ runs no state code");
        let q = r.name("Q");
        let f = r.vm.find_function("Core.Object.PushState").unwrap();
        assert!(matches!(r.vm.call(f, Some(m), vec![q]), Err(VmError::UnboundNative(_))));
        let f = r.vm.find_function("Core.Actor.Sleep").unwrap();
        assert!(matches!(
            r.vm.call(f, Some(m), vec![Value::Float(1.0)]),
            Err(VmError::UnboundNative(_))
        ));
        assert!(probe_enabled(&mut r.vm, m, "Bump").unwrap(), "no probe mask in the C++");
        assert!(probe_enabled(&mut r.vm, m, "All").unwrap(), "no probe mask in the C++");
        let all = r.name("All");
        r.call("Core.Object.Disable", m, vec![all]).unwrap();
        assert!(send_world_event(&mut r.vm, m, "Bump", vec![]).unwrap(), "Reference ignores probe mask");
    }

    #[test]
    fn is_destroyed_rejects_static_array_b_delete_me_write_free() {
        use ow_object::layout::PropertyDecl;
        let mut r = start(ParityMode::Off);
        let obj_cls = r.vm.find_class("Core.Object").unwrap();
        let mut decl = PropertyDecl::new(r.vm.space.names.intern("bDeleteMe"), PropKind::Bool);
        decl.array_dim = 2;
        let bad_cls = r
            .vm
            .space
            .classes
            .define("Test.StaticDeleteMeActor", Some(obj_cls), vec![decl])
            .unwrap();
        let obj = r
            .vm
            .space
            .alloc(bad_cls, "BadActor", None, ow_object::heap::Origin::Runtime)
            .unwrap();
        let before = r.vm.space.heap.committed_writes();
        match process_state(&mut r.vm, obj, DT) {
            Err(VmError::Script { message, .. }) => assert!(message.contains("bDeleteMe"), "{message}"),
            other => panic!("expected VmError::Script for static-array bDeleteMe, got {other:?}"),
        }
        assert_eq!(r.vm.space.heap.committed_writes(), before, "static-array refusal must be write-free");
    }

    #[test]
    fn process_action_sequence_rejects_non_scalar_gate_flags_write_free() {
        use ow_object::layout::PropertyDecl;
        let mut r = start(ParityMode::Off);
        let obj_cls = r.vm.find_class("Core.Object").unwrap();

        // 1. Static-array bInitialized[2] must fail write-free.
        let mut bad_init = PropertyDecl::new(r.vm.space.names.intern("bInitialized"), PropKind::Bool);
        bad_init.array_dim = 2;
        let bad_init_cls = r
            .vm
            .space
            .classes
            .define("Test.StaticInitAction", Some(obj_cls), vec![bad_init])
            .unwrap();
        let o_init = r
            .vm
            .space
            .alloc(bad_init_cls, "BadInit", None, ow_object::heap::Origin::Runtime)
            .unwrap();
        let before = r.vm.space.heap.committed_writes();
        match process_action_sequence(&mut r.vm, o_init, DT) {
            Err(VmError::Script { message, .. }) => assert!(message.contains("bInitialized"), "{message}"),
            other => panic!("expected VmError::Script for static-array bInitialized, got {other:?}"),
        }
        assert_eq!(r.vm.space.heap.committed_writes(), before, "bInitialized refusal must be write-free");

        // 2. Static-array bDoWorkFinished[2] must fail write-free.
        let good_init = PropertyDecl::new(r.vm.space.names.intern("bInitialized"), PropKind::Bool);
        let mut bad_fin_arr = PropertyDecl::new(r.vm.space.names.intern("bDoWorkFinished"), PropKind::Bool);
        bad_fin_arr.array_dim = 2;
        let bad_fin_cls = r
            .vm
            .space
            .classes
            .define("Test.StaticFinishedAction", Some(obj_cls), vec![good_init, bad_fin_arr])
            .unwrap();
        let o_fin = r
            .vm
            .space
            .alloc(bad_fin_cls, "BadFinArr", None, ow_object::heap::Origin::Runtime)
            .unwrap();
        let before = r.vm.space.heap.committed_writes();
        match process_action_sequence(&mut r.vm, o_fin, DT) {
            Err(VmError::Script { message, .. }) => assert!(message.contains("bDoWorkFinished"), "{message}"),
            other => panic!("expected VmError::Script for static-array bDoWorkFinished, got {other:?}"),
        }
        assert_eq!(r.vm.space.heap.committed_writes(), before, "bDoWorkFinished array refusal must be write-free");

        // 3. Non-bool bDoWorkFinished (Int) must fail write-free.
        let good_init2 = PropertyDecl::new(r.vm.space.names.intern("bInitialized"), PropKind::Bool);
        let bad_fin_int = PropertyDecl::new(r.vm.space.names.intern("bDoWorkFinished"), PropKind::Int);
        let bad_fin_int_cls = r
            .vm
            .space
            .classes
            .define("Test.IntFinishedAction", Some(obj_cls), vec![good_init2, bad_fin_int])
            .unwrap();
        let o_fin_int = r
            .vm
            .space
            .alloc(bad_fin_int_cls, "BadFinInt", None, ow_object::heap::Origin::Runtime)
            .unwrap();
        let before = r.vm.space.heap.committed_writes();
        match process_action_sequence(&mut r.vm, o_fin_int, DT) {
            Err(VmError::Script { message, .. }) => assert!(message.contains("bDoWorkFinished"), "{message}"),
            other => panic!("expected VmError::Script for non-bool bDoWorkFinished, got {other:?}"),
        }
        assert_eq!(r.vm.space.heap.committed_writes(), before, "bDoWorkFinished kind refusal must be write-free");
    }

    #[test]
    fn skipped_state_gate_properties_refuse_write_free_with_not_read() {
        use ow_core::{Missing, ObjectPath};
        use ow_package::testkit::{Export, ints};

        let mut s = ScriptToy::with_imports(&["Class", "BoolProperty", "ByteProperty", "IntProperty", "FloatProperty"]);
        let core_pkg = s.p.add_import("Core", "Package", 0, "Core");
        let mach_cls = s.p.add_import("Core", "Class", core_pkg, "Remote");
        let act_cls = s.class("SkipAction", mach_cls);
        s.prop("Bool", act_cls, "bInitialized", 0, 0);
        s.prop("Bool", act_cls, "bDoWorkFinished", 0, 0);

        // 1. Direct skip on Role (FloatProperty for ByteProperty).
        let mut role_body = ints(&[0]);
        role_body.extend(s.p.tag("Role", "FloatProperty", &3.0f32.to_le_bytes()));
        role_body.extend_from_slice(&s.none);
        s.p.add_export(mach_cls, "MachSkippedRole", role_body);

        // 2. Direct skip on bDeleteMe (IntProperty for BoolProperty).
        let mut del_body = ints(&[0]);
        del_body.extend(s.p.tag("bDeleteMe", "IntProperty", &1i32.to_le_bytes()));
        del_body.extend_from_slice(&s.none);
        s.p.add_export(mach_cls, "MachSkippedDeleteMe", del_body);

        // 3. Inherited archetype skip on bInitialized (IntProperty for BoolProperty).
        let mut arch_body = ints(&[0]);
        arch_body.extend(s.p.tag("bInitialized", "IntProperty", &1i32.to_le_bytes()));
        arch_body.extend_from_slice(&s.none);
        let arch = s.p.add_export(act_cls, "ActArchSkippedInit", arch_body);
        let mut child_body = ints(&[0]);
        child_body.extend_from_slice(&s.none);
        let mut child_exp = Export::new(act_cls, "ActChildInheritInit", child_body);
        child_exp.archetype = arch;
        s.p.add_export_with(child_exp);

        let skip_bytes = s.build();
        let core_bytes = package();
        let dir = std::env::temp_dir().join(format!(
            "ow-vm-states-skip-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let defs = DefStore::from_synthetic(
            &dir,
            &[("Core.upk", core_bytes.as_slice()), ("SkipStates.upk", skip_bytes.as_slice())],
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .unwrap();
        let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
        crate::natives_core::register(&mut vm).unwrap();
        vm.find_class("Core.Remote").unwrap();
        vm.find_class("SkipStates.SkipAction").unwrap();

        // Case 1: skipped bDeleteMe refuses write-free on process_state.
        let o_del = vm.defs.find(&mut vm.space, &ObjectPath::parse("SkipStates.MachSkippedDeleteMe").unwrap()).unwrap().unwrap();
        let w0 = vm.space.heap.committed_writes();
        let err = process_state(&mut vm, o_del, DT).unwrap_err();
        assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "bDeleteMe skip: {err:?}");
        assert_eq!(vm.space.heap.committed_writes(), w0);

        // Case 2: skipped Role refuses write-free on process_state once state code is pending.
        let o_role = vm.defs.find(&mut vm.space, &ObjectPath::parse("SkipStates.MachSkippedRole").unwrap()).unwrap().unwrap();
        let a_name = vm.space.names.intern("A");
        goto_state(&mut vm, o_role, Some(a_name), NameId::NONE, false, false).unwrap();
        let w0 = vm.space.heap.committed_writes();
        let err = process_state(&mut vm, o_role, DT).unwrap_err();
        assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "Role skip: {err:?}");
        assert_eq!(vm.space.heap.committed_writes(), w0);

        // Case 3: inherited archetype skip on bInitialized refuses write-free on process_action_sequence.
        let o_act = vm.defs.find(&mut vm.space, &ObjectPath::parse("SkipStates.ActChildInheritInit").unwrap()).unwrap().unwrap();
        goto_state(&mut vm, o_act, Some(a_name), NameId::NONE, false, false).unwrap();
        let w0 = vm.space.heap.committed_writes();
        let err = process_action_sequence(&mut vm, o_act, DT).unwrap_err();
        assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "bInitialized skip: {err:?}");
        assert_eq!(vm.space.heap.committed_writes(), w0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn goto_label_in_function_moves_or_clears_active_state_frame() {
        let mut r = start(ParityMode::Off);
        let m = r.mach();
        r.goto(m, &["A"]);
        r.step(m);
        // State A ran "1" and entered Sleep (latent action active).
        assert_eq!(r.trace(m), "bA;1");
        assert!(latent_of(&mut r.vm, m).unwrap().is_some());
        // Match: clears pending latent and repositions StateFrame cursor to label "Next".
        let next = r.name("Next");
        goto_label_in_function(&mut r.vm, m, &next).unwrap();
        assert!(latent_of(&mut r.vm, m).unwrap().is_none(), "pending latent cleared");
        r.step(m);
        assert_eq!(r.trace(m), "bA;13", "state stepped from label Next");
        // Miss: clears StateFrame cursor and logs warning; next step executes nothing.
        let missing = r.name("Missing");
        goto_label_in_function(&mut r.vm, m, &missing).unwrap();
        assert!(
            r.vm.log.iter().any(|l| l == "GotoLabel (Missing): Label not found"),
            "{:?}",
            r.vm.log
        );
        r.step(m);
        assert_eq!(r.trace(m), "bA;13", "state cursor cleared on miss");
    }
}
