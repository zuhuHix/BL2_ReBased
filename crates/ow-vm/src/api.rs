//! Owner: lane W2-VMAPI. The VM contract of architecture section 3.8: [`Vm`], [`NativeCall`], [`NativeFn`],
//! [`NativePack`], [`StubPolicy`], and the [`WorldHooks`] trait (globals, game info, engine queries) that this lane
//! freezes and `ow-world` implements, held as a service `Rc<RefCell<dyn WorldHooks>>`.
//!
//! **What is here.** A VM that owns everything a native needs (architecture 3.9): the object space, the definition
//! store, the attribute system as `Rc`, the game RNG streams, the attribute global slots, the simulation clock and the
//! parity mode, which the caller passes in as a value (library code never reads `OW_PARITY`). It keeps a function
//! table, registers natives, iterators and script overrides, holds services, and calls a native directly. `Vm` itself
//! implements [`ow_attr::api::AttrWorld`], so the attribute system evaluates against the running world through
//! `EvalCx::new(&mut vm)`.
//!
//! **The interpreter** is [`crate::interp`] (W3-INTERP): [`Vm::run_frame`] runs one bytecode frame there, and
//! [`Vm::find_function`] / [`Vm::find_class`] load functions and classes from the code packages of the definition
//! store (`DefStore::code_mut`) when they are not declared yet. A script function declared by hand
//! ([`Vm::declare_function`], no package export behind it) has no bytecode: calling it without an override is still
//! `NotYet { NotPorted }`. With a store that holds no packages at all, an undeclared path is `NotYet { LayerAbsent }`
//! as before. `instantiate_export` waits for `ow_object::prefix` (W3-DECODE). The typed let of an attribute (opcode
//! 0x5F) converts the right-hand side with the VM's own assignment rule (`interp.cpp:511-522`) **before** it calls
//! `ow_attr::let_base`, which refuses a right-hand side of another kind.
//!
//! **Single-threaded on purpose** (decision D18): the VM holds `Rc` values and is `!Send`; a compile-time check
//! below stops the build if that changes.
//!
//! **The borrow rule for natives.** A native reaches services through `call.vm.service::<T>()`, borrows the cell for
//! a short scope and never across [`NativeCall::call_script`] (checked: any call while a service is borrowed is
//! [`VmError::ServiceBorrowed`]). To use the attribute system from a native, clone the `Rc` out first, then lend
//! the whole VM: `let attrs = call.vm.attrs.clone(); attrs.value_of(a, Some(s), None, &mut EvalCx::new(call.vm))`.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

use ow_attr::AttributeSystem;
use ow_attr::api::{AttrError, AttrWorld, EngineQuery, GlobalSlots, NumForms, WorldParts};
use ow_core::rand::{CrtStream, GameRng, Rand15};
use ow_core::sim::SimClock;
use ow_core::{DetMap, DetSet, NotYet, ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_object::heap::{HeapError, ObjectSpace, Origin};
use ow_object::ids::{ClassId, FuncId, ObjRef, PropId};
use ow_object::layout::{LayoutError, PropertyDecl};
use ow_object::value::Value;

use crate::error::VmError;

#[path = "interface_read_only.rs"]
mod interface_read_only;
pub use interface_read_only::{
    DISPATCH_RECORD, READ_ONLY_RECORD, RO_INTERFACE_FALLBACK_ENABLED_LINE,
    RO_INTERFACE_FALLBACK_KEY, ReadOnlyInterfaceFallback, enable_read_only_interface_fallback,
};
use crate::services::Services;

// ---------------------------------------------------------------------------------------------------------------
// The upward hook
// ---------------------------------------------------------------------------------------------------------------

/// The one upward hook the VM's [`AttrWorld`] implementation calls; frozen by W2-VMAPI, implemented by `ow-world`.
///
/// Held as a service (`Rc<RefCell<dyn WorldHooks>>`, [`Vm::set_world_hooks`]): the VM clones the `Rc` out of its
/// service map, borrows it, and passes its own parts, so no borrow of the map is live. The hooks get the object
/// space and the store, not the VM, so they cannot run script. Balance state (region stages, playthrough) is not
/// part of this trait: it is a separate service whose type lives in `ow-world` (it names `ow-balance` types, which
/// `ow-vm` may not).
///
/// The running game always has a globals object and a game info object (`progression.cpp:84,87`), so both answer an
/// object or an error, never "none".
pub trait WorldHooks {
    /// The engine globals object (`AttrWorld::globals`).
    fn globals(&mut self, w: WorldParts<'_>) -> Result<ObjRef, AttrError>;
    /// The engine globals object, `Ok(None)` when the world supports one but has none (`AttrWorld::globals_object`,
    /// review r1 of #458). The default cannot tell, so it is [`WorldHooks::globals`] as `Some`.
    fn globals_object(&mut self, w: WorldParts<'_>) -> Result<Option<ObjRef>, AttrError> {
        self.globals(w).map(Some)
    }
    /// The game info object (`AttrWorld::game_info`).
    fn game_info(&mut self, w: WorldParts<'_>) -> Result<ObjRef, AttrError>;
    /// An engine query of a context resolver (`AttrWorld::engine_query`). `Ok(None)`: ran, found nothing.
    fn engine_query(
        &mut self,
        q: EngineQuery,
        source: ObjRef,
        w: WorldParts<'_>,
    ) -> Result<Option<ObjRef>, AttrError>;
}

/// The represented engine world's first WorldInfo, or an explicitly absent world (`Ok(None)`).
/// An unrepresented world must return an error. Installed by the world owner; a VM without this query cannot
/// infer absence from a missing service or from its simulation clock. UNVERIFIED: NATIVE_RESOURCE_POOL_IDLE.md.
#[derive(Debug, Clone, Copy)]
pub struct WorldTimeQuery(pub fn(&Vm) -> Result<Option<ObjRef>, VmError>);

/// Registration key for [`GoldenKeyBalance`].
pub const GOLDEN_KEY_BALANCE_KEY: &str = "GoldenKeyBalance";
/// Harness input line logged when [`enable_golden_key_balance`] is enabled in `ParityMode::Off`.
pub const GOLDEN_KEY_BALANCE_ENABLED_LINE: &str =
    "harness input: opt-in Off-mode AttrWorld golden-key balance (form == 3) enabled (UNVERIFIED)";

/// Opt-in `ParityMode::Off` service backing `AttrWorld` golden-key currency queries (`form == 3`,
/// **UNVERIFIED** in game). Default off: both `ParityMode::Reference` and unconfigured `ParityMode::Off`
/// keep their existing behavior (including `NotRead` / `NotPorted` refusals in `Off`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GoldenKeyBalance {
    count: i32,
}

impl GoldenKeyBalance {
    /// Creates a balance clamped to non-negative counts.
    pub fn new(count: i32) -> Self {
        GoldenKeyBalance {
            count: count.max(0),
        }
    }

    pub fn count(&self) -> i32 {
        self.count
    }

    pub fn set(&mut self, count: i32) {
        self.count = count.max(0);
    }
}

/// Enables [`GoldenKeyBalance`] in `ParityMode::Off`, logging [`GOLDEN_KEY_BALANCE_ENABLED_LINE`].
/// Refuses in `ParityMode::Reference` or if already enabled.
pub fn enable_golden_key_balance(
    vm: &mut Vm,
    initial_keys: i32,
) -> Result<Rc<RefCell<GoldenKeyBalance>>, VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: GOLDEN_KEY_BALANCE_KEY.to_string(),
            reason: "golden-key balance fallback is Off-mode only; Reference binds nothing",
        });
    }
    let service = vm.add_service(GoldenKeyBalance::new(initial_keys))?;
    vm.log.push(GOLDEN_KEY_BALANCE_ENABLED_LINE.to_string());
    Ok(service)
}

// ---------------------------------------------------------------------------------------------------------------
// Policies and limits
// ---------------------------------------------------------------------------------------------------------------

/// What a call of something with no implementation does. Each command chooses one (architecture 3.8, "Stub policy
/// per command"):
///
/// | Command | Policy |
/// |---|---|
/// | `--native`, `--native-args`, `--native-selftest` | `LogAndZero` (`natives_test.py:16-20`, status `unimplemented`) |
/// | `--run`, `--run-batch` | `LogAndZero` (`vm_test.py:818`, an iterator native with nothing bound) |
/// | `--native-census`, `--vm-sweep` | `LogAndZero` (`vm_test.py:886-889`, a stub counted once) |
/// | `--behavior-run`, `--kismet-run`, `--mission-run`, `--slice-run`, `--combat-run`, `--inventory-move`, `--mover-event`, every `ow-host` world | `Refuse { allow }`, the allow list with a reason per entry kept by the command |
///
/// The logged zero result of the exploration commands is their declared behaviour (the Phase 2 harness), not a
/// stand-in for a game rule. [`Vm::new`] starts with `Refuse` and an empty allow list, so a VM nobody configured fails
/// loudly on the first unbound native.
///
/// **Every stub site goes through the policy**, not only unbound natives. Each consults [`StubPolicy::allows_stub`]
/// with the key below, logs the C++ text when allowed, and is [`VmError::UnboundNative`] (carrying the key) under
/// `Refuse` otherwise. The interpreter (W3-INTERP) calls `Vm::stub_site(key, text)` for the five sites that are its:
///
/// | Site (C++) | Key | Logged text |
/// |---|---|---|
/// | unbound native (`interp.cpp:692`, here in `Vm::call`) | the native key `Class.Name(types)` | `UNIMPLEMENTED <key>` |
/// | function name not found on the object (`interp.cpp:634`) | `<Class>.<Name>` | `UNIMPLEMENTED function <Class>.<Name>` |
/// | native index with no function (`interp.cpp:663`) | `native index <n>` (decimal) | `UNIMPLEMENTED native index <n>` |
/// | primitive cast not handled (`interp.cpp:217`) | `primitive cast 0x<hh>` (two lower-case hex digits) | `UNIMPLEMENTED primitive cast 0x<hh>` |
/// | `DynArraySort` (`interp.cpp:467`) | `DynArraySort` | `UNIMPLEMENTED DynArraySort` |
/// | `foreach` over an iterator native with no iterator bound (`interp.cpp:866`) | the iterator native's key | `UNIMPLEMENTED native iterator (foreach over an engine iterator)` |
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StubPolicy {
    /// Log the site's text, leave the out arguments as they are and return the zero value (the return type's, or None
    /// for a function with no return value).
    LogAndZero,
    /// A stub site is [`VmError::UnboundNative`], except the keys in `allow`, which are stubbed as under
    /// `LogAndZero`.
    Refuse { allow: BTreeSet<String> },
}

impl StubPolicy {
    /// `Refuse` with nothing allowed.
    pub fn refuse_all() -> Self {
        StubPolicy::Refuse {
            allow: BTreeSet::new(),
        }
    }

    /// Whether the stub site `key` may run as a logged zero-result stub.
    pub fn allows_stub(&self, key: &str) -> bool {
        match self {
            StubPolicy::LogAndZero => true,
            StubPolicy::Refuse { allow } => allow.contains(key),
        }
    }
}

/// The VM's run limits.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Executed steps per top-level call, as the C++ `Runtime::stepLimit` (5,000,000). Every call counts one step;
    /// the interpreter (W3-INTERP) adds one per executed expression through [`Vm::tick`], as the C++ `Interp::tick`.
    pub step_limit: u64,
    /// Nested bytecode frames, as the C++ `MAX_CALL_DEPTH` (200). The counter lives in the `Vm`, so it carries
    /// through a native's call back into script, as the C++ interpreter's `depth` does. Natives and script functions
    /// a binding overrides are not counted (C++ checks the depth only before making a bytecode frame).
    pub max_call_depth: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            step_limit: 5_000_000,
            max_call_depth: 200,
        }
    }
}

/// How many objects may be answering one `QueryInterface` question at once ([`Vm::query_interface`]).
pub const MAX_INTERFACE_DEPTH: usize = 64;

/// The call census, off unless [`Vm::census`] is `Some` (the C++ `countCalls` counters, `vm.hpp`). Keys are function
/// paths; counters accumulate until the caller clears them. `DetMap` because the C++ counters are `std::map` and
/// the census output prints them in key order.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CallCensus {
    /// Script functions entered (a script function a binding overrides counts here, as in C++).
    pub script_calls: DetMap<String, u64>,
    /// Natives that ran an implementation.
    pub native_calls: DetMap<String, u64>,
    /// Natives with no implementation that ran as a logged stub (or were refused).
    pub stub_calls: DetMap<String, u64>,
    /// Script function -> context expressions whose object was None (filled by the interpreter, W3-INTERP).
    pub none_contexts: DetMap<String, u64>,
}

// ---------------------------------------------------------------------------------------------------------------
// Functions
// ---------------------------------------------------------------------------------------------------------------

/// One function the VM can call, as the loader (W3-INTERP) or a test declares it.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct FunctionDecl {
    /// `Package.Class.Function` (C++ `Function::path`); unique in one VM, compared case-insensitively.
    pub path: ObjectPath,
    /// The class that declares it (or owns the state it is declared in).
    pub owner: Option<ClassId>,
    /// The registry key `Class.Name(type,type)` for a native (C++ `Function::nativeKey`, built by the loader exactly
    /// as `vm.cpp:600-606` does); `None` for a script function.
    pub native_key: Option<String>,
    /// `static` (C++ `FUNC_Static`).
    pub is_static: bool,
    /// Parameters in declaration order, return value excluded; `PropertyDecl::is_out` / `is_optional` hold.
    pub params: Vec<PropertyDecl>,
    /// The return value, if any.
    pub result: Option<PropertyDecl>,
}

impl FunctionDecl {
    /// A script function (no native key).
    pub fn script(path: ObjectPath) -> Self {
        FunctionDecl {
            path,
            owner: None,
            native_key: None,
            is_static: false,
            params: Vec::new(),
            result: None,
        }
    }

    /// A native function with its registry key.
    pub fn native(path: ObjectPath, key: impl Into<String>) -> Self {
        FunctionDecl {
            native_key: Some(key.into()),
            ..FunctionDecl::script(path)
        }
    }

    pub fn with_owner(mut self, owner: ClassId) -> Self {
        self.owner = Some(owner);
        self
    }

    pub fn with_static(mut self, is_static: bool) -> Self {
        self.is_static = is_static;
        self
    }

    pub fn with_params(mut self, params: Vec<PropertyDecl>) -> Self {
        self.params = params;
        self
    }

    pub fn with_result(mut self, result: PropertyDecl) -> Self {
        self.result = Some(result);
        self
    }

    /// Whether it is native (has a registry key).
    pub fn is_native(&self) -> bool {
        self.native_key.is_some()
    }

    /// The registry key of a native, the path of a script function: what the stub log line names.
    pub fn display_key(&self) -> &str {
        self.native_key.as_deref().unwrap_or(self.path.as_str())
    }
}

/// The package part of a function's dispatch key: the first component of its path, lowercased (paths compare
/// case-insensitively).
fn package_key(d: &FunctionDecl) -> String {
    d.path.package().to_ascii_lowercase()
}

struct Function {
    decl: FunctionDecl,
    /// A host binding that runs instead of the bytecode (`override_script`).
    binding: Option<NativeFn>,
    /// A host wrapper that runs around the bytecode (`wrap_script`).
    wrap: Option<ScriptWrapFn>,
}

// ---------------------------------------------------------------------------------------------------------------
// Natives
// ---------------------------------------------------------------------------------------------------------------

/// A native implementation: reads its arguments from the call, may write `out` arguments and returns the result
/// (`Value::None` for a function with no return value).
pub type NativeFn = Rc<dyn Fn(&mut NativeCall<'_>) -> Result<Value, VmError>>;

/// A class's own answer to `Object.QueryInterface` (the engine asks the object's class for it; lane
/// IMPL-PAWN-AI-INTERFACE, decision 2026-11-19-62): called with the asked object and the interface class, `Ok(None)`
/// for no answer. Registered per class with [`Vm::register_interface_rule`]; an object of a class with none (and no
/// parent with one) answers by [`Vm::plain_interface`].
pub type InterfaceRuleFn = Rc<dyn Fn(&mut Vm, ObjRef, ClassId) -> Result<Option<ObjRef>, VmError>>;

/// The read-only form of a class's `QueryInterface` answer (lane IMPL-GEARBOXMIND-QUERYINTERFACE,
/// NATIVE_GEARBOXMIND_QUERYINTERFACE.md section 5): it sees the VM by shared reference, so it writes, loads and draws
/// nothing except through a service or the world hooks ([`Vm::service`] and the world hooks hand out shared cells),
/// which these rules do not touch (review r1 of #602, item 5); the questions being answered travel in
/// [`InterfaceAsking`]. Registered with
/// [`Vm::register_read_only_interface_rule`] and dispatched by [`Vm::query_interface_read_only`].
pub type ReadOnlyInterfaceRuleFn =
    Rc<dyn Fn(&Vm, &mut InterfaceAsking, ObjRef, ClassId) -> Result<Option<ObjRef>, VmError>>;

/// The questions a read-only `QueryInterface` chain is answering, outermost first: the dispatch guard's (object,
/// interface) pairs, and a rule's own marks (a rule name and the object it marks, such as `Controller`'s guard keyed by
/// the controller alone).
#[derive(Debug, Default, Clone)]
pub struct InterfaceAsking {
    pub asking: Vec<(ObjRef, ClassId)>,
    pub marks: Vec<(&'static str, ObjRef)>,
}

/// The body a [`ScriptWrapFn`] is given: it runs the wrapped function's own bytecode with the call's arguments, once,
/// on the call's own VM, and only while no service is borrowed (another VM, or a second run, is a script error).
pub type ScriptBody<'b> = dyn FnMut(&mut Vm) -> Result<CallResult, VmError> + 'b;

/// A host wrapper around a script function's bytecode ([`Vm::wrap_script`], lane IMPL-SETTINGS-FILL, review r1 of
/// #464): it is given the call's receiver, may act before and after the body, and sees the body's result, error
/// included. The body is the
/// function's own script, unchanged.
pub type ScriptWrapFn = Rc<dyn Fn(&mut Vm, Option<ObjRef>, &mut ScriptBody<'_>) -> Result<CallResult, VmError>>;

/// What an engine iterator native (`Actor.AllActors`, `Actor.DynamicActors`, `InventoryActors`, `ItemActors`) gives
/// a `foreach`: either an upfront `items` list or an incremental [`IteratorStep`] pulled one element at a time, each
/// value assigned to the call's out parameter `out_param` (C++ `IteratorResult`). An optional [`IteratorGuard`] runs
/// at each `IteratorNext`, after the body and before the next element (lane IMPL-UPDATEAMMOCOUNTS: an iterator whose
/// game counterpart re-reads its source can refuse when the body changed it).
#[non_exhaustive]
#[derive(Clone)]
pub struct IteratorResult {
    pub out_param: usize,
    pub items: Vec<Value>,
    pub step: Option<IteratorStep>,
    pub guard: Option<IteratorGuard>,
    /// When `true` (default), engine iterators skip objects marked pending-kill / destroyed (`Heap::destroy`).
    /// Set to `false` via [`IteratorResult::lazy_including_pending_kill`] for iterators whose native ignores
    /// pending-kill status (`ItemActors`, `InventoryActors`).
    pub skip_pending_kill: bool,
}

impl Default for IteratorResult {
    fn default() -> Self {
        IteratorResult {
            out_param: 0,
            items: Vec::new(),
            step: None,
            guard: None,
            skip_pending_kill: true,
        }
    }
}

/// One incremental pull of a lazy engine iterator: returns `Ok(Some(value))` for the next yielded item, `Ok(None)`
/// when the sequence ends, or `Err(e)` if reading the next entry fails. Called once before the loop body starts (so
/// failures before the first yield stay write-free) and once per `IteratorNext` (after the body has run, where a
/// `NotYet` refusal is marked `after_partial_writes`).
pub type IteratorStep = Rc<dyn Fn(&Vm) -> Result<Option<Value>, VmError>>;

/// A check run after each body of an engine iterator's loop; an error ends the loop with it.
pub type IteratorGuard = Rc<dyn Fn(&Vm) -> Result<(), VmError>>;

impl IteratorResult {
    pub fn new(out_param: usize, items: Vec<Value>) -> Self {
        IteratorResult { out_param, items, step: None, guard: None, skip_pending_kill: true }
    }

    /// An incremental engine iterator that pulls one entry per loop step through `step` and skips destroyed/pending-kill
    /// objects.
    pub fn lazy(out_param: usize, step: IteratorStep) -> Self {
        IteratorResult {
            out_param,
            items: Vec::new(),
            step: Some(step),
            guard: None,
            skip_pending_kill: true,
        }
    }

    /// An incremental engine iterator that pulls one entry per loop step through `step` and yields pending-kill objects
    /// still present in the heap (for `ItemActors` / `InventoryActors`, which ignore pending-kill status).
    pub fn lazy_including_pending_kill(out_param: usize, step: IteratorStep) -> Self {
        IteratorResult {
            out_param,
            items: Vec::new(),
            step: Some(step),
            guard: None,
            skip_pending_kill: false,
        }
    }

    /// The result with `guard` run after each body.
    pub fn with_guard(mut self, guard: IteratorGuard) -> Self {
        self.guard = Some(guard);
        self
    }
}

impl std::fmt::Debug for IteratorResult {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IteratorResult")
            .field("out_param", &self.out_param)
            .field("items", &self.items)
            .field("step", &self.step.is_some())
            .field("guard", &self.guard.is_some())
            .field("skip_pending_kill", &self.skip_pending_kill)
            .finish()
    }
}

/// Compares the parameter and the items; any two steps or guards count as equal (a closure has no equality), so only
/// whether each result has one is compared.
impl PartialEq for IteratorResult {
    fn eq(&self, other: &Self) -> bool {
        self.out_param == other.out_param
            && self.items == other.items
            && self.step.is_none() == other.step.is_none()
            && self.guard.is_none() == other.guard.is_none()
            && self.skip_pending_kill == other.skip_pending_kill
    }
}

/// An iterator native (same key form as a native).
pub type IteratorFn = Rc<dyn Fn(&mut NativeCall<'_>) -> Result<IteratorResult, VmError>>;

/// A change-notification override for one class (NATIVE_ATTRIBUTES.md section 4: `ResourcePool` clamps
/// `CurrentValue`, `Skill` flags a refresh on `Grade`). It gets the whole VM, so it may run script, and the calling
/// evaluation's forms, for a nested `EvalCx::new(vm).with_forms(forms)`.
pub type AttrNotifyFn = Rc<dyn Fn(&mut Vm, ObjRef, PropId, NumForms) -> Result<(), AttrError>>;

/// One argument of a native call.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct Arg {
    /// The value as the call was bound. For an out argument from script, the live value is the caller's storage
    /// ([`NativeCall::arg`] reads it); this field holds what the native last wrote through [`NativeCall::set_out`].
    pub value: Value,
    /// An `out` parameter: the native writes it with [`NativeCall::set_out`]. From script, the write goes to the
    /// caller's storage at once (the C++ alias); from the host, the caller sees it in [`CallResult::outs`].
    pub out: bool,
    /// False for an omitted optional parameter (its value is `Value::None`, as the C++ leaves it).
    pub supplied: bool,
    /// The caller's storage an out argument from script aliases (the C++ `NativeCall::Arg::alias`), set by the
    /// interpreter (W3-INTERP): a script callee and [`NativeCall::arg`] read it live, and [`NativeCall::set_out`]
    /// writes through it at once, so script a native calls back into sees the write. `None` for a call from the host.
    /// A copy of the argument kept past its call (an `Arg` is `Clone`) still names the caller's frame: once that frame
    /// has returned, reading or writing through it is a typed stale-frame `VmError::Script`, never a read of or a
    /// write into the frame that took its place.
    pub(crate) alias: Option<crate::interp::Alias>,
}

impl Arg {
    pub fn new(value: Value, out: bool, supplied: bool) -> Self {
        Arg {
            value,
            out,
            supplied,
            alias: None,
        }
    }

    /// An out argument aliasing element `at` of `owner`'s property: the alias a script call makes when it passes an
    /// instance variable as an out argument (the interpreter's place for a property), so a native called through
    /// [`NativeCall::new`] reads and writes that property as it would from script (lane FIX-483-FOLLOWUP). `value` is
    /// what the host sees as the argument; [`NativeCall::arg`] reads the property itself.
    pub fn aliasing_property(owner: ObjRef, at: ow_object::ids::PropAddr, value: Value) -> Self {
        Arg::aliasing(value, crate::interp::Alias(crate::interp::Place::Prop(owner, at)))
    }

    /// An out argument aliasing the caller's storage (W3-INTERP).
    pub(crate) fn aliasing(value: Value, alias: crate::interp::Alias) -> Self {
        Arg {
            value,
            out: true,
            supplied: true,
            alias: Some(alias),
        }
    }
}

/// What a call returns: the result and every argument as it stands after the call (out parameters updated), as the
/// C++ `Runtime::call(.., outs)`.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct CallResult {
    pub ret: Value,
    pub outs: Vec<Value>,
}

/// One native call as the implementation sees it. Built by the VM (and by the interpreter, through
/// [`NativeCall::new`]). The arguments are read with [`NativeCall::arg`] and out arguments written only with
/// [`NativeCall::set_out`], so an out argument from script always reads and writes the caller's storage.
#[non_exhaustive]
pub struct NativeCall<'a> {
    pub vm: &'a mut Vm,
    pub function: FuncId,
    pub this: Option<ObjRef>,
    pub(crate) args: Vec<Arg>,
}

impl<'a> NativeCall<'a> {
    pub fn new(vm: &'a mut Vm, function: FuncId, this: Option<ObjRef>, args: Vec<Arg>) -> Self {
        NativeCall {
            vm,
            function,
            this,
            args,
        }
    }

    /// Argument `i`: for an out argument from script, the caller's storage as it is now (the C++ read through the
    /// alias), so a write through another argument naming the same variable, or by script the native called back
    /// into, shows. An index past the declared parameters is [`VmError::BadArgument`] (a native's bug, reported, not
    /// a panic).
    pub fn arg(&self, i: usize) -> Result<&Value, VmError> {
        match self.args.get(i) {
            Some(Arg {
                alias: Some(alias), ..
            }) => crate::interp::alias_value(self.vm, alias),
            Some(a) => Ok(&a.value),
            None => Err(self.bad_arg(i, "no such argument")),
        }
    }

    /// The object property an out argument from script aliases: `(owner, element)` when argument `i` names an
    /// instance variable (an object's property), `None` for a local, a temporary, a call from the host or an index
    /// past the parameters. Read only (lane MAYA9-SKIPPED-FLAG-LAYERABSENT: a native asks the store whether that
    /// property was decoded). **Also `None` for a place inside a property** (a struct field or an array element of
    /// it, the interpreter's `In(Prop, steps)`): only an argument that names the whole property is answered (review of
    /// #790), so a caller asking about a store mark sees no mark for such an argument.
    pub fn arg_property(&self, i: usize) -> Option<(ObjRef, ow_object::ids::PropAddr)> {
        match self.args.get(i)?.alias.as_ref()? {
            crate::interp::Alias(crate::interp::Place::Prop(owner, at)) => Some((*owner, *at)),
            _ => None,
        }
    }

    /// The declared `array_dim` of the destination property or nested struct field that `out` argument `i` aliases
    /// (covering both top-level `Place::Prop` and nested `Place::In` aliases such as `Holder.Trackers[0]`, review r1 of
    /// #834); `None` for host calls, temporaries, or undeclared storage. Read only.
    pub fn arg_out_array_dim(&self, i: usize) -> Option<i32> {
        let alias = self.args.get(i)?.alias.as_ref()?;
        crate::interp::alias_array_dim(self.vm, alias)
    }

    /// How many arguments the call has (one per declared parameter).
    pub fn arg_count(&self) -> usize {
        self.args.len()
    }

    /// Writes `out` argument `i`, the only way to write one. From script, the value goes to the caller's storage at
    /// once (the C++ write through the alias); from the host, the caller sees it in [`CallResult::outs`]. Writing a
    /// parameter that is not `out` is refused.
    pub fn set_out(&mut self, i: usize, v: Value) -> Result<(), VmError> {
        match self.args.get_mut(i) {
            Some(a) if a.out => {
                let alias = a.alias.clone();
                a.value = v.clone();
                // An out argument from script writes through to the caller's storage at once, as the C++ alias.
                if let Some(alias) = alias {
                    crate::interp::write_alias(self.vm, &alias, v)?;
                }
                Ok(())
            }
            Some(_) => Err(self.bad_arg(i, "not an out parameter")),
            None => Err(self.bad_arg(i, "no such argument")),
        }
    }

    /// Whether [`NativeCall::set_out`] of `v` into argument `i` would succeed, writing nothing (lane
    /// IMPL-ACTOR-TRACE): the argument exists and is `out`, and, for an out argument from script, the write through
    /// its alias passes the same checks the write makes (a live frame and slot; the heap's address, step and value
    /// checks for a property).
    ///
    /// It checks the destination **as it is now** (review r2 of #633). A native that checks several outs and then
    /// writes them must make sure its earlier writes keep the later destinations valid: an array out that a first
    /// write shrinks can invalidate a later out aliasing one of its elements, which then refuses after the first write
    /// committed. No batch validation is made; a caller with outs that may overlap that way needs its own ordering.
    pub fn check_out(&self, i: usize, v: &Value) -> Result<(), VmError> {
        match self.args.get(i) {
            Some(a) if a.out => match &a.alias {
                Some(alias) => crate::interp::check_alias_write(self.vm, alias, v),
                None => Ok(()),
            },
            Some(_) => Err(self.bad_arg(i, "not an out parameter")),
            None => Err(self.bad_arg(i, "no such argument")),
        }
    }

    /// Whether out arguments `i` and `j` both carry script aliases where one is a strict ancestor of the other
    /// (for example, a local array/struct and one of its elements/fields, where writing the ancestor would invalidate
    /// the descendant before the second `set_out`). Equal locations (such as two outs aliasing the same scalar float)
    /// and disjoint locations return `false`.
    pub fn out_aliases_strictly_overlap(&self, i: usize, j: usize) -> bool {
        match (self.args.get(i), self.args.get(j)) {
            (Some(a), Some(b)) if a.out && b.out => match (&a.alias, &b.alias) {
                (Some(a), Some(b)) => crate::interp::aliases_strictly_overlap(a, b),
                _ => false,
            },
            _ => false,
        }
    }

    /// Whether argument `i` exists and was supplied (C++ `NativeCall::has`).
    pub fn has(&self, i: usize) -> bool {
        self.args.get(i).is_some_and(|a| a.supplied)
    }

    /// Calls a function from inside this native, sharing the running step budget and call depth (as C++
    /// `callFromNative`). No service may be borrowed across it ([`VmError::ServiceBorrowed`]).
    pub fn call_script(
        &mut self,
        f: FuncId,
        this: Option<ObjRef>,
        args: Vec<Value>,
    ) -> Result<CallResult, VmError> {
        self.vm.call(f, this, args)
    }

    fn bad_arg(&self, index: usize, reason: &'static str) -> VmError {
        VmError::BadArgument {
            function: self.vm.function_path(self.function),
            index,
            reason,
        }
    }
}

/// Every crate above the VM exports one (`pub struct Pack; impl NativePack for Pack`), registering its natives,
/// iterators, overrides, notification overrides and services.
pub trait NativePack {
    fn register(&self, vm: &mut Vm) -> Result<(), VmError>;
}

// ---------------------------------------------------------------------------------------------------------------
// The VM
// ---------------------------------------------------------------------------------------------------------------

thread_local! {
    static AUDIT_NEW_VMS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Every [`Vm`] this thread makes from now on starts with the shadow audit on (`on`) or off
/// ([`Vm::audit_native_shadows`]), so a world builder's registrations are audited without changing it. For tests and
/// diagnostics (lane PLACEHOLDER-SHADOWS).
pub fn audit_new_vms(on: bool) {
    AUDIT_NEW_VMS.with(|flag| flag.set(on));
}

/// One shadow the audit met ([`Vm::audit_native_shadows`]): `key`, bound by a registration in `bound_by`, then
/// checked with [`Vm::has_native`] from `checked_by` (where a second binding was given up).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeShadow {
    pub key: String,
    pub bound_by: &'static str,
    pub checked_by: &'static str,
}

/// The script VM and everything a native needs (architecture 3.8, 3.9).
pub struct Vm {
    pub space: ObjectSpace,
    pub defs: DefStore,
    /// Immutable; clone the `Rc` out before lending the VM to an [`ow_attr::api::EvalCx`].
    pub attrs: Rc<AttributeSystem>,
    pub rng: GameRng,
    /// `GlobalAttributeValueResolver`'s two slots. The world owns them: the game keeps one process-wide pair
    /// (`AttrWorld::global_slots`).
    pub global_slots: GlobalSlots,
    pub clock: SimClock,
    /// The mode the binary read once and passed in; never read from the environment here.
    pub parity: ParityMode,
    /// The unbound natives each stubbed call reached, in call order, as (the function's package as spelled, its
    /// key): the qualified identity the `UNIMPLEMENTED <key>` log line leaves out (review r1 of #519, item 4). The
    /// sweep counts by it; the log line keeps the legacy text. Collected only while a sweep attempt runs (`Some`,
    /// set and cleared by `sweep::sweep_package`; review r2 of #519, item 3); `None` otherwise, so nothing grows.
    pub(crate) stubbed_natives: Option<Vec<(String, String)>>,
    /// `Log()` output and every `UNIMPLEMENTED ...` stub line (C++ `Runtime::log`).
    pub log: Vec<String>,
    pub limits: Limits,
    pub stub_policy: StubPolicy,
    /// The call census, off when `None`.
    pub census: Option<CallCensus>,
    /// Call order, off when `None`: every call appends its function path as it starts (C++ `callTrace`).
    pub trace: Option<Vec<String>>,
    functions: Vec<Function>,
    function_by_path: DetMap<ObjectPath, FuncId>,
    /// Natives bound VM-wide by key ([`Vm::register_native`]): every function with that key uses one.
    natives: DetMap<String, NativeFn>,
    /// Native keys whose struct parameters receive a script `None` as given, Off only ([`Vm::keep_struct_none`]).
    struct_none_kept: DetSet<String>,
    /// Natives bound for one package's functions ([`Vm::register_native_for`]), by (package, key); the package is
    /// the first component of the function's path, lowercased (paths compare case-insensitively).
    natives_at: DetMap<(String, String), NativeFn>,
    /// How many `natives_at` entries carry each key, so that [`Vm::has_native`] keeps answering for a key.
    natives_at_count: DetMap<String, usize>,
    /// The source file of the call that first registered each key ([`Vm::register_native`] and the per-package
    /// forms), for [`Vm::audit_native_shadows`].
    native_sites: DetMap<String, &'static str>,
    /// The shadow audit, off when `None` ([`Vm::audit_native_shadows`]).
    shadow_audit: RefCell<Option<Vec<NativeShadow>>>,
    iterators: DetMap<String, IteratorFn>,
    notify: DetMap<ObjectPath, AttrNotifyFn>,
    /// Per-class `QueryInterface` answers ([`InterfaceRuleFn`]).
    interface_rules: DetMap<ClassId, InterfaceRuleFn>,
    /// Per-class read-only forms of those answers ([`ReadOnlyInterfaceRuleFn`]).
    read_only_interface_rules: DetMap<ClassId, ReadOnlyInterfaceRuleFn>,
    /// The (object, interface) questions being answered, outermost first ([`Vm::query_interface`]).
    interface_asking: Vec<(ObjRef, ClassId)>,
    services: Services,
    /// The next number per class for an object made without a name (`<Class>_<n>`).
    unique_names: DetMap<ClassId, u32>,
    /// Steps used by the running top-level call.
    steps: u64,
    /// Calls in progress (0: the next call is a top-level call).
    active_calls: u32,
    /// Bytecode frames in progress, across natives (checked against `Limits::max_call_depth`).
    script_depth: u32,
    /// What the interpreter loaded and keeps per VM (lane W3-INTERP): the functions of the code packages, their
    /// bytecode, the classes whose functions and states are loaded, the native index, the active script frames.
    pub(crate) code: crate::interp::CodeState,
}

/// `Vm` stays `!Send` (decision D18). Ambiguous impls make this fail to compile if `Vm` ever becomes `Send`.
const _: fn() = || {
    trait AmbiguousIfSend<A> {
        fn some_item() {}
    }
    impl<T: ?Sized> AmbiguousIfSend<()> for T {}
    struct IsSend;
    impl<T: ?Sized + Send> AmbiguousIfSend<IsSend> for T {}
    let _ = <Vm as AmbiguousIfSend<_>>::some_item;
};

impl std::fmt::Debug for Vm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Vm")
            .field("parity", &self.parity)
            .field("functions", &self.functions.len())
            .field("natives", &(self.natives.len() + self.natives_at.len()))
            .field("stub_policy", &self.stub_policy)
            .field("services", &self.services)
            .finish_non_exhaustive()
    }
}

impl Vm {
    /// A VM over `space`, `defs` and `attrs`. The RNG is `GameRng::from_world_seed(0, mode)` (another seed:
    /// [`Vm::with_world_seed`]), the clock is at 0, the global slots are 0, the stub policy refuses every stub site,
    /// census and trace are off. `mode` is the value the binary read once (`parity_mode()` in `main`); tests pass
    /// either mode.
    pub fn new(
        space: ObjectSpace,
        defs: DefStore,
        attrs: Rc<AttributeSystem>,
        mode: ParityMode,
    ) -> Self {
        Vm {
            space,
            defs,
            attrs,
            rng: GameRng::from_world_seed(0, mode),
            global_slots: GlobalSlots::default(),
            clock: SimClock::new_empty(),
            parity: mode,
            log: Vec::new(),
            stubbed_natives: None,
            limits: Limits::default(),
            stub_policy: StubPolicy::refuse_all(),
            census: None,
            trace: None,
            functions: Vec::new(),
            function_by_path: DetMap::new(),
            natives: DetMap::new(),
            struct_none_kept: DetSet::new(),
            natives_at: DetMap::new(),
            natives_at_count: DetMap::new(),
            native_sites: DetMap::new(),
            shadow_audit: RefCell::new(AUDIT_NEW_VMS.with(|on| on.get()).then(Vec::new)),
            iterators: DetMap::new(),
            notify: DetMap::new(),
            interface_rules: DetMap::new(),
            read_only_interface_rules: DetMap::new(),
            interface_asking: Vec::new(),
            services: Services::new(),
            unique_names: DetMap::new(),
            steps: 0,
            active_calls: 0,
            script_depth: 0,
            code: crate::interp::CodeState::default(),
        }
    }

    /// Reseeds the RNG streams from `seed`, in the VM's own parity mode. That the streams' mode matches
    /// [`Vm::parity`] (no `Off` VM on the Reference stand-in streams, nor the reverse) is checked on every call in
    /// debug builds; `rng` and `parity` are public fields, so this constructor is the safe way to reseed.
    pub fn with_world_seed(mut self, seed: u64) -> Self {
        self.rng = GameRng::from_world_seed(seed, self.parity);
        self
    }

    pub fn with_stub_policy(mut self, policy: StubPolicy) -> Self {
        self.stub_policy = policy;
        self
    }

    // ---- classes, functions, objects -------------------------------------------------------------------------

    /// The class at `path` (`Package.Class`, C++ `Runtime::findClass`): one the class table has, or one loaded from
    /// the code packages of the definition store, with its functions and states (W3-INTERP, [`crate::interp`]).
    /// A path no package holds is the C++ error (`class not found: <path>`, the store's text for a missing
    /// package); with a store that holds no packages at all, `NotYet { LayerAbsent }`.
    pub fn find_class(&mut self, path: &str) -> Result<ClassId, VmError> {
        crate::interp::find_class(self, path)
    }

    /// How many code loads the VM has made (lane COUNTERS-MISS-CLASS-CODE-LOADS; review r1 of #685): each class whose
    /// functions and states were loaded, each package function declared, and each state's code declared on first use.
    /// Not counted: the child-declaration cache (it fills on the first access to an uncached property declaration) and
    /// layout definitions. A count that only grows. A code load registers
    /// functions and can intern names, so it is a write; neither the heap's committed writes nor the store's
    /// `load_transitions` move for it, so a write-free check reads this too.
    pub fn class_code_loads(&self) -> u64 {
        self.code.code_loads
    }

    /// Whether `class`'s function and state code is loaded (a read: it loads nothing). A class whose layout another
    /// load defined can still have no code loaded (review r2 of #579).
    pub fn class_code_loaded(&self, class: ClassId) -> bool {
        self.code.has_class(class)
    }

    /// [`Vm::find_class`], with a class no installed package holds (or a VM with no code layer) as `None`; any other
    /// lookup failure is kept as the error (lane FIX-RUN-BEHAVIORS, review r1 of #439).
    pub fn find_class_if_present(&mut self, path: &str) -> Result<Option<ClassId>, VmError> {
        crate::interp::find_class_if_present(self, path)
    }

    /// Adds a function to the table and returns its id. A path declared twice is refused.
    pub fn declare_function(&mut self, decl: FunctionDecl) -> Result<FuncId, VmError> {
        if self.function_by_path.contains_key(&decl.path) {
            return Err(VmError::Registration {
                key: decl.path.as_str().to_string(),
                reason: "a function with this path is already declared",
            });
        }
        let raw = u32::try_from(self.functions.len()).map_err(|_| VmError::Registration {
            key: decl.path.as_str().to_string(),
            reason: "the function table is full",
        })?;
        let id = FuncId::new(raw);
        self.function_by_path.insert(decl.path.clone(), id);
        self.functions.push(Function {
            decl,
            binding: None,
            wrap: None,
        });
        Ok(id)
    }

    /// The function at `path` (`Package.Class.Function`, C++ `Runtime::findFunction`): a declared one, or one loaded
    /// from the code packages of the definition store with its class (W3-INTERP, [`crate::interp`]). A path no
    /// package holds is the C++ error (`function not found: <path>`, `not a function: <path>`); with a store that
    /// holds no packages at all, `NotYet { LayerAbsent }`.
    pub fn find_function(&mut self, path: &str) -> Result<FuncId, VmError> {
        if let Some(found) = self.declared_function(path) {
            return Ok(found);
        }
        crate::interp::find_function(self, path)
    }

    /// [`Vm::find_function`], with a confirmed absence as `None` (a path not declared and either no code layer or no
    /// export there); every other lookup failure is returned unchanged.
    pub fn find_function_if_any(&mut self, path: &str) -> Result<Option<FuncId>, VmError> {
        if let Some(found) = self.declared_function(path) {
            return Ok(Some(found));
        }
        crate::interp::find_function_if_any(self, path)
    }

    /// The declared function at `path`, if any (paths compare case-insensitively; reads only, loads nothing).
    pub fn declared_function(&self, path: &str) -> Option<FuncId> {
        ObjectPath::parse(path)
            .ok()
            .and_then(|p| self.function_by_path.get(&p).copied())
    }

    /// The declaration of `f`, if this VM made it.
    pub fn function(&self, f: FuncId) -> Option<&FunctionDecl> {
        self.functions.get(f.index()).map(|x| &x.decl)
    }

    pub(crate) fn function_path(&self, f: FuncId) -> String {
        match self.function(f) {
            Some(d) => d.path.as_str().to_string(),
            None => format!("{f:?}"),
        }
    }

    /// A new runtime object of class `c` (no outer), starting from the class's default slots.
    ///
    /// An empty `name`:
    /// - `ParityMode::Off`: `<Class>_<n>` with a per-class counter starting at 0, the form UE3's
    ///   `MakeUniqueObjectName` gives an unnamed object. Status: UNVERIFIED for this executable: the exact numbering
    ///   (per-class counter, no check against an existing object of that name) is not read from it.
    /// - `ParityMode::Reference`: `<Class>_0` for every unnamed object, as the C++ VM names them (`vm.cpp:1083`;
    ///   several per class in `combat.cpp:325`, `combat_hit.cpp:173`, `combat_loot.cpp:435`, `EX_New`
    ///   `interp.cpp:472`). A Reference-only stand-in (architecture section 6.1, owner W7-RETIRE).
    ///
    /// Both give `<Class>_0` for the first unnamed object of a class (`vm_test.py:937-938`).
    pub fn instantiate(&mut self, c: ClassId, name: &str) -> Result<ObjRef, VmError> {
        if !name.is_empty() {
            return Ok(self.space.alloc(c, name, None, Origin::Runtime)?);
        }
        let layout = self
            .space
            .classes
            .get_layout(c)
            .ok_or(HeapError::Layout(LayoutError::UnknownClass(c)))?;
        let next = match self.parity {
            ParityMode::Off => self.unique_names.get(&c).copied().unwrap_or(0),
            ParityMode::Reference => 0,
        };
        let generated = format!("{}_{next}", layout.path().name());
        let object = self.space.alloc(c, &generated, None, Origin::Runtime)?;
        if self.parity == ParityMode::Off {
            self.unique_names.insert(c, next.wrapping_add(1));
        }
        Ok(object)
    }

    // ---- registration ----------------------------------------------------------------------------------------

    /// Binds the native implementation `f` to `key` (`Class.Name(type,type)`) VM-wide: every function with this
    /// key, in any package, declared before or after, uses it unless [`Vm::register_native_for`] bound that
    /// function's own package. A key registered twice is refused (C++ "duplicate native registration"), and so is a
    /// key some package already bound with [`Vm::register_native_for`], as before that form existed.
    #[track_caller]
    pub fn register_native(&mut self, key: &str, f: NativeFn) -> Result<(), VmError> {
        if self.contains_native(key) {
            // Recorded under the audit, as a caller may swallow the refusal.
            self.note_shadow(key, std::panic::Location::caller().file());
            return Err(VmError::Registration {
                key: key.to_string(),
                reason: "duplicate native registration",
            });
        }
        self.natives.insert(key.to_string(), f);
        self.note_site(key);
        Ok(())
    }

    /// Records the caller of the registration that binds `key` first.
    #[track_caller]
    fn note_site(&mut self, key: &str) {
        let file = std::panic::Location::caller().file();
        self.native_sites.entry(key.to_string()).or_insert(file);
    }

    /// Turns on the shadow audit (lane PLACEHOLDER-SHADOWS): from now on, a [`Vm::has_native`] check of a key that a
    /// registration in **another source file** already bound is recorded ([`Vm::native_shadows`]). Registration code
    /// checks `has_native` to keep an existing binding, so a recorded check is a binding that one pack silently gave
    /// up to another (a shadow), which a hard duplicate (refused by `register_native`) does not cover. For tests and
    /// diagnostics; nothing else changes.
    pub fn audit_native_shadows(&mut self) {
        if let Ok(mut audit) = self.shadow_audit.try_borrow_mut() {
            *audit = Some(Vec::new());
        }
    }

    /// The shadows the audit recorded, in the order met, each once (empty when the audit is off).
    pub fn native_shadows(&self) -> Vec<NativeShadow> {
        self.shadow_audit
            .try_borrow()
            .ok()
            .and_then(|g| g.clone())
            .unwrap_or_default()
    }

    /// In `ParityMode::Off` only, a script `None` given by value to a struct parameter of the native bound to `key`
    /// reaches the native as `None`, so the native can refuse it, instead of becoming the zero struct (the
    /// interpreter's conversion, decision 2026-11-15-28, cause C). Reference keeps the conversion (review r1 of #638,
    /// item 2). Does nothing in Reference.
    pub fn keep_struct_none(&mut self, key: &str) {
        if self.parity == ParityMode::Off {
            self.struct_none_kept.insert(key.to_string());
        }
    }

    /// Whether [`Vm::keep_struct_none`] holds `key` and the VM is in `ParityMode::Off` now: a VM switched to Reference
    /// after the key was kept converts again (review r2 of #638, item 2).
    pub fn keeps_struct_none(&self, key: &str) -> bool {
        self.parity == ParityMode::Off && self.struct_none_kept.contains(key)
    }

    /// Binds the native implementation `imp` to the native function `f` and to every function with the same key in
    /// `f`'s package (decision 2026-11-19-131, the package-qualified dispatch key). The key alone (`Class.Name(..)`)
    /// leaves out the package, so two packages that declare `Class.Function` share it; this form binds one of them
    /// without binding the other. Refused: a function that is not native; a key already bound in `f`'s package, or
    /// bound VM-wide by [`Vm::register_native`] (C++ "duplicate native registration").
    #[track_caller]
    pub fn register_native_for(&mut self, f: FuncId, imp: NativeFn) -> Result<(), VmError> {
        let Some(d) = self.function(f) else {
            return Err(VmError::Registration {
                key: format!("{f:?}"),
                reason: "no such function in this VM",
            });
        };
        let Some(key) = d.native_key.clone() else {
            return Err(VmError::Registration {
                key: d.path.as_str().to_string(),
                reason: "not a native function",
            });
        };
        let at = (package_key(d), key.clone());
        if self.natives.contains_key(&key) || self.natives_at.contains_key(&at) {
            self.note_shadow(&key, std::panic::Location::caller().file());
            return Err(VmError::Registration {
                key,
                reason: "duplicate native registration",
            });
        }
        self.natives_at.insert(at, imp);
        self.note_site(&key);
        *self.natives_at_count.entry(key).or_insert(0) += 1;
        Ok(())
    }

    /// Binds `imp` to native key `key` in package `package` only (its package-qualified identity, as
    /// [`Vm::register_native_for`] binds), without a loaded function (lane IMPL-TREE-INIT-OWNER-EVENT, review r1 of
    /// #631, item 4): a binding of the same key in another package leaves this one unbound. Refused: the key already
    /// bound in `package`, or bound VM-wide.
    #[track_caller]
    pub fn register_native_in(&mut self, package: &str, key: &str, imp: NativeFn) -> Result<(), VmError> {
        let at = (package.to_ascii_lowercase(), key.to_string());
        if self.natives.contains_key(key) || self.natives_at.contains_key(&at) {
            self.note_shadow(key, std::panic::Location::caller().file());
            return Err(VmError::Registration {
                key: key.to_string(),
                reason: "duplicate native registration",
            });
        }
        self.natives_at.insert(at, imp);
        self.note_site(key);
        *self.natives_at_count.entry(key.to_string()).or_insert(0) += 1;
        Ok(())
    }

    /// Whether a call of native key `key` declared in package `package` has an implementation: that package's
    /// binding, or the VM-wide one ([`Vm::native_of`]'s order, by identity rather than by a loaded function).
    pub fn is_bound_in(&self, package: &str, key: &str) -> bool {
        self.natives_at.contains_key(&(package.to_ascii_lowercase(), key.to_string())) || self.natives.contains_key(key)
    }

    /// The implementation a call of native key `key` declared in package `package` runs ([`Vm::is_bound_in`]'s order),
    /// so a caller can tell which binding it is (review r2 of #631, item 1).
    pub fn native_in(&self, package: &str, key: &str) -> Option<NativeFn> {
        self.natives_at
            .get(&(package.to_ascii_lowercase(), key.to_string()))
            .or_else(|| self.natives.get(key))
            .cloned()
    }

    /// Whether a native implementation is registered for `key`, VM-wide or for some package. Under the shadow audit,
    /// a true answer to a caller in another source file than the key's registration is recorded
    /// ([`Vm::audit_native_shadows`]).
    #[track_caller]
    pub fn has_native(&self, key: &str) -> bool {
        let found = self.contains_native(key);
        if found {
            self.note_shadow(key, std::panic::Location::caller().file());
        }
        found
    }

    /// Under the audit: `key` is bound, and `checked_by` met it; recorded when another file bound it.
    fn note_shadow(&self, key: &str, checked_by: &'static str) {
        if let Ok(mut guard) = self.shadow_audit.try_borrow_mut()
            && let Some(audit) = guard.as_mut()
        {
            let bound_by = self.native_sites.get(key).copied().unwrap_or("?");
            if bound_by != checked_by && !audit.iter().any(|s| s.key == key && s.checked_by == checked_by) {
                audit.push(NativeShadow { key: key.to_string(), bound_by, checked_by });
            }
        }
    }

    fn contains_native(&self, key: &str) -> bool {
        self.natives.contains_key(key) || self.natives_at_count.get(key).is_some_and(|&n| n > 0)
    }

    /// The package-qualified dispatch identity of native `f`, `<package>.<key>` with the package lowercased: the
    /// identity [`Vm::register_native_for`] binds under (paths compare case-insensitively, so `PackA` and `PACKA`
    /// are one package). `None` for a script function.
    pub fn dispatch_key(&self, f: FuncId) -> Option<String> {
        let d = self.function(f)?;
        d.native_key.as_ref().map(|key| format!("{}.{key}", package_key(d)))
    }

    /// Whether the native function `f` has an implementation: its package's binding of its key, or the VM-wide
    /// one. `false` for a script function.
    /// Under the shadow audit, a true answer is recorded as [`Vm::has_native`]'s is: the audit is for set-up code that
    /// keeps an existing binding. A read-only caller asks [`Vm::is_bound_unaudited`] instead.
    #[track_caller]
    pub fn is_bound(&self, f: FuncId) -> bool {
        let bound = self.native_of(f).is_some();
        if bound && let Some(key) = self.function(f).and_then(|d| d.native_key.as_deref()) {
            self.note_shadow(key, std::panic::Location::caller().file());
        }
        bound
    }

    /// [`Vm::is_bound`] without the shadow audit's record (review of #748): for read-only callers that ask whether a
    /// call would have an implementation, not set-up code keeping an existing binding. The audit is for set-up only.
    pub fn is_bound_unaudited(&self, f: FuncId) -> bool {
        self.native_of(f).is_some()
    }

    /// The implementation the call of native `f` runs: its package's binding of its key first, then the VM-wide
    /// binding of the key.
    pub(crate) fn native_of(&self, f: FuncId) -> Option<NativeFn> {
        let d = self.function(f)?;
        let key = d.native_key.as_ref()?;
        self.natives_at
            .get(&(package_key(d), key.clone()))
            .or_else(|| self.natives.get(key))
            .cloned()
    }

    /// How many packages bind `key` through [`Vm::register_native_for`] (read only; review r1 of #623). The VM-wide
    /// binding, if any, is not counted: [`Vm::native_keys`] lists those.
    pub fn package_bindings(&self, key: &str) -> usize {
        self.natives_at_count.get(key).copied().unwrap_or(0)
    }

    /// Every registered native key, in key order (read only; lane IMPL-LINK1-AFTER-LOGIN's read-back census).
    pub fn native_keys(&self) -> impl Iterator<Item = &str> {
        self.natives.keys().map(String::as_str)
    }

    /// Whether `f` could be called here, checked without running it (lane IMPL-IS-FRIENDLY, review r3 of #449): a
    /// native needs a registered implementation, whatever the stub policy; a script function needs a package export
    /// whose script prepares. The error says why it cannot.
    pub fn prepare_call(&mut self, f: FuncId) -> Result<(), VmError> {
        let Some(d) = self.function(f) else {
            return Err(VmError::Script {
                function: format!("{f:?}"),
                message: "no such function in this VM".to_string(),
            });
        };
        if let Some(key) = d.native_key.clone() {
            return if self.is_bound(f) { Ok(()) } else { Err(VmError::UnboundNative(key)) };
        }
        let path = d.path.as_str().to_string();
        if crate::interp::prepare_script(self, f)? {
            Ok(())
        } else {
            Err(VmError::Script {
                function: path,
                message: "declared by hand, with no package export and so no bytecode".to_string(),
            })
        }
    }

    /// [`Vm::prepare_call`] without writing anything (review of #810, item 2): a native must be bound; a script function
    /// must have package bytecode that decodes, checked from the cache or by a decode that is not stored. For a
    /// write-free preflight.
    pub fn check_prepared(&self, f: FuncId) -> Result<(), VmError> {
        let Some(d) = self.function(f) else {
            return Err(VmError::Script { function: format!("{f:?}"), message: "no such function in this VM".to_string() });
        };
        if let Some(key) = d.native_key.clone() {
            return if self.is_bound(f) { Ok(()) } else { Err(VmError::UnboundNative(key)) };
        }
        if crate::interp::check_script(self, f)? {
            Ok(())
        } else {
            Err(VmError::Script {
                function: d.path.as_str().to_string(),
                message: "declared by hand, with no package export and so no bytecode".to_string(),
            })
        }
    }

    /// Whether `f`'s decoded script body is cached (a read; review r2 of #810: [`Vm::check_call`] and
    /// [`Vm::check_prepared`] leave the cache as they found it).
    pub fn is_decoded(&self, f: FuncId) -> bool {
        crate::interp::is_decoded(self, f)
    }

    /// Binds an iterator native to `key`. A key registered twice is refused (C++ "duplicate iterator registration").
    pub fn register_iterator(&mut self, key: &str, f: IteratorFn) -> Result<(), VmError> {
        if self.iterators.contains_key(key) {
            return Err(VmError::Registration {
                key: key.to_string(),
                reason: "duplicate iterator registration",
            });
        }
        self.iterators.insert(key.to_string(), f);
        Ok(())
    }

    /// The iterator bound to native `f`'s key, if any (C++ `iteratorFor`). The interpreter's `foreach` uses it.
    pub fn iterator_for(&self, f: FuncId) -> Option<IteratorFn> {
        let key = self.function(f)?.native_key.as_deref()?;
        self.iterators.get(key).cloned()
    }

    /// Whether `class` implements the interface class `iface` (C++ `Runtime::implements`, lane W4-INTERP2): `iface`
    /// is an interface class and the interface table of `class` or of a super class names `iface` or a class derived
    /// from it (`CodeIndex::implements`, NATIVE_CLASS_SERIAL_LAYOUT.md, UNVERIFIED in the running game). A chain whose
    /// bodies did not all decode (synthetic packages) falls back to the structural rule, as the C++ does. A class
    /// with no package export behind it (one defined by hand) implements nothing. Being a child of `iface` is not
    /// asked here: the callers (`QueryInterface`, the casts) ask the class table first, as the C++ does.
    ///
    /// **Callers apply the stand-in check.** This is a plain `bool`. When the answer is "no" and `class`'s chain may
    /// run through an engine-native stand-in class (decision 2026-11-15-08), the "no" is not proven: a caller asks
    /// `interp::is_child(vm, class, iface)?` after a "no" and so answers `NotYet` there, as `DynamicCast`,
    /// `InterfaceCast`, `QueryInterface` and the iterators' InterfaceClass filter do. `interp::is_child` is
    /// crate-internal, so a caller outside `ow-vm` cannot follow this rule yet and must not treat a "no" as settled;
    /// a public checked form is open (decision 2026-11-15-20).
    pub fn implements(&mut self, class: ClassId, iface: ClassId) -> bool {
        let (code, store) = self.defs.code_mut();
        match (code.key_of(class), code.key_of(iface)) {
            (Some(c), Some(i)) => code.implements(store, c, i),
            _ => false,
        }
    }

    /// [`Vm::implements`] with the stand-in check applied, for callers outside `ow-vm` (the public checked form
    /// decision 2026-11-15-20 left open; lane FIX-RUN-BEHAVIORS, review r1 of #439): a "no" is asked again through
    /// the class chain, which is `NotYet` when that chain runs through an engine-native stand-in class, as the casts
    /// answer. So `Ok(false)` is a proven "no".
    pub fn implements_checked(&mut self, class: ClassId, iface: ClassId) -> Result<bool, VmError> {
        if self.implements(class, iface) {
            return Ok(true);
        }
        crate::interp::is_child(self, class, iface)
    }

    /// [`Vm::implements_checked`] without resolving, loading or caching anything (lane FIX-FLAG-PROVIDER-ORDER): only
    /// interface-table entries already resolved are read (`CodeIndex::implements_resolved`). `Ok(Some(true))` or
    /// `Ok(Some(false))` (a "no" through an engine-native stand-in chain is `NotYet`, as `implements_checked` answers
    /// it); `Ok(None)` when `CodeIndex::implements` would resolve an entry first (one not resolved yet, met before
    /// any match: main's `implements_resolved`, #575), so the answer would need a load (the caller words that refusal). A class with no package export behind it implements nothing,
    /// as [`Vm::implements`] answers it.
    pub fn implements_read_only(&self, class: ClassId, iface: ClassId) -> Result<Option<bool>, VmError> {
        if self.space.classes.is_child_of(class, iface) {
            return Ok(Some(true));
        }
        let code = self.defs.code();
        let answer = match (code.key_of(class), code.key_of(iface)) {
            (Some(c), Some(i)) => match code.implements_resolved(c, i) {
                Some(yes) => yes,
                // A chain whose bodies did not all decode: `implements`' structural rule, which reads only.
                None if !(code.class(i).body_decoded() && code.super_chain(c).all(|k| code.class(k).body_decoded())) => {
                    code.implements_structurally(c, i)
                }
                None => return Ok(None),
            },
            _ => false,
        };
        if answer {
            return Ok(Some(true));
        }
        crate::interp::is_child(self, class, iface).map(Some)
    }

    /// Whether `class` is `want` or a child of it, with the stand-in check `DynamicCast` applies: through an
    /// engine-native stand-in class a "no" is `NotYet` (`interp::is_child`). Read only, for a preflight that plans a
    /// cast to a class that is not an interface (lane IMPL-TREE-INIT-OWNER-EVENT); for an interface class the cast
    /// also asks [`Vm::implements_checked`].
    pub fn is_child_checked(&self, class: ClassId, want: ClassId) -> Result<bool, VmError> {
        crate::interp::is_child(self, class, want)
    }

    /// Binds `class`'s own `QueryInterface` answer (an [`InterfaceRuleFn`]); its subclasses use it too unless one has
    /// its own. A class registered twice is refused, like a native key.
    pub fn register_interface_rule(&mut self, class: ClassId, f: InterfaceRuleFn) -> Result<(), VmError> {
        if self.interface_rules.contains_key(&class) {
            return Err(VmError::Registration {
                key: self.space.classes.layout(class).path().to_string(),
                reason: "duplicate interface rule registration",
            });
        }
        self.interface_rules.insert(class, f);
        Ok(())
    }

    /// Whether `class` itself (not a parent) has a `QueryInterface` answer registered.
    pub fn has_interface_rule(&self, class: ClassId) -> bool {
        self.interface_rules.contains_key(&class)
    }

    /// The `QueryInterface` answer `class` uses: its own, else its nearest parent's, else `None` (the plain answer).
    pub fn interface_rule_for(&self, class: ClassId) -> Option<InterfaceRuleFn> {
        let max_steps = self.space.classes.len();
        let mut cursor = Some(class);
        for _ in 0..max_steps {
            let c = cursor?;
            if let Some(f) = self.interface_rules.get(&c) {
                return Some(f.clone());
            }
            cursor = self.space.classes.get_layout(c)?.super_class();
        }
        None
    }

    /// Whether the question (`this`, `iface`) is being answered further up the running chain.
    pub fn interface_asked(&self, this: ObjRef, iface: ClassId) -> bool {
        self.interface_asking.contains(&(this, iface))
    }

    /// The plain `Object` answer to `QueryInterface(iface)` (NATIVE_CONTROLLER_HELPERS.md, UNVERIFIED): `this` when its
    /// class is `iface` or derives from it, or implements it ([`Vm::implements`], parents' tables included); else
    /// none. A "no" through an engine-native stand-in class is `NotYet` (decision 2026-11-15-08), as the casts answer
    /// it.
    pub fn plain_interface(&mut self, this: ObjRef, iface: ClassId) -> Result<Option<ObjRef>, VmError> {
        let own = self.space.heap.get(this)?.class;
        let yes = self.space.classes.is_child_of(own, iface) || self.implements(own, iface);
        if !yes {
            crate::interp::is_child(self, own, iface)?;
        }
        Ok(yes.then_some(this))
    }

    /// `this`'s answer to `QueryInterface(iface)`, as the `Object.QueryInterface` native gives it: its class's
    /// registered answer ([`Vm::interface_rule_for`]), else [`Vm::plain_interface`]. A question already being answered
    /// further up the same chain gets none at once, which ends a cycle (NATIVE_PAWN_AI_INTERFACE.md, section 2, "A
    /// question asked twice", UNVERIFIED); the asker takes the none as its step's answer. A question reaching an object
    /// while [`MAX_INTERFACE_DEPTH`] distinct objects are already answering it is an error, whichever answer that
    /// object would give (review r1 of #456, item 6; r2, item 3): no rule read so far hands a question on that far.
    pub fn query_interface(&mut self, this: ObjRef, iface: ClassId) -> Result<Option<ObjRef>, VmError> {
        if self.interface_asked(this, iface) {
            return Ok(None);
        }
        // The cap comes before either answer (review r2 of #456, item 3): a plain-table object at the end of a full
        // chain is refused too.
        if self.interface_asking.len() >= MAX_INTERFACE_DEPTH {
            return Err(VmError::Script {
                function: "Object.QueryInterface".to_string(),
                message: format!("the question went through more than {MAX_INTERFACE_DEPTH} answering objects"),
            });
        }
        let class = self.space.heap.get(this)?.class;
        let Some(rule) = self.interface_rule_for(class) else {
            return self.plain_interface(this, iface);
        };
        self.interface_asking.push((this, iface));
        let answer = rule(self, this, iface);
        self.interface_asking.pop();
        answer
    }

    /// Replaces a **script** function with a host binding that runs instead of its bytecode (C++ `overrideScript`,
    /// for a call that only presents something, and architecture R2's offline rules reached through script). The
    /// function must be declared and not native, and is overridden once.
    pub fn override_script(&mut self, path: &str, f: NativeFn) -> Result<(), VmError> {
        let refused = |reason| VmError::Registration {
            key: path.to_string(),
            reason,
        };
        let id = ObjectPath::parse(path)
            .ok()
            .and_then(|p| self.function_by_path.get(&p).copied())
            .ok_or(refused("overrideScript needs a script function"))?;
        let function = self
            .functions
            .get_mut(id.index())
            .ok_or(refused("overrideScript needs a script function"))?;
        if function.decl.is_native() {
            return Err(refused("overrideScript needs a script function"));
        }
        if function.binding.is_some() {
            return Err(refused("the script function is already overridden"));
        }
        if function.wrap.is_some() {
            return Err(refused("the script function is wrapped"));
        }
        function.binding = Some(f);
        Ok(())
    }

    /// Runs `f` around a **script** function's own bytecode (lane IMPL-SETTINGS-FILL, review r1 of #464): the call
    /// still runs the function's script, through the body the wrapper is given, and the wrapper sees the result. For
    /// a rule scoped to one script call, such as a mark kept for the length of that call. The function must be
    /// declared, not native and not overridden, and is wrapped once.
    pub fn wrap_script(&mut self, path: &str, f: ScriptWrapFn) -> Result<(), VmError> {
        let refused = |reason| VmError::Registration {
            key: path.to_string(),
            reason,
        };
        let id = ObjectPath::parse(path)
            .ok()
            .and_then(|p| self.function_by_path.get(&p).copied())
            .ok_or(refused("wrapScript needs a script function"))?;
        let function = self
            .functions
            .get_mut(id.index())
            .ok_or(refused("wrapScript needs a script function"))?;
        if function.decl.is_native() {
            return Err(refused("wrapScript needs a script function"));
        }
        if function.binding.is_some() {
            return Err(refused("the script function is overridden"));
        }
        if function.wrap.is_some() {
            return Err(refused("the script function is already wrapped"));
        }
        function.wrap = Some(f);
        Ok(())
    }

    /// Binds the attribute change-notification override of the class at `class_path` (and its subclasses that have
    /// none of their own). Registered by the pack that owns the class; a class registered twice is refused.
    pub fn register_attribute_notify(
        &mut self,
        class_path: &str,
        f: AttrNotifyFn,
    ) -> Result<(), VmError> {
        let refused = |reason| VmError::Registration {
            key: class_path.to_string(),
            reason,
        };
        let path = ObjectPath::parse(class_path).map_err(|_| refused("not an object path"))?;
        if self.notify.contains_key(&path) {
            return Err(refused("the class already has a notification override"));
        }
        self.notify.insert(path, f);
        Ok(())
    }

    // ---- services --------------------------------------------------------------------------------------------

    /// The service of type `T`, cloned out (holding it borrows nothing). See the borrow rule in the module doc.
    pub fn service<T: 'static>(&self) -> Option<Rc<RefCell<T>>> {
        self.services.get::<T>()
    }

    /// Adds the service of type `T` and returns its cell; a second service of one type is refused.
    pub fn add_service<T: 'static>(&mut self, t: T) -> Result<Rc<RefCell<T>>, VmError> {
        self.services.add(t)
    }

    /// Sets the [`WorldHooks`] (`ow-world` does this once; a second set is refused).
    pub fn set_world_hooks(&mut self, hooks: Rc<RefCell<dyn WorldHooks>>) -> Result<(), VmError> {
        self.services.set_hooks(hooks)
    }

    /// The world hooks, if set.
    pub fn world_hooks(&self) -> Option<Rc<RefCell<dyn WorldHooks>>> {
        self.services.hooks()
    }

    /// Reads the represented World's stored float TimeSeconds; zero only for an explicitly absent world.
    /// In `ParityMode::Off`, validates finiteness on `World.TimeSeconds` and falls back to the VM's finite
    /// [`SimClock::time_seconds`] when the represented world has no scalar float `TimeSeconds` property
    /// (UNVERIFIED in game, NATIVE_RESOURCE_POOL_IDLE.md). `ParityMode::Reference` remains strictly unchanged.
    pub fn world_time_seconds(&self) -> Result<f32, VmError> {
        let query = self.service::<WorldTimeQuery>().ok_or_else(|| {
            NotYet::layer_absent("the engine world-time query", "the world owner", "NATIVE_RESOURCE_POOL_IDLE.md")
        })?;
        let query = query.try_borrow().map_err(|_| VmError::ServiceBorrowed("WorldTimeQuery"))?.0;
        let Some(world) = query(self)? else { return Ok(0.0) };
        let class = self.space.heap.get(world)?.class;
        if let Some(prop) = self.space.prop(class, "TimeSeconds") {
            let is_scalar = self.space.classes.decl(prop).is_some_and(|d| d.array_dim == 1);
            if (self.parity == ParityMode::Reference || is_scalar)
                && let Value::Float(time) = self.space.read(world, ow_object::ids::PropAddr::scalar(prop))?
            {
                if self.parity == ParityMode::Off && !time.is_finite() {
                    return Err(VmError::Script {
                        function: "World.TimeSeconds".into(),
                        message: format!("World.TimeSeconds is not finite ({time})"),
                    });
                }
                return Ok(*time);
            }
        }
        if self.parity == ParityMode::Off {
            let time = self.clock.time_seconds();
            if !time.is_finite() {
                return Err(VmError::Script {
                    function: "World.TimeSeconds".into(),
                    message: format!("VM clock TimeSeconds is not finite ({time})"),
                });
            }
            return Ok(time);
        }
        Err(NotYet::not_ported("the represented World's float TimeSeconds", "NATIVE_RESOURCE_POOL_IDLE.md").into())
    }

    // ---- calls -----------------------------------------------------------------------------------------------

    /// Calls `f` with `args` (fewer than the parameters: the rest are omitted, `Value::None` and not supplied; more:
    /// refused, C++ "too many arguments for"). Refused while any service is borrowed.
    ///
    /// From outside any call this is a top-level call with a fresh step budget (C++ `Runtime::call`). From inside a
    /// native it **shares** the running step budget and call depth, which is C++ `callFromNative`. This differs
    /// from C++ `Runtime::call` made inside a native, which starts a fresh `Interp` (new budget, depth 0;
    /// `interp.cpp:915-917`): the Rust VM has one entry point and gives it the `callFromNative` meaning.
    ///
    /// A native runs its implementation, or the stub policy decides. A script function runs its override binding, or
    /// its bytecode on the interpreter ([`crate::interp`]).
    ///
    /// **Stack.** Running script recurses (expression, call, frame, up to `Limits::max_call_depth` frames and
    /// [`crate::interp::MAX_NESTING`] expression levels). A caller must run the VM on a thread with at least
    /// [`crate::interp::STACK_SIZE`] bytes of stack, which covers the worst case in a debug build;
    /// [`crate::interp::on_vm_stack`] runs a closure on such a thread. Past the nesting bound a call is a typed
    /// [`VmError::Script`], never a stack overflow.
    pub fn call(
        &mut self,
        f: FuncId,
        this: Option<ObjRef>,
        args: Vec<Value>,
    ) -> Result<CallResult, VmError> {
        debug_assert_eq!(
            self.rng.mode(),
            self.parity,
            "the RNG streams' parity mode differs from the VM's"
        );
        self.services.check_none_borrowed()?;
        if self.active_calls == 0 {
            debug_assert_eq!(self.script_depth, 0, "a bytecode frame outlived its call");
            self.steps = 0;
        }
        let bound = self.bind_args(f, args)?;
        self.active_calls += 1;
        let guard = ActiveCallGuard(self);
        guard.0.invoke(f, this, bound)
    }

    /// [`Vm::call`] with arguments the interpreter bound itself (W3-INTERP): an omitted parameter may sit before a
    /// supplied one (`EmptyParmValue`), which a plain value list cannot say. `args` has one entry per parameter.
    pub(crate) fn call_bound(
        &mut self,
        f: FuncId,
        this: Option<ObjRef>,
        args: Vec<Arg>,
    ) -> Result<CallResult, VmError> {
        self.services.check_none_borrowed()?;
        if self.active_calls == 0 {
            debug_assert_eq!(self.script_depth, 0, "a bytecode frame outlived its call");
            self.steps = 0;
        }
        self.active_calls += 1;
        let guard = ActiveCallGuard(self);
        guard.0.invoke(f, this, args)
    }

    /// The steps the running (or the last) top-level call used, as the C++ `Runtime::steps` the `--run` output
    /// prints. A new top-level call starts it at 0.
    pub fn steps(&self) -> u64 {
        self.steps
    }

    #[cfg(test)]
    pub(crate) fn active_calls(&self) -> u32 {
        self.active_calls
    }

    #[cfg(test)]
    pub(crate) fn script_depth(&self) -> u32 {
        self.script_depth
    }

    /// Whether [`Vm::call`] of `f` with `args` would be refused at the call's entry, without making the call or
    /// changing anything: the same service-borrow check, argument binding, dispatch step-limit check, and dispatch
    /// branch (`invoke()`'s native / host-override / bytecode checks, shared with the call). Lane FIX-RUN-BEHAVIORS,
    /// review r2 of #439: a walk checks every call before it makes the first. A service borrow still held is the
    /// call's own first refusal (`VmError::ServiceBorrowed`), checked here the same way (review r1 of #631, item 3).
    pub fn check_call(&self, f: FuncId, args: Vec<Value>) -> Result<(), VmError> {
        self.services.check_none_borrowed()?;
        let bound = self.bind_args(f, args)?;
        // Match `call()` + `invoke()`'s `tick()` step check for the dispatch step itself.
        let next_steps = if self.active_calls == 0 {
            1
        } else {
            self.steps.saturating_add(1)
        };
        if next_steps > self.limits.step_limit {
            return Err(VmError::StepLimit);
        }
        // Match `invoke()`: a script function with a host override (`binding.is_some()`) dispatches directly to
        // `run_native` without requiring package bytecode or a script frame.
        let function = self.functions.get(f.index()).ok_or_else(|| VmError::Script {
            function: format!("{f:?}"),
            message: "no such function in this VM".to_string(),
        })?;
        if function.decl.native_key.is_none() && function.binding.is_some() {
            return Ok(());
        }
        crate::interp::check_entry(self, f, &bound)
    }

    fn bind_args(&self, f: FuncId, mut args: Vec<Value>) -> Result<Vec<Arg>, VmError> {
        let decl = self.function(f).ok_or_else(|| VmError::Script {
            function: format!("{f:?}"),
            message: "no such function in this VM".to_string(),
        })?;
        if args.len() > decl.params.len() {
            return Err(VmError::Script {
                function: decl.path.as_str().to_string(),
                message: format!(
                    "too many arguments ({} for {} parameters)",
                    args.len(),
                    decl.params.len()
                ),
            });
        }
        let given = args.len();
        args.resize(decl.params.len(), Value::None);
        Ok(args
            .into_iter()
            .zip(&decl.params)
            .enumerate()
            .map(|(i, (value, p))| Arg::new(value, p.is_out(), i < given))
            .collect())
    }

    /// One executed step against the running call's budget (C++ `Interp::tick`): every call takes one here, and the
    /// interpreter (W3-INTERP) one per executed expression.
    pub(crate) fn tick(&mut self) -> Result<(), VmError> {
        self.steps = self.steps.checked_add(1).ok_or(VmError::StepLimit)?;
        if self.steps > self.limits.step_limit {
            return Err(VmError::StepLimit);
        }
        Ok(())
    }

    /// A stub site of the table on [`StubPolicy`]: `Ok` (and `text` logged) when the policy allows `key`, else
    /// [`VmError::UnboundNative`] with `key`. The caller supplies the zero result.
    pub(crate) fn stub_site(&mut self, key: &str, text: String) -> Result<(), VmError> {
        if !self.stub_policy.allows_stub(key) {
            return Err(VmError::UnboundNative(key.to_string()));
        }
        self.log.push(text);
        Ok(())
    }

    /// Whether script function `f` has a host override (`override_script`) or wrapper (`wrap_script`).
    pub fn has_script_hook(&self, f: FuncId) -> bool {
        self.functions
            .get(f.index())
            .is_some_and(|func| func.binding.is_some() || func.wrap.is_some())
    }

    /// One call (C++ `Interp::invoke`): a step, the trace and census entries, then the native, the stub policy or the
    /// script branch.
    fn invoke(
        &mut self,
        f: FuncId,
        this: Option<ObjRef>,
        args: Vec<Arg>,
    ) -> Result<CallResult, VmError> {
        self.tick()?;
        let function = self.functions.get(f.index()).ok_or_else(|| VmError::Script {
            function: format!("{f:?}"),
            message: "no such function in this VM".to_string(),
        })?;
        let path = (self.trace.is_some() || self.census.is_some())
            .then(|| function.decl.path.as_str().to_string());
        let native = function
            .decl
            .native_key
            .as_ref()
            .map(|key| (key.clone(), self.native_of(f)));
        let binding = function.binding.clone();
        let wrap = function.wrap.clone();
        if let Some(path) = path {
            match (&mut self.trace, &mut self.census) {
                (Some(trace), Some(census)) => {
                    trace.push(path.clone());
                    let counter = match &native {
                        None => &mut census.script_calls,
                        Some((_, Some(_))) => &mut census.native_calls,
                        Some((_, None)) => &mut census.stub_calls,
                    };
                    *counter.entry(path).or_insert(0) += 1;
                }
                (Some(trace), None) => {
                    trace.push(path);
                }
                (None, Some(census)) => {
                    let counter = match &native {
                        None => &mut census.script_calls,
                        Some((_, Some(_))) => &mut census.native_calls,
                        Some((_, None)) => &mut census.stub_calls,
                    };
                    *counter.entry(path).or_insert(0) += 1;
                }
                (None, None) => {}
            }
        }
        match native {
            Some((_, Some(imp))) => self.run_native(&imp, f, this, args),
            Some((key, None)) => self.stub(f, &key, args),
            None => match (binding, wrap) {
                (Some(imp), _) => self.run_native(&imp, f, this, args),
                (None, Some(wrap)) => {
                    // The body is bound to this call (review r3 of #464, item 5): its function, receiver and argument
                    // aliases belong to this VM, so it runs only on this VM, once, and, like any call, only when no
                    // service is borrowed.
                    let origin: *const Vm = self;
                    let mut args = Some(args);
                    let mut body = |vm: &mut Vm| {
                        let refused = |vm: &Vm, message: &str| VmError::Script {
                            function: vm.function_path(f),
                            message: message.to_string(),
                        };
                        if !std::ptr::eq(vm as *const Vm, origin) {
                            return Err(refused(vm, "a wrapped script body runs only on its own call's VM"));
                        }
                        vm.services.check_none_borrowed()?;
                        match args.take() {
                            Some(args) => vm.run_bytecode(f, this, args),
                            None => Err(refused(vm, "a wrapped script body runs once")),
                        }
                    };
                    wrap(self, this, &mut body)
                }
                (None, None) => self.run_bytecode(f, this, args),
            },
        }
    }

    /// The bytecode branch: only the depth bookkeeping, so the counter unwinds on every path out of the frame,
    /// errors included. The depth is counted in the `Vm` so that it carries through natives, and checked before a
    /// frame is made, as C++ (`interp.cpp:711`). The frame itself is [`Vm::run_frame`].
    fn run_bytecode(
        &mut self,
        f: FuncId,
        this: Option<ObjRef>,
        args: Vec<Arg>,
    ) -> Result<CallResult, VmError> {
        // The C++ `invoke` reports a function that cannot run, and decodes, before it checks the depth.
        crate::interp::prepare(self, f)?;
        self.check_depth(f)?;
        self.script_depth += 1;
        let guard = ScriptDepthGuard(self);
        guard.0.run_frame(f, this, args)
    }

    /// The call depth refusal of a new bytecode frame of `f`, read only: shared by [`Vm::run_bytecode`] and the
    /// call-entry check (`interp::check_entry`, review r2 of #631, item 2), so a preflight refuses what the call would.
    pub(crate) fn check_depth(&self, f: FuncId) -> Result<(), VmError> {
        if self.script_depth >= self.limits.max_call_depth {
            let path = self.function_path(f);
            // The C++ names the four innermost active script functions, oldest first (`interp.cpp:711-713`).
            let active = &self.code.stack;
            let mut trace = String::new();
            for caller in &active[active.len().saturating_sub(4)..] {
                trace.push_str(" <- ");
                trace.push_str(&self.function_path(*caller));
            }
            return Err(VmError::Script {
                message: format!("call depth limit reached in {path}{trace}"),
                function: path,
            });
        }
        Ok(())
    }

    /// Runs one bytecode frame of script function `f` ([`crate::interp::run_frame`], lane W3-INTERP).
    fn run_frame(
        &mut self,
        f: FuncId,
        this: Option<ObjRef>,
        args: Vec<Arg>,
    ) -> Result<CallResult, VmError> {
        crate::interp::run_frame(self, f, this, args)
    }

    fn run_native(
        &mut self,
        imp: &NativeFn,
        f: FuncId,
        this: Option<ObjRef>,
        args: Vec<Arg>,
    ) -> Result<CallResult, VmError> {
        let mut call = NativeCall::new(self, f, this, args);
        let ret = imp(&mut call)?;
        // Every argument as it stands now (an aliased out argument read from the caller's storage).
        let outs = (0..call.args.len())
            .map(|i| call.arg(i).cloned())
            .collect::<Result<Vec<_>, _>>()?;
        Ok(CallResult { ret, outs })
    }

    /// An unbound native under the stub policy: refused, or logged with the return type's zero value and the out
    /// arguments as they were (C++ `interp.cpp:692-695`).
    fn stub(&mut self, f: FuncId, key: &str, args: Vec<Arg>) -> Result<CallResult, VmError> {
        self.stub_site(key, format!("UNIMPLEMENTED {key}"))?;
        let (package, result_decl) = match self.functions.get(f.index()) {
            Some(entry) => (
                entry.decl.path.package().to_string(),
                entry.decl.result.clone(),
            ),
            None => {
                return Err(VmError::Script {
                    function: format!("{f:?}"),
                    message: "no such function in this VM".to_string(),
                });
            }
        };
        if let Some(stubs) = &mut self.stubbed_natives {
            stubs.push((package, key.to_string()));
        }
        let ret = match &result_decl {
            Some(r) => self
                .space
                .classes
                .default_value(&r.kind)
                .map_err(HeapError::from)?,
            None => Value::None,
        };
        Ok(CallResult {
            ret,
            outs: args.into_iter().map(|a| a.value).collect(),
        })
    }

    // ---- attribute notification ------------------------------------------------------------------------------

    /// The override for `owner`'s class: the nearest class in its super chain that has one.
    fn notify_override(&self, owner: ObjRef) -> Result<Option<AttrNotifyFn>, AttrError> {
        let mut class = Some(self.space.heap.get(owner)?.class);
        while let Some(c) = class {
            let layout = self
                .space
                .classes
                .get_layout(c)
                .ok_or(LayoutError::UnknownClass(c))?;
            if let Some(f) = self.notify.get(layout.path()) {
                return Ok(Some(f.clone()));
            }
            class = layout.super_class();
        }
        Ok(None)
    }

    /// A VM error raised by script the attribute system asked this VM to run: typed in `ParityMode::Off`
    /// ([`VmError::into_attr_typed`], so it reaches the caller as itself), the text conversion in Reference, as before
    /// (review r2 of #455).
    fn attr_boundary(&self, e: VmError) -> AttrError {
        if self.parity == ParityMode::Off { e.into_attr_typed() } else { e.into() }
    }

    /// Runs `f` on the world hooks with this VM's parts: `NotYet { LayerAbsent("ow-world") }` without hooks, an
    /// `AttrError::World` (not a panic) when the hooks are already borrowed.
    fn with_hooks<R>(
        &mut self,
        what: &'static str,
        f: impl FnOnce(&mut dyn WorldHooks, WorldParts<'_>) -> Result<R, AttrError>,
    ) -> Result<R, AttrError> {
        let hooks = self.services.hooks().ok_or_else(|| {
            AttrError::from(NotYet::layer_absent(
                what,
                "ow-world",
                "architecture.md section 3.9 (WorldHooks)",
            ))
        })?;
        let mut hooks = hooks.try_borrow_mut().map_err(|_| {
            AttrError::World(format!("{what}: the world hooks are already borrowed"))
        })?;
        f(&mut *hooks, self.parts())
    }
}

/// The running world as the attribute system sees it.
impl AttrWorld for Vm {
    fn parts(&mut self) -> WorldParts<'_> {
        WorldParts::new(&mut self.space, Some(&mut self.defs))
    }

    /// Through the [`WorldHooks`]; without them `NotYet { LayerAbsent("ow-world") }`.
    fn globals(&mut self) -> Result<ObjRef, AttrError> {
        self.with_hooks("the engine globals object", |h, w| h.globals(w))
    }

    /// Through the [`WorldHooks`]; without them `NotYet { LayerAbsent("ow-world") }` (no engine-globals support).
    fn globals_object(&mut self) -> Result<Option<ObjRef>, AttrError> {
        self.with_hooks("the engine globals object", |h, w| h.globals_object(w))
    }

    /// Through the [`WorldHooks`] (always an object or an error); without them `NotYet { LayerAbsent("ow-world") }`.
    fn game_info(&mut self) -> Result<Option<ObjRef>, AttrError> {
        self.with_hooks("the game info object", |h, w| h.game_info(w).map(Some))
    }

    /// Through the [`WorldHooks`]; without them `NotYet { LayerAbsent("ow-world") }`.
    fn engine_query(
        &mut self,
        q: EngineQuery,
        source: ObjRef,
    ) -> Result<Option<ObjRef>, AttrError> {
        self.with_hooks("an attribute engine query", |h, w| {
            h.engine_query(q, source, w)
        })
    }

    /// Runs the resolver class's script `GetAttributeContext` (virtual lookup on the resolver's class) with
    /// `Attribute` and `AttributeContextSource` bound by parameter name, compared without case as the name table
    /// keeps the first spelling it interned, any other parameter its zero value (lane FIX-DESIGNER-RESOLVER, decision
    /// 2026-11-16-62). A function that lacks either name is `NotYet { NotRead }`: the engine binds by position, so an
    /// override with other names is valid script, but this binding is by name and does not guess the order. What the script reaches is the VM's as for any call: an unbound
    /// or unread native stops it (its `NotYet`, or the stub policy's answer). A class with no such function, or whose
    /// function is native, is `NotYet { NotRead }`: no script rule to run. An answer that is not an object reference
    /// is bad data.
    fn script_context(
        &mut self,
        resolver: ObjRef,
        attribute: ObjRef,
        source: Option<ObjRef>,
    ) -> Result<Option<ObjRef>, AttrError> {
        let class = self.space.heap.get(resolver)?.class;
        let class_path = self
            .space
            .classes
            .get_layout(class)
            .map(|l| l.path().as_str().to_string())
            .unwrap_or_default();
        if let Some(unit) = ow_attr::eval::no_script_unit() {
            return Err(NotYet::not_ported(
                format!(
                    "{unit}: scripted context resolver {class_path}.GetAttributeContext cannot run during load-free, script-free preflight"
                ),
                "NATIVE_ATTRIBUTES.md section 5",
            )
            .into());
        }
        let function = self.find_method(class, "GetAttributeContext", None)?;
        let Some(function) = function.filter(|f| self.function(*f).is_some_and(|d| !d.is_native())) else {
            return Err(NotYet::not_read(
                format!("{class_path}.GetAttributeContext: no script function to run"),
                "NATIVE_ATTRIBUTES.md section 5",
            )
            .into());
        };
        let params = self.function(function).map(|d| d.params.clone()).unwrap_or_default();
        // Both arguments are bound by name, without case (review r2 of PR #360); a function that lacks either name is
        // refused rather than given a zero (review r1).
        let named = |vm: &Vm, d: &PropertyDecl, wanted: &str| vm.space.names.text(d.name).eq_ignore_ascii_case(wanted);
        for wanted in ["Attribute", "AttributeContextSource"] {
            if !params.iter().any(|d| named(self, d, wanted)) {
                return Err(NotYet::not_read(
                    format!(
                        "{class_path}.GetAttributeContext has no parameter {wanted}: the parameters are bound by name"
                    ),
                    "NATIVE_ATTRIBUTES.md section 5",
                )
                .into());
            }
        }
        let args = params
            .iter()
            .map(|d| {
                if named(self, d, "Attribute") {
                    Value::Object(Some(attribute))
                } else if named(self, d, "AttributeContextSource") {
                    Value::Object(source)
                } else {
                    self.space.classes.zero_value(&d.kind)
                }
            })
            .collect();
        match self.call(function, Some(resolver), args).map_err(|e| self.attr_boundary(e))?.ret {
            Value::Object(o) | Value::Interface(o) => Ok(o),
            other => Err(AttrError::BadData {
                reason: format!(
                    "{class_path}.GetAttributeContext returned a {}, not an object",
                    other.kind_name()
                )
                .into(),
            }),
        }
    }

    /// The VM's clock: the running world's `TimeSeconds` (decision 2026-11-16-80).
    /// In `ParityMode::Off`, rejects non-finite clock values (UNVERIFIED in game).
    fn time_seconds(&mut self) -> Result<Option<f32>, AttrError> {
        let time = self.clock.time_seconds();
        if self.parity == ParityMode::Off && !time.is_finite() {
            return Err(AttrError::BadData {
                reason: format!("VM clock TimeSeconds is not finite ({time})").into(),
            });
        }
        Ok(Some(time))
    }

    /// Calls `GetCurrencyOnHand(form)` on `info` (virtual lookup on its loaded class code, in its state, as
    /// `ow_combat::hit::call_method` does), so the answer is whatever the VM has
    /// bound for it (`ow_combat::down` binds the native; unbound, the stub policy's answer or its `NotYet`). A class
    /// with no such function is `NotYet { NotRead }`; an answer that is not an int is bad data (decision
    /// 2026-11-16-80).
    fn currency_on_hand(&mut self, info: ObjRef, form: u8) -> Result<i32, AttrError> {
        // The bound combat native still uses the Reference zero stand-in for keys. Off cannot
        // answer until the owner controller's key count is represented (or opt-in GoldenKeyBalance
        // is enabled; UNVERIFIED in game).
        if self.parity == ParityMode::Off
            && form == 3
            && let Some(keys) = self.service::<GoldenKeyBalance>()
        {
            let balance = keys
                .try_borrow()
                .map_err(|_| self.attr_boundary(VmError::ServiceBorrowed(GOLDEN_KEY_BALANCE_KEY)))?;
            return Ok(balance.count());
        }
        if self.parity != ParityMode::Reference && form == 3 {
            return Err(NotYet::not_read(
                "GetCurrencyOnHand: the owner controller's golden-key count is not represented",
                "NATIVE_CONTROLLER_HELPERS.md (GetCurrencyOnHand)",
            )
            .into());
        }
        let (class, state) = {
            let o = self.space.heap.get(info)?;
            (o.class, o.state)
        };
        let function = match self.find_loaded_method(class, "GetCurrencyOnHand", state) {
            Some(found) => found,
            None => self.find_method(class, "GetCurrencyOnHand", state)?,
        };
        let Some(function) = function else {
            return Err(NotYet::not_read(
                "GetCurrencyOnHand: the replication info's class has no such function",
                "NATIVE_ATTR_RESOLVERS.md section 2",
            )
            .into());
        };
        match self.call(function, Some(info), vec![Value::Byte(form)]).map_err(|e| self.attr_boundary(e))?.ret {
            Value::Int(n) => Ok(n),
            other => Err(AttrError::BadData {
                reason: format!("GetCurrencyOnHand returned a {}, not an int", other.kind_name()).into(),
            }),
        }
    }

    fn set_currency_on_hand(&mut self, info: ObjRef, form: u8, amount: i32) -> Result<(), AttrError> {
        if self.parity == ParityMode::Off
            && form == 3
            && let Some(keys) = self.service::<GoldenKeyBalance>()
        {
            let mut balance = keys
                .try_borrow_mut()
                .map_err(|_| self.attr_boundary(VmError::ServiceBorrowed(GOLDEN_KEY_BALANCE_KEY)))?;
            balance.set(amount);
            return Ok(());
        }
        let (class, state) = {
            let o = self.space.heap.get(info)?;
            (o.class, o.state)
        };
        let function = match self.find_loaded_method(class, "SetCurrencyOnHand", state) {
            Some(found) => found,
            None => self.find_method(class, "SetCurrencyOnHand", state)?,
        };
        let Some(function) = function else {
            return Err(AttrError::BadData {
                reason: "SetCurrencyOnHand: the replication info's class has no such function".into(),
            });
        };
        self.call(function, Some(info), vec![Value::Byte(form), Value::Int(amount)])
            .map_err(|e| self.attr_boundary(e))?;
        Ok(())
    }

    fn check_currency_write(&mut self, info: ObjRef, form: u8, needs_read: bool) -> Result<(), AttrError> {
        let opt_in_keys = if self.parity == ParityMode::Off && form == 3 {
            self.service::<GoldenKeyBalance>()
        } else {
            None
        };
        if needs_read && self.parity != ParityMode::Reference && form == 3 && opt_in_keys.is_none() {
            return Err(NotYet::not_ported(
                "GetCurrencyOnHand: the owner controller's golden-key count is not wired in AttrWorld",
                "NATIVE_MISSION_VENDORS_AND_ATTR_RESOLVER_GAPS.md section 4.2",
            )
            .into());
        }
        let (class, state, slot_len) = {
            let o = self.space.heap.get(info)?;
            (o.class, o.state, o.slots.len())
        };
        let not_ready = match self.space.classes.get_layout(class) {
            Some(l) => !l.is_defined() || slot_len < l.slot_count() as usize,
            None => true,
        };
        if self.defs.is_unloaded(&self.space, info) || self.defs.is_failed(&self.space, info) || not_ready {
            return Err(NotYet::not_ported(
                "CurrencyAttributeValueResolver: replication info or class code is not loaded",
                "NATIVE_MISSION_VENDORS_AND_ATTR_RESOLVER_GAPS.md section 4.2",
            )
            .into());
        }
        if let Some(keys) = opt_in_keys {
            let _ = keys
                .try_borrow_mut()
                .map_err(|_| self.attr_boundary(VmError::ServiceBorrowed(GOLDEN_KEY_BALANCE_KEY)))?;
            return Ok(());
        }
        if self.parity == ParityMode::Off
            && let Some(p) = self.space.prop(class, "Currency")
            && self.defs.is_skipped_or_inherited(&self.space, info, p)
        {
            return Err(NotYet::not_read(
                "CurrencyAttributeValueResolver: Currency was skipped when loading this object or its archetype",
                "NATIVE_MISSION_VENDORS_AND_ATTR_RESOLVER_GAPS.md section 4.2",
            )
            .into());
        }
        if needs_read {
            let f_get = match self.find_loaded_method(class, "GetCurrencyOnHand", state) {
                Some(Some(f)) => f,
                Some(None) => {
                    return Err(AttrError::BadData {
                        reason: "GetCurrencyOnHand: the replication info's class has no such function".into(),
                    });
                }
                None => {
                    return Err(NotYet::not_ported(
                        "CurrencyAttributeValueResolver: replication info or class code is not loaded",
                        "NATIVE_MISSION_VENDORS_AND_ATTR_RESOLVER_GAPS.md section 4.2",
                    )
                    .into());
                }
            };
            self.check_call(f_get, vec![Value::Byte(form)]).map_err(|e| self.attr_boundary(e))?;
        }
        let f_set = match self.find_loaded_method(class, "SetCurrencyOnHand", state) {
            Some(Some(f)) => f,
            Some(None) => {
                return Err(AttrError::BadData {
                    reason: "SetCurrencyOnHand: the replication info's class has no such function".into(),
                });
            }
            None => {
                return Err(NotYet::not_ported(
                    "CurrencyAttributeValueResolver: replication info or class code is not loaded",
                    "NATIVE_MISSION_VENDORS_AND_ATTR_RESOLVER_GAPS.md section 4.2",
                )
                .into());
            }
        };
        self.check_call(f_set, vec![Value::Byte(form), Value::Int(0)]).map_err(|e| self.attr_boundary(e))?;
        Ok(())
    }

    /// The VM's own pair ([`Vm::global_slots`]).
    fn global_slots(&mut self) -> &mut GlobalSlots {
        &mut self.global_slots
    }

    /// Dispatches the owner class's notification override (NATIVE_ATTRIBUTES.md section 4), found by walking the
    /// owner's class chain; the override gets the whole VM (no heap borrow is held while it runs) and `forms`, and may
    /// run script. With no override in the chain nothing happens: the record reads the base implementation as doing
    /// nothing. Status: UNVERIFIED. Owners whose override the record leaves open (weapon `ClipSize`, inventory
    /// manager `WeaponReadyMax`, interactive object `MaxHealth`, game info `ShopTimerRate`) are the owning pack's to
    /// register, as a `NotYet` override until read.
    fn attribute_changed(
        &mut self,
        owner: ObjRef,
        value_prop: PropId,
        forms: NumForms,
    ) -> Result<(), AttrError> {
        match self.notify_override(owner)? {
            Some(f) => f(self, owner, value_prop, forms),
            None => Ok(()),
        }
    }

    /// The VM's `GameRng` C-`rand()` stream `s` (the VM always has one).
    fn rng(&mut self, s: CrtStream) -> Result<&mut dyn Rand15, AttrError> {
        Ok(self.rng.crt(s))
    }
}

/// RAII drop guard decrementing `Vm::active_calls` on normal return, error, or panic unwind.
struct ActiveCallGuard<'a>(&'a mut Vm);
impl Drop for ActiveCallGuard<'_> {
    fn drop(&mut self) {
        self.0.active_calls -= 1;
    }
}

/// RAII drop guard decrementing `Vm::script_depth` on normal return, error, or panic unwind.
struct ScriptDepthGuard<'a>(&'a mut Vm);
impl Drop for ScriptDepthGuard<'_> {
    fn drop(&mut self) {
        self.0.script_depth -= 1;
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod shadow_tests;
