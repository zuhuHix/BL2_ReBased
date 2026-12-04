//! The player class's injured definition and its attribute/behavior definition handles, preloaded at the `maya` step's
//! Off set-up (lane IMPL-L13-INJURED-ATTR-PRELOAD, decision 2026-12-04-27). AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! In the game, `WillowCharacterClassDefinition.CharacterInjuredDefinition` and the attribute definitions, resolvers,
//! resources, and behaviors its `Injured` state entry (`WillowPawn.injured.BeginState` ->
//! `AttributeEffect.ApplyAttributeEffects` and `BehaviorBase.RunBehaviors` on `InjuredBehaviors`) reach are resident
//! in the startup/character packages. The port's store loads handles lazily, so
//! `AttributeDefinitionBase.ResolveContext`'s load-free preflight meets unloaded attribute definitions and resolver
//! chain entries.
//!
//! This Off-only harness input preloads, in deterministic order, bounded by [`MAX_DEPTH`] (tracking the shallowest
//! visited depth per object so visit order cannot cut off shallower paths) and [`MAX_OBJECTS`]. The walked field list
//! below is hand-picked and **UNVERIFIED**-complete:
//! 1. `class_def.CharacterInjuredDefinition` (when declared and non-None);
//! 2. every `AttributeEffectData` entry in `InjuredAttributeModifiers`: `AttributeToModify` and
//!    `BaseModifierValue.{BaseValueAttribute, InitializationDefinition}` (plus `PerGradeUpgrade`);
//! 3. every behavior in `InjuredBehaviors` (the only injured-definition behavior list `injured.BeginState` runs),
//!    plus each behavior's optional `AttributeEffects`, `AttributeEffect` (`SkillDefinition.SkillEffectDefinitions`),
//!    `Percentage` (`AttributeInitializationData`), and `Resource`;
//! 4. for each visited attribute definition: `ContextResolverChain`, `ValueResolverChain`, `Resource`, and
//!    `BaseValue` (for `DesignerAttributeDefinition`);
//! 5. for each visited resolver: `Resource`, `PrimaryHandResource`, `OffHandResource`, `ValueExpressions`,
//!    `DefaultValue`, and `BaseValue`;
//! 6. for each visited resource definition: `ResourceContextResolver`;
//! 7. for each visited initialization definition: `ValueFormula`, `ConditionalInitialization`, `RandomVariance`, and
//!    `RangeRestriction` (and their nested `AttributeInitializationData` / expression attribute operands).
//!
//! Unrelated non-behavior references on the injured definition (visual, camera, audio, interaction assets) and the
//! other injured-definition behavior lists not reached by `injured.BeginState` are not loaded. Behavior objects in
//! `InjuredBehaviors` are loaded regardless of class; only their attribute-related fields are followed. Each load is
//! logged ([`injured_attr_preload_line`]) as an UNVERIFIED stand-in for package loading. An object already resident is
//! not logged. A missing field or None reference is skipped silently; a non-resident stand-in is skipped and logged; a
//! failed load is returned as the step's error. `ParityMode::Reference` is a complete no-op.

use ow_core::{DetMap, ParityMode};
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::value::Value;
use ow_vm::api::Vm;
use ow_vm::error::VmError;

use super::{object_path, object_slot, objects_of, present, struct_field};

/// Maximum recursion depth for nested attribute, resolver, resource, and initialization chains.
pub(crate) const MAX_DEPTH: usize = 8;

/// Maximum distinct objects visited in one preload walk.
pub(crate) const MAX_OBJECTS: usize = 256;

/// Behavior list properties on `WillowGame.InjuredDefinition` reached by `WillowPawn.injured.BeginState`.
const INJURED_BEHAVIOR_LISTS: &[&str] = &["InjuredBehaviors"];

/// The log line of one injured-attribute set-up preload.
pub(crate) fn injured_attr_preload_line(path: &str) -> String {
    format!("harness input: set-up preload: {path} (UNVERIFIED: injured definition attribute handle)")
}

struct Walk {
    /// Shallowest depth at which each object has been visited, so an object first met near `max_depth` is
    /// re-walked if reached again at a strictly shallower depth.
    seen: DetMap<ObjRef, usize>,
    loaded: usize,
    max_depth: usize,
    max_objects: usize,
    depth_capped: bool,
    object_capped: bool,
}

impl Walk {
    fn new(max_depth: usize, max_objects: usize) -> Self {
        Self {
            seen: DetMap::new(),
            loaded: 0,
            max_depth,
            max_objects,
            depth_capped: false,
            object_capped: false,
        }
    }
}

/// Reads scalar property `name` of resident `o` when its class declares it.
fn prop_value(vm: &Vm, o: ObjRef, name: &str) -> Result<Option<Value>, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let Some(p) = vm.space.prop(class, name) else {
        return Ok(None);
    };
    Ok(Some(vm.space.read(o, PropAddr::scalar(p))?.clone()))
}

/// Loads `o` through the store when it is an unloaded handle, logged before the load. Answers whether it loaded.
fn load(vm: &mut Vm, o: ObjRef) -> Result<bool, VmError> {
    if !vm.defs.is_unloaded(&vm.space, o) {
        return Ok(false);
    }
    let path = vm.defs.handle_path(o).unwrap_or_else(|| object_path(vm, o));
    vm.log.push(injured_attr_preload_line(&path));
    let loaded = vm.defs.ensure_loaded(&mut vm.space, o);
    vm.log.extend(vm.defs.take_log());
    if let Err(e) = loaded {
        vm.log.push(format!("harness input: set-up preload: {path}: failed ({e})"));
        return Err(VmError::from(e));
    }
    Ok(true)
}

/// Visits `o` at `depth` (subject to `max_objects`), loading it if unloaded. Returns `true` when `o` is resident and
/// either newly visited or reached again at a strictly shallower depth so its children are walked without visit-order
/// cutoffs.
fn visit_object(vm: &mut Vm, o: ObjRef, depth: usize, what: &str, walk: &mut Walk) -> Result<bool, VmError> {
    if let Some(&prev_depth) = walk.seen.get(&o) {
        if depth >= prev_depth {
            return Ok(false);
        }
        walk.seen.insert(o, depth);
        return present(vm, o);
    }
    if walk.seen.len() >= walk.max_objects {
        if !walk.object_capped {
            walk.object_capped = true;
            vm.log.push(format!(
                "harness input: set-up preload: injured attribute walk hit the {}-object cap; stopped",
                walk.max_objects
            ));
        }
        return Ok(false);
    }
    walk.seen.insert(o, depth);
    if load(vm, o)? {
        walk.loaded += 1;
    }
    if present(vm, o)? {
        return Ok(true);
    }
    vm.log.push(format!(
        "harness input: set-up preload: the {what} {} is not resident; skipped",
        object_path(vm, o)
    ));
    Ok(false)
}

fn check_depth(vm: &mut Vm, depth: usize, walk: &mut Walk) -> bool {
    if depth >= walk.max_depth {
        if !walk.depth_capped {
            walk.depth_capped = true;
            vm.log.push(format!(
                "harness input: set-up preload: injured attribute walk hit the {}-level depth cap; stopped",
                walk.max_depth
            ));
        }
        return false;
    }
    true
}

fn visit_resource(vm: &mut Vm, res: ObjRef, depth: usize, walk: &mut Walk) -> Result<(), VmError> {
    if !check_depth(vm, depth, walk) || !visit_object(vm, res, depth, "resource definition", walk)? {
        return Ok(());
    }
    if let Some(resolver) = object_slot(vm, res, "ResourceContextResolver")? {
        visit_resolver(vm, resolver, depth + 1, walk)?;
    }
    Ok(())
}

fn visit_resolver(vm: &mut Vm, resolver: ObjRef, depth: usize, walk: &mut Walk) -> Result<(), VmError> {
    if !check_depth(vm, depth, walk) || !visit_object(vm, resolver, depth, "attribute resolver", walk)? {
        return Ok(());
    }
    for field in ["Resource", "PrimaryHandResource", "OffHandResource"] {
        if let Some(res) = object_slot(vm, resolver, field)? {
            visit_resource(vm, res, depth + 1, walk)?;
        }
    }
    if let Some(exprs) = prop_value(vm, resolver, "ValueExpressions")? {
        visit_conditional_exprs(vm, &exprs, depth + 1, walk)?;
    }
    for field in ["DefaultValue", "BaseValue"] {
        if let Some(init) = prop_value(vm, resolver, field)? {
            visit_init_data(vm, &init, depth + 1, walk)?;
        }
    }
    Ok(())
}

fn visit_attribute(vm: &mut Vm, attr: ObjRef, depth: usize, walk: &mut Walk) -> Result<(), VmError> {
    if !check_depth(vm, depth, walk) || !visit_object(vm, attr, depth, "injured attribute definition", walk)? {
        return Ok(());
    }
    for chain in ["ContextResolverChain", "ValueResolverChain"] {
        for resolver in objects_of(vm, attr, chain)? {
            visit_resolver(vm, resolver, depth + 1, walk)?;
        }
    }
    if let Some(res) = object_slot(vm, attr, "Resource")? {
        visit_resource(vm, res, depth + 1, walk)?;
    }
    // DesignerAttributeDefinition.BaseValue (AttributeInitializationData).
    if let Some(base) = prop_value(vm, attr, "BaseValue")? {
        visit_init_data(vm, &base, depth + 1, walk)?;
    }
    Ok(())
}

fn visit_conditional_exprs(vm: &mut Vm, cond: &Value, depth: usize, walk: &mut Walk) -> Result<(), VmError> {
    if !check_depth(vm, depth, walk) {
        return Ok(());
    }
    if let Some(default_val) = struct_field(vm, cond, "DefaultBaseValue") {
        visit_init_data(vm, &default_val, depth, walk)?;
    }
    if let Some(list) = struct_field(vm, cond, "ConditionalExpressionList") {
        for entry in list.elements().unwrap_or(&[]) {
            if let Some(exprs) = struct_field(vm, entry, "Expressions") {
                for expr in exprs.elements().unwrap_or(&[]) {
                    for op in ["AttributeOperand1", "AttributeOperand2"] {
                        if let Some(Value::Object(Some(attr))) = struct_field(vm, expr, op) {
                            visit_attribute(vm, attr, depth, walk)?;
                        }
                    }
                }
            }
            if let Some(if_true) = struct_field(vm, entry, "BaseValueIfTrue") {
                visit_init_data(vm, &if_true, depth, walk)?;
            }
        }
    }
    Ok(())
}

fn visit_init_def(vm: &mut Vm, def: ObjRef, depth: usize, walk: &mut Walk) -> Result<(), VmError> {
    if !check_depth(vm, depth, walk) || !visit_object(vm, def, depth, "attribute initialization definition", walk)? {
        return Ok(());
    }
    if let Some(formula) = prop_value(vm, def, "ValueFormula")? {
        for term in ["Multiplier", "Level", "Power", "Offset"] {
            if let Some(init) = struct_field(vm, &formula, term) {
                visit_init_data(vm, &init, depth + 1, walk)?;
            }
        }
    }
    if let Some(cond) = prop_value(vm, def, "ConditionalInitialization")? {
        visit_conditional_exprs(vm, &cond, depth + 1, walk)?;
    }
    if let Some(variance) = prop_value(vm, def, "RandomVariance")? {
        for bound in ["LowerBound", "UpperBound"] {
            if let Some(init) = struct_field(vm, &variance, bound) {
                visit_init_data(vm, &init, depth + 1, walk)?;
            }
        }
    }
    if let Some(range) = prop_value(vm, def, "RangeRestriction")? {
        for bound in ["MinValue", "MaxValue"] {
            if let Some(init) = struct_field(vm, &range, bound) {
                visit_init_data(vm, &init, depth + 1, walk)?;
            }
        }
    }
    Ok(())
}

fn visit_init_data(vm: &mut Vm, init: &Value, depth: usize, walk: &mut Walk) -> Result<(), VmError> {
    if !check_depth(vm, depth, walk) {
        return Ok(());
    }
    if let Some(Value::Object(Some(attr))) = struct_field(vm, init, "BaseValueAttribute") {
        visit_attribute(vm, attr, depth, walk)?;
    }
    if let Some(Value::Object(Some(def))) = struct_field(vm, init, "InitializationDefinition") {
        visit_init_def(vm, def, depth, walk)?;
    }
    Ok(())
}

fn visit_effect_array(vm: &mut Vm, holder: ObjRef, prop: &str, depth: usize, walk: &mut Walk) -> Result<(), VmError> {
    let Some(list) = prop_value(vm, holder, prop)? else {
        return Ok(());
    };
    for entry in list.elements().unwrap_or(&[]) {
        if let Some(Value::Object(Some(attr))) = struct_field(vm, entry, "AttributeToModify") {
            visit_attribute(vm, attr, depth, walk)?;
        }
        for init_field in ["BaseModifierValue", "PerGradeUpgrade"] {
            if let Some(init) = struct_field(vm, entry, init_field) {
                visit_init_data(vm, &init, depth, walk)?;
            }
        }
    }
    Ok(())
}

fn visit_behavior(vm: &mut Vm, beh: ObjRef, depth: usize, walk: &mut Walk) -> Result<(), VmError> {
    if !check_depth(vm, depth, walk) || !visit_object(vm, beh, depth, "injured behavior", walk)? {
        return Ok(());
    }
    visit_effect_array(vm, beh, "AttributeEffects", depth + 1, walk)?;
    if let Some(skill) = object_slot(vm, beh, "AttributeEffect")?
        && check_depth(vm, depth + 1, walk)
        && visit_object(vm, skill, depth + 1, "injured skill definition", walk)?
    {
        visit_effect_array(vm, skill, "SkillEffectDefinitions", depth + 2, walk)?;
    }
    if let Some(pct) = prop_value(vm, beh, "Percentage")? {
        visit_init_data(vm, &pct, depth + 1, walk)?;
    }
    if let Some(res) = object_slot(vm, beh, "Resource")? {
        visit_resource(vm, res, depth + 1, walk)?;
    }
    Ok(())
}

/// Preloads the injured definition and its attribute/behavior handles with explicit depth and object limits.
pub(crate) fn preload_with_limits(
    vm: &mut Vm,
    class_def: ObjRef,
    max_depth: usize,
    max_objects: usize,
) -> Result<usize, VmError> {
    if vm.parity != ParityMode::Off || !present(vm, class_def)? {
        return Ok(0);
    }
    let Some(injured_def) = object_slot(vm, class_def, "CharacterInjuredDefinition")? else {
        return Ok(0);
    };
    let mut walk = Walk::new(max_depth, max_objects);
    if !check_depth(vm, 0, &mut walk) || !visit_object(vm, injured_def, 0, "injured definition", &mut walk)? {
        return Ok(walk.loaded);
    }
    visit_effect_array(vm, injured_def, "InjuredAttributeModifiers", 1, &mut walk)?;
    for &list in INJURED_BEHAVIOR_LISTS {
        for beh in objects_of(vm, injured_def, list)? {
            visit_behavior(vm, beh, 1, &mut walk)?;
        }
    }
    if walk.loaded > 0 {
        vm.log.push(format!(
            "harness input: set-up preload: {} injured attribute/behavior objects loaded",
            walk.loaded
        ));
    }
    Ok(walk.loaded)
}

/// Off-only set-up preload (module documentation). Answers the number of objects loaded, logged when non-zero.
pub(crate) fn preload_injured_attributes(vm: &mut Vm, class_def: ObjRef) -> Result<usize, VmError> {
    preload_with_limits(vm, class_def, MAX_DEPTH, MAX_OBJECTS)
}

#[cfg(test)]
#[path = "injured_attr_preload_tests.rs"]
mod tests;
