//! Owner: lane SUBOBJECT-INSTANCING (decision 2026-11-19-44). The per-actor copy of a template's components, made
//! when the world spawns an actor. AI-assisted (Claude Code).
//!
//! **Clean room.** Updated from `docs/verification/NATIVE_VM_INTERFACE_INSTANCING_AND_PICKUP_SPAWN_GAPS.md` section 2
//! (decision `2026-12-05-102`) alone; this lane did not read the executable. **Every binary-derived rule is UNVERIFIED
//! in the running game.** Off only: under `ParityMode::Reference` the C++ stand-in shares the template's slots as they
//! are (R3), so the spawn there does not call this.
//!
//! **Two steps.** [`plan_components`] works out what to copy and runs every refusal before anything is made, so a
//! spawn calls it before it makes the actor. [`apply_plan`] then makes the copies (each outered to `actor` or its
//! copied parent sub-object in topological order) and re-points references and CDO delegates; if a copy cannot be made,
//! the copies made so far are freed and the caller frees the actor.
//!
//! **Closed rules (zero `NotRead` stops; gaps section 2):**
//! - **References back to `template` (2.3):** non-delegate references to `template` (or its `Default__` export) stay
//!   pointing to `template`; delegate properties whose target is a class default object (`Default__<Class>`) matching
//!   `actor`'s (or the sub-object root's) class chain are re-pointed to `actor` (or that sub-object).
//! - **Non-component sub-objects (2.4):** instanced if and only if the declaring property carries flag `4194304`
//!   ([`CPF_NEED_CTOR_LINK`], bit 22); plain object properties without bit `4194304` stay shared.
//! - **Nested sub-objects (2.5):** components (and `CPF_NEED_CTOR_LINK` sub-objects) whose outer chain reaches
//!   `template` at any depth are copied in parent-before-child order with `Outer` set to their copied parent; objects
//!   strictly outside `template`'s outer chain with no template stand-in stay shared.
//! - **Inherited parent-CDO components (2.6):** when `template` has no sub-object for a parent-CDO component, the
//!   reference stays shared; when multiple template sub-objects share one parent-CDO archetype, exact object name
//!   disambiguates them (and an unresolved duplicate/missing name is `NotPorted`).
//! - **Host residency / store boundaries (2.1–2.2):** unloaded/failed/short stand-ins and `DefStore` identity/outer
//!   mismatches refuse with `NotPorted`; a non-component export in an inherited component slot is `VmError::Script`.
//!
//! **Lifetime, UNVERIFIED.** A copy refers to its actor (its outer, and often an `Owner` field), and the actor to the
//! copy. `release_unreferenced` does not free such a loop; the port does not model the game's garbage collection.

use ow_core::NotYet;
use ow_object::heap::Origin;
use ow_object::ids::{ClassId, ObjRef, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::{DelegateValue, StructValue, Value};
use ow_vm::api::Vm;
use ow_vm::error::VmError;
use std::rc::Rc;

/// The class whose subclasses are components (public UE3 `Core.Component`), matched by path along a class's own
/// layout chain (no lookup that could fail).
pub const COMPONENT_CLASS: &str = "Core.Component";

/// Property flag `CPF_Native` (bit 12, `4096`): Pass 2 component-instancing skip bit (gaps section 2.2).
pub const CPF_NATIVE: u64 = 1 << 12;

/// Property flag `CPF_Component` (bit 19, `524288`): component property / inner array component bit (gaps section 2.2).
pub const CPF_COMPONENT: u64 = 1 << 19;

/// Property flag `CPF_NeedCtorLink` (bit 22, `4194304`): Pass 1 deep-copy / instanced non-component sub-object gate
/// (gaps section 2.2 and 2.4).
pub const CPF_NEED_CTOR_LINK: u64 = 1 << 22;

/// The gaps record closing all remaining `NotRead` stops in this module.
pub const RECORD_GAPS: &str = "docs/verification/NATIVE_VM_INTERFACE_INSTANCING_AND_PICKUP_SPAWN_GAPS.md";

/// An export by filed package id and export index.
type ExportId = (u32, i32);

/// An outer-chain link as `(optional heap handle, optional package export identity)`.
type OuterLink = (Option<ObjRef>, Option<(u32, i32)>);

/// What a spawn from `template` will copy, worked out before anything is made ([`plan_components`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub template: ObjRef,
    /// The template's components (and `CPF_NeedCtorLink` instanced sub-objects), in parent-before-child order.
    pub originals: Vec<ObjRef>,
    /// Inherited references and the template component that stands for each (module documentation): a parent class
    /// default's component, then the template's own sub-object whose export archetype it is.
    pub inherited: Vec<(ObjRef, ObjRef)>,
}

/// Gives `actor`, just made from `template`'s slots, its own copy of each component `template` owns (module
/// documentation): [`plan_components`], then [`apply_plan`]. Answers the `(template component, copy)` pairs.
pub fn instance_components(
    vm: &mut Vm,
    template: ObjRef,
    actor: ObjRef,
) -> Result<Vec<(ObjRef, ObjRef)>, VmError> {
    let plan = plan_components(vm, template)?;
    apply_plan(vm, &plan, actor)
}

/// Finds the components (and `CPF_NeedCtorLink` sub-objects) `template` owns, through its slots and then each found
/// sub-object's own, at any depth (scalars, arrays, structs, interfaces, delegates).
/// Loads a candidate sub-object the store has not loaded, and resolves an inherited component's stand-in (which can
/// load it). Those lazy loads are writes; the plan makes and changes nothing else, so a spawn runs it before it makes
/// the actor.
pub fn plan_components(vm: &mut Vm, template: ObjRef) -> Result<Plan, VmError> {
    plan_components_tracked(vm, template, &mut false)
}

/// [`plan_components`], setting `loaded` once a lazy load may have run (review r2 of #478): a pass-2 load of a handle
/// that was not loaded, and every stand-in resolution, since `DefStore::resolve_ref` loads the handle it returns and
/// does not say whether it was loaded before (so it counts as a load, conservatively). The caller prefixes the
/// refusals after it.
pub fn plan_components_tracked(vm: &mut Vm, template: ObjRef, loaded: &mut bool) -> Result<Plan, VmError> {
    let identity = template_export(vm, template);
    let archetypes = own_archetypes(vm, identity);
    let mut originals: Vec<ObjRef> = Vec::new();
    let mut pending: Vec<(ObjRef, (u32, i32))> = Vec::new();
    let mut pending_nested: Vec<(ObjRef, Vec<OuterLink>)> = Vec::new();
    let mut inherited: Vec<(ObjRef, ObjRef)> = Vec::new();
    // Pass 1, nothing loaded: every reference the template's own slots hold is judged first (review r3 of #435, item
    // 3), from handles and the packages' export tables alone.
    let mut found: Vec<ObjRef> = Vec::new();
    let mut judge = Judge { template, identity, archetypes: &archetypes };
    judge.slots(vm, template, &mut found, &inherited, &mut pending, &mut pending_nested)?;
    *loaded |= !pending.is_empty() || !pending_nested.is_empty();
    resolve_nested(vm, &mut pending_nested, &mut found)?;
    stand_ins(vm, &judge, &mut pending, &mut found, &mut inherited)?;
    // Pass 2: each discovered sub-object is loaded (it is the template's definition, read as the archetype itself is),
    // checked whole, and its own slots judged the same way, until nothing new turns up.
    let mut next = 0;
    while let Some(&component) = found.get(next) {
        next += 1;
        if vm.defs.is_unloaded(&vm.space, component) {
            *loaded = true;
            let done = vm.defs.ensure_loaded(&mut vm.space, component);
            vm.log.extend(vm.defs.take_log());
            done?;
        }
        if vm.defs.is_failed(&vm.space, component) {
            return Err(not_ported(&format!(
                "a template component whose load failed: {}",
                describe(vm, component)
            )));
        }
        let o = vm.space.heap.get(component)?;
        let want = vm.space.classes.get_layout(o.class).map(|l| l.slot_count());
        if u32::try_from(o.slots.len()).ok() != want {
            return Err(not_ported(&format!(
                "a template component whose properties are not loaded (a stand-in with no slots): {}",
                describe(vm, component)
            )));
        }
        originals.push(component);
        judge = Judge { template, identity, archetypes: &archetypes };
        judge.slots(vm, component, &mut found, &inherited, &mut pending, &mut pending_nested)?;
        *loaded |= !pending.is_empty() || !pending_nested.is_empty();
        resolve_nested(vm, &mut pending_nested, &mut found)?;
        stand_ins(vm, &judge, &mut pending, &mut found, &mut inherited)?;
    }
    Ok(Plan { template, originals, inherited })
}

fn enqueue(found: &mut Vec<ObjRef>, obj: ObjRef) {
    if !found.contains(&obj) {
        found.push(obj);
    }
}

/// Resolves unloaded intermediate outer links of nested template sub-objects so parents precede children in `found`.
fn resolve_nested(
    vm: &mut Vm,
    pending_nested: &mut Vec<(ObjRef, Vec<OuterLink>)>,
    found: &mut Vec<ObjRef>,
) -> Result<(), VmError> {
    for (leaf, chain) in std::mem::take(pending_nested) {
        for (handle, export) in chain.into_iter().rev() {
            let anc = match handle {
                Some(h) => h,
                None => {
                    let Some((pkg, idx)) = export else {
                        return Err(not_ported(&format!(
                            "a nested sub-object whose intermediate outer has no handle or export: {}",
                            describe(vm, leaf)
                        )));
                    };
                    let filed = vm.defs.code().filed_id(pkg);
                    let resolved = vm.defs.resolve_ref(&mut vm.space, filed, idx);
                    vm.log.extend(vm.defs.take_log());
                    let Some(h) = resolved? else {
                        return Err(not_ported(&format!(
                            "a nested sub-object whose intermediate outer could not be resolved: {}",
                            describe(vm, leaf)
                        )));
                    };
                    let canonical = export_of(vm, h).map(|(p, i)| (vm.defs.code().filed_id(p), i));
                    if canonical != Some((filed, idx)) {
                        return Err(not_ported(&format!(
                            "a nested sub-object whose intermediate outer resolves to another export (another file \
                             holds that path): {}",
                            describe(vm, h)
                        )));
                    }
                    h
                }
            };
            enqueue(found, anc);
        }
        enqueue(found, leaf);
    }
    Ok(())
}

/// The template's own sub-objects that have an export archetype (module documentation, "An inherited component"):
/// `(the archetype's export, the sub-object's export, the sub-object's name)`, both exports by filed package id and
/// export index. Reads the export tables only.
fn own_archetypes(vm: &mut Vm, identity: Option<ExportId>) -> Vec<(ExportId, ExportId, String)> {
    let Some((package, index)) = identity else {
        return Vec::new();
    };
    let children: Vec<(i32, i32, String)> = {
        let pkg = vm.defs.packages().get(package);
        (1..=pkg.exports.len())
            .filter_map(|i| {
                let i = i32::try_from(i).ok()?;
                let e = pkg.object(i).ok()?;
                (e.outer == index && e.archetype != 0).then(|| (i, e.archetype, e.name.clone()))
            })
            .collect()
    };
    let (code, store) = vm.defs.code_mut();
    let filed = code.filed_id(package);
    children
        .into_iter()
        .filter_map(|(child, archetype, name)| Some((code.resolve_ref(store, package, archetype)?, (filed, child), name)))
        .collect()
}

/// Resolves each pending inherited reference to the template's own sub-object (module documentation): loads it, checks
/// that the template owns it, adds it to the template components when it is new, and records the pair.
/// - `DefStore` identity/outer mismatches refuse with `NotPorted` (gaps section 2.1).
/// - A non-component export in a component slot is invalid schema data (`VmError::Script`, gaps section 2.2).
fn stand_ins(
    vm: &mut Vm,
    judge: &Judge<'_>,
    pending: &mut Vec<(ObjRef, (u32, i32))>,
    found: &mut Vec<ObjRef>,
    inherited: &mut Vec<(ObjRef, ObjRef)>,
) -> Result<(), VmError> {
    for (reference, (package, index)) in std::mem::take(pending) {
        let resolved = vm.defs.resolve_ref(&mut vm.space, package, index);
        vm.log.extend(vm.defs.take_log());
        let own = resolved?;
        // The path the reference resolves by can be held by another file: the object the store returns must be the
        // selected child itself, by canonical export identity (review r1 of #478, item 2; decision 2026-11-19-91).
        let canonical = |o: ObjRef| export_of(vm, o).map(|(p, i)| (vm.defs.code().filed_id(p), i));
        if let Some(o) = own
            && canonical(o) != Some((package, index))
        {
            return Err(not_ported_inherited(&format!(
                "an inherited component whose stand-in resolves to another export than the template's own \
                 sub-object (another file holds that path): {}",
                describe(vm, o)
            )));
        }
        let owned = own.is_some_and(|o| ancestors(vm, o).first().is_some_and(|a| judge.is_template(a)));
        let Some(own) = own.filter(|_| owned) else {
            return Err(not_ported_inherited(&format!(
                "an inherited component whose stand-in, the template's own sub-object of that archetype, is not the \
                 template's (another file holds it, or it has another outer): {}",
                describe(vm, reference)
            )));
        };
        if !is_component(vm, vm.space.heap.get(own)?.class) {
            return Err(VmError::Script {
                function: "Spawn".to_string(),
                message: format!(
                    "Spawn: an inherited component whose stand-in is not a component: {}",
                    describe(vm, own)
                ),
            });
        }
        enqueue(found, own);
        if !inherited.iter().any(|p| p.0 == reference) {
            inherited.push((reference, own));
        }
    }
    Ok(())
}

/// What the plan judges against: the template, its export identity and its own sub-objects' export archetypes.
struct Judge<'a> {
    template: ObjRef,
    identity: Option<(u32, i32)>,
    archetypes: &'a [(ExportId, ExportId, String)],
}

impl Judge<'_> {
    /// Whether an outer link (handle, export identity) is the template.
    fn is_template(&self, a: &OuterLink) -> bool {
        a.0 == Some(self.template) || (self.identity.is_some() && a.1 == self.identity)
    }

    /// Judges every object `holder`'s slots refer to (module documentation), at any depth:
    /// - references back to `template` stay unchanged (CDO delegates are re-pointed in `apply_plan`, gaps 2.3);
    /// - direct or nested `Core.Component` sub-objects (and `CPF_NEED_CTOR_LINK` non-component sub-objects) of
    ///   `template` are scheduled in parent-before-child order (gaps 2.4–2.5);
    /// - inherited parent-CDO components resolve via archetype + exact name disambiguation, or stay shared when
    ///   `template` has no stand-in (gaps 2.6).
    /// Loads nothing.
    fn slots(
        &self,
        vm: &Vm,
        holder: ObjRef,
        found: &mut Vec<ObjRef>,
        inherited: &[(ObjRef, ObjRef)],
        pending: &mut Vec<(ObjRef, (u32, i32))>,
        pending_nested: &mut Vec<(ObjRef, Vec<OuterLink>)>,
    ) -> Result<(), VmError> {
        let (template, identity) = (self.template, self.identity);
        let mut refs = Vec::new();
        collect_holder_refs(vm, holder, &mut refs)?;
        let is_template = |a: &OuterLink| self.is_template(a);
        for (r, ctor_link) in refs {
            // Gaps 2.3: non-delegate references back to `template` stay pointing to `template`; CDO delegates are
            // re-pointed to `NewActor` in `apply_plan`.
            if r == template || (identity.is_some() && export_of(vm, r) == identity) {
                continue;
            }
            if found.contains(&r)
                || inherited.iter().any(|(ref_o, _)| *ref_o == r)
                || pending.iter().any(|(ref_o, _)| *ref_o == r)
                || pending_nested.iter().any(|(leaf, _)| *leaf == r)
            {
                continue;
            }
            let component = is_component(vm, vm.space.heap.get(r)?.class);
            let chain = ancestors(vm, r);
            let Some(first) = chain.first() else {
                continue;
            };
            if is_template(first) {
                // Gaps 2.4: direct sub-object of template — instanced iff component or CPF_NeedCtorLink.
                if component || ctor_link {
                    enqueue(found, r);
                }
            } else if let Some(pos) = chain[1..].iter().position(is_template) {
                // Gaps 2.5: nested sub-object inside template's component graph (depth >= 2).
                if !component && !ctor_link {
                    continue;
                }
                let tmpl_idx = pos + 1;
                if chain[..tmpl_idx].iter().all(|a| a.0.is_some()) {
                    for anc in chain[..tmpl_idx].iter().rev() {
                        if let Some(h) = anc.0 {
                            enqueue(found, h);
                        }
                    }
                    enqueue(found, r);
                } else {
                    pending_nested.push((r, chain[..tmpl_idx].to_vec()));
                }
            } else if chain.len() > 1 && !is_default(vm, first) && chain[1..].iter().any(|a| is_default(vm, a)) {
                // Gaps 2.5 & 2.6: strictly outside template's outer chain with no template stand-in -> stays shared.
                continue;
            } else if component && let Some(owner) = default_outer(vm, r) {
                // Gaps 2.6: parent-CDO component -> match template's own sub-object by archetype, disambiguating
                // duplicates by exact object name; if template has no sub-object for it, leave shared.
                let key = export_of(vm, r).map(|(p, i)| (vm.defs.code().filed_id(p), i));
                let matches: Vec<&(ExportId, ExportId, String)> =
                    self.archetypes.iter().filter(|(a, _, _)| key == Some(*a)).collect();
                match matches.as_slice() {
                    [] => continue,
                    [(_, own, _)] => pending.push((r, *own)),
                    many => {
                        let ref_name = vm.space.names.text(vm.space.heap.get(r)?.name);
                        let named: Vec<ExportId> = many
                            .iter()
                            .filter(|(_, _, sub_name)| sub_name.eq_ignore_ascii_case(&ref_name))
                            .map(|(_, own, _)| *own)
                            .collect();
                        if named.len() == 1 {
                            pending.push((r, named[0]));
                        } else {
                            return Err(not_ported_inherited(&format!(
                                "a component of another class default object with more than one sub-object of the \
                                 template made from it: {} of {owner}",
                                describe(vm, r)
                            )));
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

/// `o`'s outers, innermost first, each as its handle (when the heap has it) and its export identity (when it has one):
/// the heap's outer links, then, past an object the store has not given an outer yet, its export's outers in its
/// package's export table. Bounded at 256 links.
fn ancestors(vm: &Vm, o: ObjRef) -> Vec<(Option<ObjRef>, Option<(u32, i32)>)> {
    let mut chain = Vec::new();
    let mut cursor = o;
    while chain.len() < 256 {
        let Ok(obj) = vm.space.heap.get(cursor) else {
            return chain;
        };
        match obj.outer {
            Some(outer) => {
                chain.push((Some(outer), export_of(vm, outer)));
                cursor = outer;
            }
            None => break,
        }
    }
    let Some((package, mut index)) = export_of(vm, cursor) else {
        return chain;
    };
    let pkg = vm.defs.packages().get(package);
    while chain.len() < 256 {
        let Ok(entry) = pkg.object(index) else {
            break;
        };
        if entry.outer <= 0 {
            break;
        }
        index = entry.outer;
        chain.push((None, Some((package, index))));
    }
    chain
}

/// Makes the copies of `plan` for `actor` (each outered to `actor` or its copied parent sub-object) and re-points the
/// actor's and the copies' references, including CDO delegates (gaps section 2.3).
/// A copy that cannot be made frees the copies made so far and fails; the caller frees the actor.
pub fn apply_plan(vm: &mut Vm, plan: &Plan, actor: ObjRef) -> Result<Vec<(ObjRef, ObjRef)>, VmError> {
    let mut pairs: Vec<(ObjRef, ObjRef)> = Vec::with_capacity(plan.originals.len());
    for &original in &plan.originals {
        let parent_outer = {
            let orig_outer = vm.space.heap.get(original)?.outer;
            let by_handle = orig_outer.and_then(|o| pairs.iter().find(|p| p.0 == o).map(|p| p.1));
            by_handle
                .or_else(|| {
                    let first_exp = ancestors(vm, original).first().and_then(|a| a.1);
                    first_exp.and_then(|exp| pairs.iter().find(|p| export_of(vm, p.0) == Some(exp)).map(|p| p.1))
                })
                .unwrap_or(actor)
        };
        let (c, name, slots) = {
            let o = vm.space.heap.get(original)?;
            (o.class, vm.space.names.text(o.name).to_string(), o.slots.clone())
        };
        let made = vm.space.alloc(c, &name, Some(parent_outer), Origin::Runtime).map_err(VmError::from).and_then(|copy| {
            vm.space.heap.get_mut(copy)?.slots = slots;
            Ok(copy)
        });
        match made {
            Ok(copy) => pairs.push((original, copy)),
            Err(e) => {
                let copies: Vec<ObjRef> = pairs.iter().map(|p| p.1).collect();
                let _ = vm.space.free_many(&copies);
                return Err(e);
            }
        }
    }
    // An inherited reference is re-pointed to its stand-in's copy (decision 2026-11-19-91).
    let mut swaps = pairs.clone();
    for &(reference, own) in &plan.inherited {
        if let Some(&(_, copy)) = pairs.iter().find(|p| p.0 == own) {
            swaps.push((reference, copy));
        }
    }
    // Stage every repointed slot vector before mutating any object so a failure (e.g. a stale delegate on a later
    // copy) leaves `actor` untouched before freeing the copies (review r1 of #528, item 2).
    let staged = (|| -> Result<Vec<(ObjRef, Vec<Value>)>, VmError> {
        let actor_class = vm.space.heap.get(actor)?.class;
        let mut updates = Vec::new();
        for o in std::iter::once(actor).chain(pairs.iter().map(|p| p.1)) {
            let o_class = vm.space.heap.get(o)?.class;
            let mut needs_any = false;
            for v in &vm.space.heap.get(o)?.slots {
                if needs_repoint(vm, v, &swaps, actor_class, o_class)? {
                    needs_any = true;
                    break;
                }
            }
            if !needs_any {
                continue;
            }
            let slot_count = vm.space.heap.get(o)?.slots.len();
            let mut slots = Vec::with_capacity(slot_count);
            for v in &vm.space.heap.get(o)?.slots {
                slots.push(repoint(vm, v, &swaps, actor, actor_class, o, o_class)?);
            }
            updates.push((o, slots));
        }
        Ok(updates)
    })();
    let updates = match staged {
        Ok(u) => u,
        Err(e) => {
            let copies: Vec<ObjRef> = pairs.iter().map(|p| p.1).collect();
            let _ = vm.space.free_many(&copies);
            return Err(e);
        }
    };
    for (o, slots) in updates {
        vm.space.heap.get_mut(o)?.slots = slots;
        vm.space.heap.note_write();
    }
    if vm.parity != ow_core::ParityMode::Reference {
        for &(original, copy) in &pairs {
            vm.defs.inherit_skipped_taints(&vm.space, copy, original);
        }
    }
    Ok(pairs)
}

fn not_ported(what: &str) -> VmError {
    NotYet::not_ported(format!("Spawn: {what}"), RECORD_GAPS).into()
}

fn not_ported_inherited(what: &str) -> VmError {
    NotYet::not_ported(format!("Spawn: {what}"), RECORD_GAPS).into()
}

/// Whether `class` is `Core.Component` or a subclass, by the paths of its own layout chain.
fn is_component(vm: &Vm, class: ClassId) -> bool {
    let mut cursor = Some(class);
    let mut steps = 0;
    while let Some(c) = cursor {
        let Some(layout) = vm.space.classes.get_layout(c) else {
            return false;
        };
        if layout.path().as_str().eq_ignore_ascii_case(COMPONENT_CLASS) {
            return true;
        }
        steps += 1;
        if steps > 256 {
            return false;
        }
        cursor = layout.super_class();
    }
    false
}

/// The template's canonical export identity: the export it was loaded from, or, for a class default object, the
/// `Default__<Class>` export of its class's own package (its sub-objects' outers point at that export's handle,
/// another heap object than the class default). Compared by package and export index, never by name.
fn template_export(vm: &Vm, template: ObjRef) -> Option<(u32, i32)> {
    if let Some(id) = export_of(vm, template) {
        return Some(id);
    }
    let Origin::Default { class } = vm.space.heap.get(template).ok()?.origin else {
        return None;
    };
    let code = vm.defs.code();
    let info = code.class(code.key_of(class)?);
    let package = vm.defs.packages().get(info.package);
    let wanted = format!("Default__{}", info.name);
    // The export the class-default decoder applies (review r3 of #435, item 4): the same selection, shared.
    let at = ow_object::cdo::default_export_in(&package.exports, info.export, &wanted)?;
    Some((info.package, at))
}

/// The package export an object stands for (its origin), when it has one.
fn export_of(vm: &Vm, o: ObjRef) -> Option<(u32, i32)> {
    match vm.space.heap.get(o).ok()?.origin {
        Origin::Export { package, index } | Origin::Resource { package, index } if index > 0 => Some((package, index)),
        _ => None,
    }
}

/// `o`'s name and class, for a refusal's text.
fn describe(vm: &Vm, o: ObjRef) -> String {
    match vm.space.heap.get(o) {
        Ok(x) => format!("{} ({})", vm.space.names.text(x.name), ow_attr::eval::class_path(&vm.space, o)),
        Err(_) => format!("{o:?}"),
    }
}

/// The name of `o`'s outer when that outer is a class default object (`Default__...`), by the outer's own name.
fn default_outer(vm: &Vm, o: ObjRef) -> Option<String> {
    let obj = vm.space.heap.get(o).ok()?;
    let name = match obj.outer {
        Some(outer) => vm.space.names.text(vm.space.heap.get(outer).ok()?.name).to_string(),
        None => export_of(vm, o).and_then(|(p, i)| {
            let pkg = vm.defs.packages().get(p);
            let outer = pkg.object(i).ok()?.outer;
            (outer > 0).then(|| pkg.object(outer).ok().map(|e| e.name.clone())).flatten()
        })?,
    };
    name.starts_with("Default__").then_some(name)
}

/// Whether outer link `a` is a class default object (`Default__<Class>`), by its handle's name or its export's.
fn is_default(vm: &Vm, a: &(Option<ObjRef>, Option<(u32, i32)>)) -> bool {
    let name = match a {
        (Some(h), _) => vm.space.heap.get(*h).ok().map(|o| vm.space.names.text(o.name).to_string()),
        (None, Some((p, i))) => vm.defs.packages().get(*p).object(*i).ok().map(|e| e.name.clone()),
        (None, None) => None,
    };
    name.is_some_and(|n| n.starts_with("Default__"))
}

/// Whether `obj` is a class default object (`Origin::Default` or `Default__<Class>`).
fn is_cdo_obj(vm: &Vm, obj: &ow_object::heap::Object) -> bool {
    matches!(obj.origin, Origin::Default { .. }) || vm.space.names.text(obj.name).starts_with("Default__")
}

fn check_not_skipped(
    vm: &Vm,
    holder: ObjRef,
    prop: ow_object::ids::PropId,
    name: ow_object::ids::NameId,
) -> Result<(), VmError> {
    if vm.defs.is_skipped_or_inherited(&vm.space, holder, prop) {
        let label = vm.space.names.text(name);
        return Err(NotYet::not_read(
            format!("Spawn: property {label} on {} was skipped during decode", describe(vm, holder)),
            RECORD_GAPS,
        )
        .into());
    }
    Ok(())
}

/// Whether an object property declared with `class` can hold a `Core.Component` instance:
/// - `class` is `Core.Component` or a subclass of `Core.Component`, OR
/// - `Core.Component` is a subclass of `class` (e.g. `Core.Object`), OR
/// - when `Core.Component` is absent from a synthetic class table, `class` is a root object class
///   (`super_class().is_none()`) or has no layout yet (conservative).
fn class_can_hold_component(vm: &Vm, class: ClassId) -> bool {
    if is_component(vm, class) {
        return true;
    }
    let Some(layout) = vm.space.classes.get_layout(class) else {
        return true;
    };
    match vm.space.classes.by_path(COMPONENT_CLASS) {
        Some(comp_cls) => vm.space.classes.is_child_of(comp_cls, class),
        None => layout.super_class().is_none(),
    }
}

/// Whether a property declaration can hold a sub-object, component, interface, or CDO-delegate reference that
/// instancing (`plan_components` / `apply_plan`) inspects (gaps section 2.2–2.4). Non-reference structs (such as
/// bounds/index records), scalar arrays, plain non-component object properties without `CPF_NEED_CTOR_LINK`, and
/// `CPF_NATIVE` (4096) Pass 2 properties are copied verbatim and keep any skipped-decode taint via
/// `DefStore::inherit_skipped_taints` instead of blocking `Spawn`.
fn may_hold_instancing_ref(vm: &Vm, decl: &PropertyDecl) -> bool {
    let mut visited = Vec::new();
    kind_may_hold_instancing_ref(vm, &decl.kind, decl.flags, decl.inner_flags, &mut visited)
}

fn kind_may_hold_instancing_ref(
    vm: &Vm,
    kind: &PropKind,
    flags: u64,
    inner_flags: u64,
    visited: &mut Vec<StructId>,
) -> bool {
    let ctor_link = (flags & CPF_NEED_CTOR_LINK) != 0;
    let native_only = (flags & CPF_NATIVE) != 0;
    match kind {
        PropKind::Object { class } => {
            if ctor_link {
                return true;
            }
            if native_only {
                return false;
            }
            (flags & CPF_COMPONENT) != 0 || class_can_hold_component(vm, *class)
        }
        PropKind::Interface { .. } => !native_only,
        PropKind::Delegate => true,
        PropKind::Array(inner) => {
            let effective_inner = inner_flags | (flags & CPF_NATIVE);
            kind_may_hold_instancing_ref(vm, inner, effective_inner, 0, visited)
        }
        PropKind::Struct(sid) => {
            if visited.len() >= 64 {
                return true;
            }
            let Some(layout) = vm.space.classes.struct_layout(*sid) else {
                return true;
            };
            if visited.contains(sid) {
                return false;
            }
            visited.push(*sid);
            let mut any = false;
            for (_, field) in layout.fields() {
                // Propagate outer `CPF_NATIVE` (Pass 2 skips native structs, gaps 2.2), but keep each field's own
                // `CPF_NEED_CTOR_LINK` so a container struct's array ctor-link does not taint plain object fields.
                let field_flags = field.flags | (flags & CPF_NATIVE);
                if kind_may_hold_instancing_ref(vm, &field.kind, field_flags, field.inner_flags, visited) {
                    any = true;
                    break;
                }
            }
            visited.pop();
            any
        }
        _ => false,
    }
}

/// Collects every object reference held by `holder`'s slots along with whether its declaring property has
/// [`CPF_NEED_CTOR_LINK`] set (gaps section 2.4).
fn collect_holder_refs(vm: &Vm, holder: ObjRef, out: &mut Vec<(ObjRef, bool)>) -> Result<(), VmError> {
    let obj = vm.space.heap.get(holder)?;
    let class = obj.class;
    let props = vm.space.classes.props(class).map_err(|e| VmError::Script {
        function: "Spawn".to_string(),
        message: format!("Spawn: class layout missing for {}: {e}", describe(vm, holder)),
    })?;
    let mut covered = vec![false; obj.slots.len()];
    for (prop_id, decl) in props {
        if may_hold_instancing_ref(vm, decl) {
            check_not_skipped(vm, holder, prop_id, decl.name)?;
        }
        let start = prop_id.slot as usize;
        let dim = usize::try_from(decl.array_dim).unwrap_or(0);
        let ctor_link = (decl.flags & CPF_NEED_CTOR_LINK) != 0;
        let inner_ctor_link = (decl.inner_flags & CPF_NEED_CTOR_LINK) != 0;
        for idx in start..start.saturating_add(dim) {
            if let Some(v) = obj.slots.get(idx) {
                covered[idx] = true;
                collect_value_refs(vm, v, &decl.kind, ctor_link, inner_ctor_link, out);
            }
        }
    }
    for (idx, v) in obj.slots.iter().enumerate() {
        if !covered[idx] {
            collect_untyped_refs(v, false, out);
        }
    }
    Ok(())
}

fn collect_value_refs(
    vm: &Vm,
    v: &Value,
    kind: &PropKind,
    ctor_link: bool,
    inner_ctor_link: bool,
    out: &mut Vec<(ObjRef, bool)>,
) {
    match v {
        Value::Object(Some(r)) | Value::Interface(Some(r)) => out.push((*r, ctor_link)),
        Value::Delegate(Some(DelegateValue { object: Some(r), .. })) => out.push((*r, false)),
        Value::Array(items) => {
            // An ArrayProperty always carries CPF_NEED_CTOR_LINK for the array itself; only its inner ObjectProperty's
            // flags (`inner_ctor_link`) determine whether non-component object elements are instanced (gaps 2.4).
            if let PropKind::Array(inner) = kind {
                for i in items.iter() {
                    collect_value_refs(vm, i, inner, inner_ctor_link, false, out);
                }
            } else {
                for i in items.iter() {
                    collect_untyped_refs(i, inner_ctor_link, out);
                }
            }
        }
        Value::Struct(s) => {
            if let Some(layout) = vm.space.classes.struct_layout(s.ty) {
                let mut covered = vec![false; s.fields.len()];
                for (slot, field_decl) in layout.fields() {
                    let start = slot as usize;
                    let dim = usize::try_from(field_decl.array_dim).unwrap_or(0);
                    let field_ctor = (field_decl.flags & CPF_NEED_CTOR_LINK) != 0;
                    let field_inner_ctor = (field_decl.inner_flags & CPF_NEED_CTOR_LINK) != 0;
                    for idx in start..start.saturating_add(dim) {
                        if let Some(fv) = s.fields.get(idx) {
                            covered[idx] = true;
                            collect_value_refs(vm, fv, &field_decl.kind, field_ctor, field_inner_ctor, out);
                        }
                    }
                }
                for (idx, fv) in s.fields.iter().enumerate() {
                    if !covered[idx] {
                        collect_untyped_refs(fv, false, out);
                    }
                }
            } else {
                for fv in &s.fields {
                    collect_untyped_refs(fv, false, out);
                }
            }
        }
        _ => {}
    }
}

fn collect_untyped_refs(v: &Value, ctor_link: bool, out: &mut Vec<(ObjRef, bool)>) {
    match v {
        Value::Object(Some(r)) | Value::Interface(Some(r)) => out.push((*r, ctor_link)),
        Value::Delegate(Some(DelegateValue { object: Some(r), .. })) => out.push((*r, false)),
        Value::Array(items) => items.iter().for_each(|i| collect_untyped_refs(i, ctor_link, out)),
        Value::Struct(s) => s.fields.iter().for_each(|f| collect_untyped_refs(f, false, out)),
        _ => {}
    }
}

fn repoint_delegate_target(
    vm: &Vm,
    target: Option<ObjRef>,
    pairs: &[(ObjRef, ObjRef)],
    actor: ObjRef,
    actor_class: ClassId,
    holder: ObjRef,
    holder_class: ClassId,
) -> Result<Option<ObjRef>, VmError> {
    let Some(t) = target else {
        return Ok(None);
    };
    let obj = vm.space.heap.get(t)?;
    if is_cdo_obj(vm, obj) {
        if vm.space.classes.is_child_of(actor_class, obj.class) {
            return Ok(Some(actor));
        }
        if vm.space.classes.is_child_of(holder_class, obj.class) {
            return Ok(Some(holder));
        }
    }
    if let Some(&(_, copy)) = pairs.iter().find(|p| p.0 == t) {
        return Ok(Some(copy));
    }
    Ok(Some(t))
}

/// `v` with every reference to a copied sub-object replaced by its copy, and every CDO delegate re-pointed to `actor`
/// (or `holder` if matching the sub-object root's class chain; gaps section 2.3).
fn repoint(
    vm: &Vm,
    v: &Value,
    pairs: &[(ObjRef, ObjRef)],
    actor: ObjRef,
    actor_class: ClassId,
    holder: ObjRef,
    holder_class: ClassId,
) -> Result<Value, VmError> {
    let swap = |r: &Option<ObjRef>| match r {
        Some(x) => Some(pairs.iter().find(|p| p.0 == *x).map_or(*x, |p| p.1)),
        None => None,
    };
    match v {
        Value::Object(r) => Ok(Value::Object(swap(r))),
        Value::Interface(r) => Ok(Value::Interface(swap(r))),
        Value::Delegate(Some(d)) => Ok(Value::Delegate(Some(DelegateValue {
            object: repoint_delegate_target(vm, d.object, pairs, actor, actor_class, holder, holder_class)?,
            function: d.function,
        }))),
        Value::Array(items) => {
            let mut any = false;
            for i in items.iter() {
                if needs_repoint(vm, i, pairs, actor_class, holder_class)? {
                    any = true;
                    break;
                }
            }
            if !any {
                return Ok(v.clone());
            }
            let mut out = Vec::with_capacity(items.len());
            for i in items.iter() {
                out.push(repoint(vm, i, pairs, actor, actor_class, holder, holder_class)?);
            }
            Ok(Value::Array(Rc::new(out)))
        }
        Value::Struct(s) => {
            let mut any = false;
            for f in s.fields.iter() {
                if needs_repoint(vm, f, pairs, actor_class, holder_class)? {
                    any = true;
                    break;
                }
            }
            if !any {
                return Ok(v.clone());
            }
            let mut fields = Vec::with_capacity(s.fields.len());
            for f in s.fields.iter() {
                fields.push(repoint(vm, f, pairs, actor, actor_class, holder, holder_class)?);
            }
            Ok(Value::Struct(Rc::new(StructValue { ty: s.ty, fields })))
        }
        other => Ok(other.clone()),
    }
}

/// Whether `v` holds, at any depth, a reference to a copied sub-object or a CDO delegate matching `actor`/`holder`.
fn needs_repoint(
    vm: &Vm,
    v: &Value,
    pairs: &[(ObjRef, ObjRef)],
    actor_class: ClassId,
    holder_class: ClassId,
) -> Result<bool, VmError> {
    match v {
        Value::Object(Some(r)) | Value::Interface(Some(r)) => Ok(pairs.iter().any(|p| p.0 == *r)),
        Value::Delegate(Some(DelegateValue { object: Some(r), .. })) => {
            if pairs.iter().any(|p| p.0 == *r) {
                return Ok(true);
            }
            let obj = vm.space.heap.get(*r)?;
            Ok(is_cdo_obj(vm, obj)
                && (vm.space.classes.is_child_of(actor_class, obj.class)
                    || vm.space.classes.is_child_of(holder_class, obj.class)))
        }
        Value::Array(items) => {
            for i in items.iter() {
                if needs_repoint(vm, i, pairs, actor_class, holder_class)? {
                    return Ok(true);
                }
            }
            Ok(false)
        }
        Value::Struct(s) => {
            for f in s.fields.iter() {
                if needs_repoint(vm, f, pairs, actor_class, holder_class)? {
                    return Ok(true);
                }
            }
            Ok(false)
        }
        _ => Ok(false),
    }
}

#[cfg(test)]
#[path = "instancing_tests.rs"]
mod tests;
