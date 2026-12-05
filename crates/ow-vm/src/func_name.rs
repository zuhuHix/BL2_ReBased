//! Owner: lane IMPL-GET-FUNC-NAME (decision 2026-11-19-178), completed by lane IMPL-HOLDS-AND-FUNC-NAME-GAPS
//! (decision 2026-12-05-62). `Object.GetFuncName()`, the stock UE3 Core native that returns the name of the active
//! script call frame's execution node. AI-assisted (Antigravity).
//!
//! **Clean room.** Implemented from `docs/verification/NATIVE_HOLDS_AND_FUNC_NAME_GAPS.md` §1 (PR `#932`, decision
//! `2026-12-05-60`) alone; this lane did not read the executable. **UNVERIFIED in the running game.**
//!
//! **Off only** (`ParityMode::Reference` keeps its stub policy: the C++ VM has no binding), first-wins.
//! Zero `NotRead` stops remain in this module:
//! - Empty script call stack (`vm.code.stack` empty): returns `'None'` (`NameId::NONE`) with zero heap or name-table
//!   mutations.
//! - Active script function frame (`UFunction`, including state-scoped functions and ordinary functions whose name
//!   happens to be `<state code>`): returns the function path's leaf name (`ObjectPath::name`).
//! - Active state-code frame (`UState`, flagged by `declare_state_code` with path `<state_path>.<state code>`):
//!   strips `.<state code>` and returns `<state_path>`'s leaf name (after the last `.` or `:`); a malformed
//!   state-code path lacking a non-empty parent state segment returns `VmError::Script` with zero mutations.
//! - Undeclared frame `FuncId` on `vm.code.stack`: returns `VmError::Script` with zero mutations.

use std::rc::Rc;

use ow_core::ParityMode;
use ow_object::ids::NameId;
use ow_object::value::Value;

use crate::api::{NativeCall, Vm};
use crate::error::VmError;

/// The native key.
pub const KEY: &str = "Object.GetFuncName()";
/// The record of the rule.
pub const RECORD: &str = "docs/verification/NATIVE_HOLDS_AND_FUNC_NAME_GAPS.md";
/// The suffix `declare_state_code` appends to a state's path.
const STATE_CODE_SUFFIX: &str = ".<state code>";

/// Binds `Object.GetFuncName()` in Off, unless another pack bound it first.
pub(crate) fn register(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off || vm.has_native(KEY) {
        return Ok(());
    }
    vm.register_native(KEY, Rc::new(get_func_name))
}

/// The rule (module documentation).
pub(crate) fn get_func_name(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let Some(&f) = c.vm.code.stack.last() else {
        return Ok(Value::Name(NameId::NONE));
    };
    let Some(decl) = c.vm.function(f) else {
        return Err(VmError::Script {
            function: KEY.to_string(),
            message: format!("GetFuncName: running frame {f:?} is not declared in the VM"),
        });
    };
    let name = if crate::interp::is_state_code(c.vm, f) {
        let full = decl.path.as_str();
        let Some(parent) = full.strip_suffix(STATE_CODE_SUFFIX) else {
            return Err(VmError::Script {
                function: KEY.to_string(),
                message: format!("GetFuncName: state-code frame path '{full}' has no '{STATE_CODE_SUFFIX}' suffix"),
            });
        };
        let leaf = parent.rsplit(['.', ':']).next().unwrap_or("");
        if leaf.is_empty() {
            return Err(VmError::Script {
                function: KEY.to_string(),
                message: format!("GetFuncName: state-code frame path '{full}' has no parent state name"),
            });
        }
        leaf.to_string()
    } else {
        decl.path.name().to_string()
    };
    let id = match c.vm.space.names.find(&name) {
        Some(id) => id,
        None => c.vm.space.names.intern(&name),
    };
    Ok(Value::Name(id))
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use ow_attr::AttributeSystem;
    use ow_core::{ObjectPath, ParityMode};
    use ow_defs::DefStore;
    use ow_object::heap::ObjectSpace;
    use ow_object::ids::NameId;
    use ow_object::value::Value;

    use super::*;
    use crate::api::FunctionDecl;

    fn vm(mode: ParityMode) -> Vm {
        Vm::new(ObjectSpace::new(), DefStore::new_empty(), Rc::new(AttributeSystem::new_empty()), mode)
    }

    /// The innermost running script function's name, as a name; the outer one when the inner returned. Invented
    /// functions stand for the frames (the test pushes them as the interpreter does around a script function).
    #[test]
    fn the_answer_is_the_innermost_script_function_s_name() {
        let mut vm = vm(ParityMode::Off);
        let outer = vm.declare_function(FunctionDecl::script(ObjectPath::parse("Toy.ToySkill.OnToyEvent").unwrap())).unwrap();
        let inner = vm.declare_function(FunctionDecl::script(ObjectPath::parse("Toy.ToySkill.Helper").unwrap())).unwrap();
        let native = vm.declare_function(FunctionDecl::native(ObjectPath::parse("Core.Object.GetFuncName").unwrap(), KEY)).unwrap();
        vm.code.stack.push(outer);
        let mut c = NativeCall::new(&mut vm, native, None, Vec::new());
        let got = get_func_name(&mut c).unwrap();
        let Value::Name(n) = got else { panic!("{got:?}") };
        assert_eq!(vm.space.names.text(n), "OnToyEvent");
        vm.code.stack.push(inner);
        let mut c = NativeCall::new(&mut vm, native, None, Vec::new());
        let Value::Name(n) = get_func_name(&mut c).unwrap() else { panic!() };
        assert_eq!(vm.space.names.text(n), "Helper", "the innermost");
        vm.code.stack.pop();
        let mut c = NativeCall::new(&mut vm, native, None, Vec::new());
        let Value::Name(n) = get_func_name(&mut c).unwrap() else { panic!() };
        assert_eq!(vm.space.names.text(n), "OnToyEvent", "back to the outer");
        vm.code.stack.clear();
    }

    /// With no script function running, returns `'None'` (`NameId::NONE`) with zero heap or name-table mutations.
    #[test]
    fn with_no_script_frame_it_returns_none_name() {
        let mut vm = vm(ParityMode::Off);
        let native = vm.declare_function(FunctionDecl::native(ObjectPath::parse("Core.Object.GetFuncName").unwrap(), KEY)).unwrap();
        let heap = format!("{:?}", vm.space.heap);
        let names = format!("{:?}", vm.space.names);
        let mut c = NativeCall::new(&mut vm, native, None, Vec::new());
        let got = get_func_name(&mut c).unwrap();
        assert_eq!(got, Value::Name(NameId::NONE));
        assert_eq!(vm.space.names.text(NameId::NONE), "None");
        assert_eq!(format!("{:?}", vm.space.heap), heap);
        assert_eq!(format!("{:?}", vm.space.names), names, "zero name-table mutations");
    }

    /// State-scoped functions answer their own name; state code answers the state's own leaf name; an ordinary
    /// function spelled `<state code>` still answers `<state code>`; malformed state-code paths and undeclared
    /// frame `FuncId`s return `VmError::Script` with zero heap or name-table mutations.
    #[test]
    fn state_functions_state_code_and_unknown_frames() {
        let mut vm = vm(ParityMode::Off);
        let in_state = vm
            .declare_function(FunctionDecl::script(ObjectPath::parse("Toy.ToySkill.ToyState:OnToyEvent").unwrap()))
            .unwrap();
        // State code as W5-STATES declares it (the interpreter's flag), and an ordinary declaration spelled the same
        // way, which is a function like any other (review r2 of #564).
        let object = vm.space.classes.define("Core.Object", None, vec![]).unwrap();
        let state_code = crate::interp::declare_state_code(
            &mut vm,
            0,
            object,
            "Toy.ToySkill.ToyState.<state code>",
            ow_script::function::FunctionInfo::default(),
        )
        .unwrap();
        let bad_state_code = crate::interp::declare_state_code(
            &mut vm,
            0,
            object,
            "Toy.ToySkill.MalformedNoSuffix",
            ow_script::function::FunctionInfo::default(),
        )
        .unwrap();
        let empty_parent_state_code = crate::interp::declare_state_code(
            &mut vm,
            0,
            object,
            "<state code>",
            ow_script::function::FunctionInfo::default(),
        )
        .unwrap();
        let spelled = vm
            .declare_function(FunctionDecl::script(ObjectPath::parse("Toy.ToySkill.OtherState.<state code>").unwrap()))
            .unwrap();
        let native = vm.declare_function(FunctionDecl::native(ObjectPath::parse("Core.Object.GetFuncName").unwrap(), KEY)).unwrap();
        vm.code.stack.push(in_state);
        let mut c = NativeCall::new(&mut vm, native, None, Vec::new());
        let Value::Name(n) = get_func_name(&mut c).unwrap() else { panic!() };
        assert_eq!(vm.space.names.text(n), "OnToyEvent", "a state-scoped function, past the ':'");
        // State code returns the running state's leaf name (`ToyState`).
        vm.code.stack.push(state_code);
        let mut c = NativeCall::new(&mut vm, native, None, Vec::new());
        let Value::Name(n) = get_func_name(&mut c).unwrap() else { panic!() };
        assert_eq!(vm.space.names.text(n), "ToyState", "state code returns the state's own leaf name");
        vm.code.stack.pop();
        // Malformed state-code paths fail with VmError::Script and zero name-table mutations.
        for bad in [bad_state_code, empty_parent_state_code] {
            vm.code.stack.push(bad);
            let names = format!("{:?}", vm.space.names);
            let mut c = NativeCall::new(&mut vm, native, None, Vec::new());
            assert!(matches!(get_func_name(&mut c), Err(VmError::Script { .. })));
            assert_eq!(format!("{:?}", vm.space.names), names, "zero name-table mutations on malformed state code");
            vm.code.stack.pop();
        }
        // Ordinary function spelled `<state code>` is not flagged as state code and keeps `<state code>`.
        vm.code.stack.push(spelled);
        let mut c = NativeCall::new(&mut vm, native, None, Vec::new());
        let Value::Name(n) = get_func_name(&mut c).unwrap() else { panic!() };
        assert_eq!(vm.space.names.text(n), "<state code>", "an ordinary function is answered, whatever its spelling");
        // Undeclared synthetic FuncId fails with VmError::Script and zero name-table mutations.
        vm.code.stack.clear();
        vm.code.stack.push(ow_object::ids::FuncId::new(9_999));
        let names = format!("{:?}", vm.space.names);
        let mut c = NativeCall::new(&mut vm, native, None, Vec::new());
        assert!(matches!(get_func_name(&mut c), Err(VmError::Script { .. })));
        assert_eq!(format!("{:?}", vm.space.names), names, "zero name-table mutations on undeclared FuncId");
        vm.code.stack.clear();
    }

    /// Review r1 of #564: through the registered binding, from bytecode. An invented `Core.upk`: `Object` with the
    /// native `GetFuncName`, a native `Bounce`, and the script functions `Probe` (returns `GetFuncName()`), `Inner`
    /// (the same) and `Outer` (returns `Bounce()`). `Bounce` calls `Inner` back from native code, then asks
    /// `GetFuncName` itself: the callee's name first, the caller's (`Outer`) after the callee returned.
    #[test]
    fn through_the_binding_from_bytecode_and_a_native_calling_back() {
        use std::cell::RefCell;

        use ow_defs::identity::IdentityPolicy;
        use ow_package::testkit::script::{FunctionSpec, ScriptToy};

        const NATIVE: u32 = 0x400 | 0x20000 | 0x1;
        const SCRIPT: u32 = 0x1 | 0x2 | 0x20000;
        let mut t = ScriptToy::with_imports(&["Class", "Function", "NameProperty"]);
        let object = t.class("Object", 0);
        let get = t.function(object, "GetFuncName", &[], Some(("Name", 0)), &[], &FunctionSpec::new(NATIVE | 0x2000, "GetFuncName"), |_| None);
        let bounce = t.function(object, "Bounce", &[], Some(("Name", 0)), &[], &FunctionSpec::new(NATIVE, "Bounce"), |_| None);
        let body = |callee: i32| {
            move |_: &ow_package::testkit::script::FunctionIds| {
                let mut a = ow_package::testkit::script::Asm::new();
                a.stmt().raw(&[0x04]);
                a.final_function(callee, |_| {});
                a.end();
                Some(a)
            }
        };
        t.function(object, "Probe", &[], Some(("Name", 0)), &[], &FunctionSpec::new(SCRIPT, "Probe"), body(get.function));
        t.function(object, "Inner", &[], Some(("Name", 0)), &[], &FunctionSpec::new(SCRIPT, "Inner"), body(get.function));
        t.function(object, "Outer", &[], Some(("Name", 0)), &[], &FunctionSpec::new(SCRIPT, "Outer"), body(bounce.function));
        let bytes = t.build();
        let dir = std::env::temp_dir().join(format!("ow-vm-funcname-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let defs = DefStore::from_synthetic(&dir, &[("Core.upk", bytes.as_slice())], IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
        let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
        register(&mut vm).unwrap();
        let seen: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
        let record = seen.clone();
        vm.register_native(
            "Object.Bounce()",
            Rc::new(move |c: &mut NativeCall<'_>| {
                let inner = c.vm.find_function("Core.Object.Inner")?;
                let got = c.call_script(inner, None, vec![])?.ret;
                let Value::Name(n) = got else { panic!("{got:?}") };
                record.borrow_mut().push(c.vm.space.names.text(n).to_string());
                let me = get_func_name(c)?;
                let Value::Name(m) = me else { panic!() };
                record.borrow_mut().push(c.vm.space.names.text(m).to_string());
                Ok(me)
            }),
        )
        .unwrap();
        let probe = vm.find_function("Core.Object.Probe").unwrap();
        let Value::Name(n) = vm.call(probe, None, vec![]).unwrap().ret else { panic!() };
        assert_eq!(vm.space.names.text(n), "Probe", "the binding, from bytecode");
        let outer = vm.find_function("Core.Object.Outer").unwrap();
        let Value::Name(n) = vm.call(outer, None, vec![]).unwrap().ret else { panic!() };
        assert_eq!(vm.space.names.text(n), "Outer");
        assert_eq!(*seen.borrow(), ["Inner", "Outer"], "the callee's name, then the caller's after it returned");
        drop(vm);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Off binds it, first-wins; Reference leaves it unbound.
    #[test]
    fn off_binds_it_and_reference_does_not() {
        let mut off = vm(ParityMode::Off);
        register(&mut off).unwrap();
        assert!(off.has_native(KEY));
        register(&mut off).unwrap();
        let mut reference = vm(ParityMode::Reference);
        register(&mut reference).unwrap();
        assert!(!reference.has_native(KEY));
    }
}
