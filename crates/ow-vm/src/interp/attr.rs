//! Owner: lane W3-INTERP. Opcode 0x5F, "let attribute" (NATIVE_BYTECODE_OPCODES.md, UNVERIFIED in the running game):
//! the port of `letAttribute` in `src/interp.cpp`.
//!
//! The left side names an attribute value property (a bare 0x5E, or `Context(...)` around one). The right side is
//! converted by the VM's assignment rule against the property's base companion, then `ow_attr::registry::let_base`
//! stores it into the base and recomputes the value from the base and the modifier stack in the 0x5F precision
//! (`CombineForm::Vm5F`). No change notification runs, and the engine's replication-dirty hook (an empty virtual in
//! the classes read) is skipped, as in the C++. A None context logs the error and still evaluates the right side.

use ow_attr::stack::CombineForm;
use ow_object::ids::PropAddr;
use ow_script::decode::Expr;
use ow_script::ops::op;

use super::convert;
use super::eval::{Ctx, Frame, context_target, eval, note_none_context};
use super::load::{decl_at, loaded_for_read, script_error};
use crate::api::Vm;
use crate::error::VmError;

pub(crate) fn let_attribute(vm: &mut Vm, f: &mut Frame, e: &Expr, ctx: Ctx) -> Result<(), VmError> {
    let path = f.path().to_string();
    let mut left = e.kids.first().ok_or_else(|| {
        script_error(&path, format!("let attribute: missing left operand in {path}"))
    })?;
    let rhs_expr = e.kids.get(1).ok_or_else(|| {
        script_error(&path, format!("let attribute: missing right operand in {path}"))
    })?;
    if left.op == op::DYN_ARRAY_LENGTH {
        vm.log
            .push("Illegal call to execLetAttribute() for Array".to_string());
        return Ok(());
    }
    let mut container = ctx;
    while matches!(left.op, op::CONTEXT | op::CLASS_CONTEXT) {
        container = context_target(vm, f, left, container)?;
        if container.is_none() {
            break;
        }
        left = left.kids.get(1).ok_or_else(|| {
            script_error(&path, format!("let attribute: context missing member operand in {path}"))
        })?;
    }
    let Some(object) = container else {
        note_none_context(vm, f);
        vm.log
            .push("Attempt to assign attribute through None".to_string());
        eval(vm, f, rhs_expr, ctx)?;
        return Ok(());
    };
    if left.op != op::OP_5E {
        return Err(script_error(
            &path,
            format!("let attribute: the left side is not an attribute reference in {path}"),
        ));
    }
    let prop_ref = *left.refs.first().ok_or_else(|| {
        script_error(&path, format!("let attribute: missing property reference in {path}"))
    })?;
    let decl = decl_at(vm, f.code.package, prop_ref, &path)?;
    let name = vm.space.names.text(decl.name).into_owned();
    if !decl.kind.is_attribute() || !decl.is_stack_attribute() {
        return Err(script_error(
            &path,
            format!("let attribute: {name} is not an attribute value property in {path}"),
        ));
    }
    // The companions come from the property's declaring class, before the right side runs (the C++ `companions()`
    // reads the declaration's own references first).
    let no_companions = || {
        script_error(
            &path,
            format!("let attribute: {name} has no modifier stack and base value in {path}"),
        )
    };
    let (package, export) = decl.source.ok_or_else(no_companions)?;
    let outer = usize::try_from(export)
        .ok()
        .and_then(|u| u.checked_sub(1))
        .and_then(|u| vm.defs.packages().get(package).exports.get(u))
        .ok_or_else(no_companions)?
        .outer;
    let declaring = super::load::class_at(vm, package, outer, &path)?.ok_or_else(no_companions)?;
    let companions = vm
        .space
        .classes
        .prop(declaring, decl.name)
        .and_then(|p| vm.space.classes.decl(p))
        .and_then(|d| d.attr)
        .ok_or_else(no_companions)?;
    let rhs = eval(vm, f, rhs_expr, ctx)?;
    // The value, its base and its stack are found on the object by name, as the C++ does (`interp.cpp:588-592`).
    let missing = || {
        script_error(
            &path,
            format!("let attribute: {name} is missing on its object in {path}"),
        )
    };
    if !loaded_for_read(vm, object, &path)? {
        return Err(missing());
    }
    let class = vm.space.heap.get(object)?.class;
    let companions = vm
        .space
        .classes
        .prop(class, decl.name)
        .and_then(|p| vm.space.classes.decl(p))
        .and_then(|d| d.attr)
        .filter(|c| {
            let named = |p| vm.space.classes.decl(p).map(|d| d.name);
            named(c.base) == named(companions.base) && named(c.stack) == named(companions.stack)
        })
        .ok_or_else(missing)?;
    let base = vm
        .space
        .read(object, PropAddr::scalar(companions.base))?
        .clone();
    let rhs = convert::assign(vm, &base, rhs);
    ow_attr::registry::let_base(&mut vm.space, object, companions, rhs, CombineForm::Vm5F)?;
    Ok(())
}
