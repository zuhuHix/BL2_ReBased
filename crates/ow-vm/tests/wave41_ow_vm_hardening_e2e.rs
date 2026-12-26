//! Wave 41 (`w41-ow-vm-hardening`): deterministic zero-panic & bounds hardening E2E tests for `ow-vm`.
//! Synthetic fixtures only (AGENTS.md Rule 9); no game data. AI-assisted (Antigravity).

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::AttributeSystem;
use ow_core::{ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::ObjectSpace;
use ow_object::ids::ClassId;
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_package::testkit::script::{Asm, FunctionSpec, Param, ScriptToy};
use ow_vm::api::{FunctionDecl, StubPolicy, Vm};
use ow_vm::error::VmError;
use ow_vm::interp::{describe, describe_for_string};
use ow_vm::natives_core;

const SCRIPT_FLAGS: u32 = 0x1 | 0x2 | 0x20000;

static NEXT_DIR: AtomicU32 = AtomicU32::new(0);

struct TempVm {
    vm: Vm,
    dir: PathBuf,
}

impl Drop for TempVm {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn build_vm_from_pkg(bytes: &[u8], mode: ParityMode) -> TempVm {
    let dir = std::env::temp_dir().join(format!(
        "ow-vm-w41-{}-{}",
        std::process::id(),
        NEXT_DIR.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let defs = DefStore::from_synthetic(
        &dir,
        &[("Core.upk", bytes)],
        IdentityPolicy::FirstInScanOrder,
        mode,
    )
    .expect("synthetic DefStore");
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        mode,
    )
    .with_stub_policy(StubPolicy::LogAndZero);
    natives_core::register(&mut vm).expect("register Core natives");
    TempVm { vm, dir }
}

fn bare_vm(mode: ParityMode) -> Vm {
    let mut vm = Vm::new(
        ObjectSpace::new(),
        DefStore::new_empty(),
        Rc::new(AttributeSystem::new_empty()),
        mode,
    )
    .with_stub_policy(StubPolicy::LogAndZero);
    natives_core::register(&mut vm).expect("register Core natives");
    vm
}

fn declare_native(
    vm: &mut Vm,
    path: &str,
    key: &str,
    params: &[(&str, PropKind, bool)],
    ret: Option<PropKind>,
) -> ow_object::ids::FuncId {
    let p_decls: Vec<PropertyDecl> = params
        .iter()
        .map(|(name, kind, is_out)| {
            let id = vm.space.names.intern(name);
            let mut d = PropertyDecl::new(id, kind.clone()).with_flags(PropertyDecl::PARAM);
            if *is_out {
                d = d.with_flags(PropertyDecl::PARAM | PropertyDecl::OUT);
            }
            d
        })
        .collect();
    let mut decl = FunctionDecl::native(ObjectPath::parse(path).unwrap(), key).with_params(p_decls);
    if let Some(kind) = ret {
        let r_id = vm.space.names.intern("ReturnValue");
        decl = decl.with_result(PropertyDecl::new(r_id, kind).with_flags(PropertyDecl::RETURN));
    }
    vm.declare_function(decl).unwrap()
}

/// Malformed/truncated bytecode and out-of-bounds jump targets return clean `VmError::Script` without panicking.
#[test]
fn malformed_bytecode_and_oob_jumps_return_clean_errors() {
    let mut t = ScriptToy::with_imports(&["Class", "Function", "IntProperty"]);
    let object = t.class("Object", 0);
    let box_cls = t.class("Box", object);

    // 1. Truncated IntConst (0x1D expects 4 bytes, only 2 given, no EndOfScript).
    t.function(
        box_cls,
        "TruncatedInt",
        &[],
        Some(("Int", 0)),
        &[],
        &FunctionSpec::new(SCRIPT_FLAGS, "TruncatedInt"),
        |_| {
            let mut a = Asm::new();
            a.raw(&[0x04, 0x1D, 0x01, 0x02]);
            Some(a)
        },
    );

    // 2. Unconditional Jump to an invalid/out-of-bounds offset 0xBEEF.
    t.function(
        box_cls,
        "BadJump",
        &[],
        Some(("Int", 0)),
        &[],
        &FunctionSpec::new(SCRIPT_FLAGS, "BadJump"),
        |_| {
            let mut a = Asm::new();
            a.stmt().raw(&[0x06]).w(0xBEEF);
            a.end();
            Some(a)
        },
    );

    // 3. JumpIfNot(false, 0xCAFE) -> bad jump target.
    t.function(
        box_cls,
        "BadJumpIfNot",
        &[],
        Some(("Int", 0)),
        &[],
        &FunctionSpec::new(SCRIPT_FLAGS, "BadJumpIfNot"),
        |_| {
            let mut a = Asm::new();
            a.stmt().raw(&[0x07]).w(0xCAFE).raw(&[0x28]); // 0x28 = EX_False
            a.end();
            Some(a)
        },
    );

    // 4. Tight infinite loop: Jump to offset 0.
    t.function(
        box_cls,
        "InfiniteLoop",
        &[],
        Some(("Int", 0)),
        &[],
        &FunctionSpec::new(SCRIPT_FLAGS, "InfiniteLoop"),
        |_| {
            let mut a = Asm::new();
            a.stmt().raw(&[0x06]).w(0);
            a.end();
            Some(a)
        },
    );

    // 5. Healthy function to verify VM stays usable after errors.
    t.function(
        box_cls,
        "Healthy",
        &[],
        Some(("Int", 0)),
        &[],
        &FunctionSpec::new(SCRIPT_FLAGS, "Healthy"),
        |_| {
            let mut a = Asm::new();
            a.stmt().raw(&[0x04]).int_const(42);
            a.end();
            Some(a)
        },
    );

    let bytes = t.build();
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let mut run = build_vm_from_pkg(&bytes, mode);
        run.vm.limits.step_limit = 500;
        run.vm.limits.max_call_depth = 16;
        let cls = run.vm.find_class("Core.Box").unwrap();
        let obj = run.vm.instantiate(cls, "B").unwrap();

        let f_trunc = run.vm.find_function("Core.Box.TruncatedInt").unwrap();
        assert!(matches!(
            run.vm.call(f_trunc, Some(obj), vec![]),
            Err(VmError::Script { .. })
        ));

        let f_jmp = run.vm.find_function("Core.Box.BadJump").unwrap();
        assert!(matches!(
            run.vm.call(f_jmp, Some(obj), vec![]),
            Err(VmError::Script { .. })
        ));

        let f_jn = run.vm.find_function("Core.Box.BadJumpIfNot").unwrap();
        assert!(matches!(
            run.vm.call(f_jn, Some(obj), vec![]),
            Err(VmError::Script { .. })
        ));

        let f_inf = run.vm.find_function("Core.Box.InfiniteLoop").unwrap();
        assert_eq!(
            run.vm.call(f_inf, Some(obj), vec![]),
            Err(VmError::StepLimit)
        );

        let f_ok = run.vm.find_function("Core.Box.Healthy").unwrap();
        assert_eq!(
            run.vm.call(f_ok, Some(obj), vec![]).unwrap().ret,
            Value::Int(42)
        );
    }
}

/// Self-recursive script function hits `max_call_depth` cleanly and leaves VM state clean for subsequent calls.
#[test]
fn recursion_depth_exhaustion_returns_clean_error_and_unwinds() {
    let mut t = ScriptToy::with_imports(&["Class", "Function", "IntProperty"]);
    let object = t.class("Object", 0);
    let rec_cls = t.class("Rec", object);
    let rec_fn = t.function(
        rec_cls,
        "Recurse",
        &[Param::new("Int", "N")],
        Some(("Int", 0)),
        &[],
        &FunctionSpec::new(SCRIPT_FLAGS, "Recurse"),
        |ids| {
            let mut a = Asm::new();
            a.stmt().raw(&[0x04]);
            a.final_function(ids.function, |a| {
                a.local(ids.get("N"));
            });
            a.end();
            Some(a)
        },
    );
    let _ = rec_fn;
    t.function(
        rec_cls,
        "One",
        &[],
        Some(("Int", 0)),
        &[],
        &FunctionSpec::new(SCRIPT_FLAGS, "One"),
        |_| {
            let mut a = Asm::new();
            a.stmt().raw(&[0x04, 0x26]); // EX_IntOne
            a.end();
            Some(a)
        },
    );

    let bytes = t.build();
    let mut run = build_vm_from_pkg(&bytes, ParityMode::Off);
    run.vm.limits.max_call_depth = 8;
    let cls = run.vm.find_class("Core.Rec").unwrap();
    let obj = run.vm.instantiate(cls, "R").unwrap();
    let f_rec = run.vm.find_function("Core.Rec.Recurse").unwrap();
    let err = run
        .vm
        .call(f_rec, Some(obj), vec![Value::Int(1)])
        .unwrap_err();
    assert!(
        matches!(&err, VmError::Script { message, .. } if message.contains("call depth limit")),
        "expected call depth limit error, got {err:?}"
    );
    let f_one = run.vm.find_function("Core.Rec.One").unwrap();
    assert_eq!(
        run.vm.call(f_one, Some(obj), vec![]).unwrap().ret,
        Value::Int(1)
    );
}

/// Division/modulo by zero, `i32::MIN / -1`, extreme shifts, and NaN/Inf float operations never panic.
#[test]
fn arithmetic_div_zero_overflow_shifts_and_nan_inf_are_panic_free() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let mut vm = bare_vm(mode);
        let div_i = declare_native(
            &mut vm,
            "Core.Object.DivI",
            "Object./(int,int)",
            &[("A", PropKind::Int, false), ("B", PropKind::Int, false)],
            Some(PropKind::Int),
        );
        let mod_i = declare_native(
            &mut vm,
            "Core.Object.ModI",
            "Object.%(int,int)",
            &[("A", PropKind::Int, false), ("B", PropKind::Int, false)],
            Some(PropKind::Int),
        );
        let shl_i = declare_native(
            &mut vm,
            "Core.Object.ShlI",
            "Object.<<(int,int)",
            &[("A", PropKind::Int, false), ("B", PropKind::Int, false)],
            Some(PropKind::Int),
        );
        let shr_i = declare_native(
            &mut vm,
            "Core.Object.ShrI",
            "Object.>>(int,int)",
            &[("A", PropKind::Int, false), ("B", PropKind::Int, false)],
            Some(PropKind::Int),
        );
        let ushr_i = declare_native(
            &mut vm,
            "Core.Object.UShrI",
            "Object.>>>(int,int)",
            &[("A", PropKind::Int, false), ("B", PropKind::Int, false)],
            Some(PropKind::Int),
        );
        let div_f = declare_native(
            &mut vm,
            "Core.Object.DivF",
            "Object./(float,float)",
            &[("A", PropKind::Float, false), ("B", PropKind::Float, false)],
            Some(PropKind::Float),
        );
        let mod_f = declare_native(
            &mut vm,
            "Core.Object.ModF",
            "Object.%(float,float)",
            &[("A", PropKind::Float, false), ("B", PropKind::Float, false)],
            Some(PropKind::Float),
        );
        let round_f = declare_native(
            &mut vm,
            "Core.Object.RoundF",
            "Object.Round(float)",
            &[("A", PropKind::Float, false)],
            Some(PropKind::Int),
        );

        assert_eq!(
            vm.call(div_i, None, vec![Value::Int(10), Value::Int(0)])
                .unwrap()
                .ret,
            Value::Int(0)
        );
        assert_eq!(
            vm.call(div_i, None, vec![Value::Int(i32::MIN), Value::Int(-1)])
                .unwrap()
                .ret,
            Value::Int(i32::MIN)
        );
        assert_eq!(
            vm.call(mod_i, None, vec![Value::Int(10), Value::Int(0)])
                .unwrap()
                .ret,
            Value::Int(0)
        );
        assert_eq!(
            vm.call(mod_i, None, vec![Value::Int(i32::MIN), Value::Int(-1)])
                .unwrap()
                .ret,
            Value::Int(0)
        );

        for shift in [i32::MIN, -1, 0, 31, 32, 64, i32::MAX] {
            vm.call(shl_i, None, vec![Value::Int(-1), Value::Int(shift)])
                .unwrap();
            vm.call(shr_i, None, vec![Value::Int(-1), Value::Int(shift)])
                .unwrap();
            vm.call(ushr_i, None, vec![Value::Int(-1), Value::Int(shift)])
                .unwrap();
        }

        for a in [0.0f32, -0.0, 1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1e30] {
            vm.call(round_f, None, vec![Value::Float(a)]).unwrap();
            for b in [0.0f32, -0.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
                vm.call(div_f, None, vec![Value::Float(a), Value::Float(b)])
                    .unwrap();
                vm.call(mod_f, None, vec![Value::Float(a), Value::Float(b)])
                    .unwrap();
            }
        }
    }
}

/// Dynamic array OOB reads, excessive length requests, and OOB removals never panic and enforce `MAX_ARRAY_LEN`.
#[test]
fn dyn_array_oob_and_excessive_growth_are_bounded() {
    let mut t = ScriptToy::with_imports(&["Class", "Function", "IntProperty", "ArrayProperty"]);
    let object = t.class("Object", 0);
    let holder = t.class("Holder", object);
    let inner = t.prop("Int", 0, "ItemsInner", 0, 0);
    let items = t.prop("Array", holder, "Items", 0, inner);
    t.p.set_outer(inner, items);

    // ReadAt(Idx): return Items[Idx]
    t.function(
        holder,
        "ReadAt",
        &[Param::new("Int", "Idx")],
        Some(("Int", 0)),
        &[],
        &FunctionSpec::new(SCRIPT_FLAGS, "ReadAt"),
        |ids| {
            let mut a = Asm::new();
            a.stmt()
                .raw(&[0x04, 0x10]) // Return DynArrayElement
                .local(ids.get("Idx"))
                .instance(items);
            a.end();
            Some(a)
        },
    );

    // SetLen(N): Items.Length = N
    t.function(
        holder,
        "SetLen",
        &[Param::new("Int", "N")],
        Some(("Int", 0)),
        &[],
        &FunctionSpec::new(SCRIPT_FLAGS, "SetLen"),
        |ids| {
            let mut a = Asm::new();
            a.stmt()
                .raw(&[0x04, 0x0F, 0x36]) // Return (Let (DynArrayLength Items) N)
                .instance(items)
                .local(ids.get("N"));
            a.end();
            Some(a)
        },
    );

    // RemoveRange(At, Count): Items.Remove(At, Count)
    t.function(
        holder,
        "RemoveRange",
        &[Param::new("Int", "At"), Param::new("Int", "Count")],
        None,
        &[],
        &FunctionSpec::new(SCRIPT_FLAGS, "RemoveRange"),
        |ids| {
            let mut a = Asm::new();
            a.stmt()
                .raw(&[0x40]) // EX_DynArrayRemove
                .instance(items)
                .local(ids.get("At"))
                .local(ids.get("Count"))
                .raw(&[0x16]);
            a.stmt().return_nothing();
            a.end();
            Some(a)
        },
    );

    let bytes = t.build();
    let mut run = build_vm_from_pkg(&bytes, ParityMode::Off);
    let cls = run.vm.find_class("Core.Holder").unwrap();
    let obj = run.vm.instantiate(cls, "H").unwrap();
    let f_read = run.vm.find_function("Core.Holder.ReadAt").unwrap();
    let f_len = run.vm.find_function("Core.Holder.SetLen").unwrap();
    let f_rem = run.vm.find_function("Core.Holder.RemoveRange").unwrap();

    for idx in [i32::MIN, -1, 0, 1, i32::MAX] {
        let res = run
            .vm
            .call(f_read, Some(obj), vec![Value::Int(idx)])
            .unwrap()
            .ret;
        assert_eq!(res, Value::None);
    }

    // Requesting > MAX_ARRAY_LEN (1 << 20) fails cleanly with VmError::Script, never OOMs.
    let err = run
        .vm
        .call(f_len, Some(obj), vec![Value::Int(2_000_000)])
        .unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "{err:?}");

    // Negative length is clamped to 0 cleanly.
    run.vm
        .call(f_len, Some(obj), vec![Value::Int(i32::MIN)])
        .unwrap();

    // OOB / negative / huge Remove calls are safe no-ops.
    for (at, count) in [(-5, 10), (0, -5), (100, i32::MAX), (i32::MAX, i32::MAX)] {
        run.vm
            .call(f_rem, Some(obj), vec![Value::Int(at), Value::Int(count)])
            .unwrap();
    }
}

/// Unknown `ClassId` on interface-rule registration/lookup and deeply nested values in `describe` never panic.
#[test]
fn unknown_class_interface_rules_and_deep_describe_do_not_panic() {
    let mut vm = bare_vm(ParityMode::Off);
    let unknown = ClassId::new(99_999);
    assert!(vm.interface_rule_for(unknown).is_none());

    let rule = Rc::new(|_: &mut Vm, _, _| Ok(None));
    vm.register_interface_rule(unknown, rule.clone()).unwrap();
    assert!(matches!(
        vm.register_interface_rule(unknown, rule),
        Err(VmError::Registration { .. })
    ));

    let unknown2 = ClassId::new(99_998);
    let ro_rule = Rc::new(|_: &Vm, _: &mut _, _, _| Ok(None));
    vm.register_read_only_interface_rule(unknown2, ro_rule.clone())
        .unwrap();
    assert!(matches!(
        vm.register_read_only_interface_rule(unknown2, ro_rule),
        Err(VmError::Registration { .. })
    ));

    // Synthetically deep Value::Array (500 levels > MAX_DESCRIBE_DEPTH = 256) terminates without stack overflow.
    let mut deep = Value::Int(7);
    for _ in 0..500 {
        deep = Value::array(vec![deep]);
    }
    let text = describe(&vm, &deep);
    assert!(text.contains("..."), "expected depth truncation marker");
    let _ = describe_for_string(&vm, &deep);
}

/// Deterministic seeded fuzz over 64 synthetic malformed bytecode payloads: zero panics and identical outcomes on replay.
#[test]
fn deterministic_fuzzed_bytecode_never_panics_and_replays_identically() {
    fn next_u64(state: &mut u64) -> u64 {
        let mut x = *state;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        *state = x;
        x
    }

    let mut t = ScriptToy::with_imports(&["Class", "Function", "IntProperty"]);
    let object = t.class("Object", 0);
    let fuzzer = t.class("Fuzz", object);
    let mut seed = 0x5741_5645_3431_564Du64;
    let count = 64usize;
    for i in 0..count {
        let len = (next_u64(&mut seed) % 48) as usize;
        let mut payload = Vec::with_capacity(len);
        for _ in 0..len {
            payload.push((next_u64(&mut seed) & 0xFF) as u8);
        }
        let name = format!("Fuzz{i}");
        t.function(
            fuzzer,
            &name,
            &[],
            Some(("Int", 0)),
            &[],
            &FunctionSpec::new(SCRIPT_FLAGS, &name),
            move |_| {
                let mut a = Asm::new();
                a.raw(&payload);
                Some(a)
            },
        );
    }
    let bytes = t.build();

    let run_once = || -> Vec<Result<String, String>> {
        let mut run = build_vm_from_pkg(&bytes, ParityMode::Off);
        run.vm.limits.step_limit = 200;
        run.vm.limits.max_call_depth = 8;
        let cls = run.vm.find_class("Core.Fuzz").unwrap();
        let obj = run.vm.instantiate(cls, "F").unwrap();
        let mut outcomes = Vec::with_capacity(count);
        for i in 0..count {
            let f = run
                .vm
                .find_function(&format!("Core.Fuzz.Fuzz{i}"))
                .unwrap();
            let outcome = match run.vm.call(f, Some(obj), vec![]) {
                Ok(r) => Ok(describe(&run.vm, &r.ret)),
                Err(e) => Err(e.to_string()),
            };
            outcomes.push(outcome);
        }
        outcomes
    };

    let first = run_once();
    let second = run_once();
    assert_eq!(first, second, "fuzzed bytecode outcomes must be deterministic");
}
