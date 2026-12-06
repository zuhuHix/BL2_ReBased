//! Owner: lane IMPL-ADD-ATTRIBUTE-MODIFIER, extended by lane IMPL-ATTR-EFFECTS-AND-ADD-NATIVE-GAPS (decision
//! `2026-12-05-98`, `docs/verification/NATIVE_ATTR_EFFECTS_AND_ADD_NATIVE_GAPS.md` §2–§3). The shared rule of the
//! script native `AttributeDefinitionBase.AddAttributeModifier` in `ParityMode::Off`, coded from
//! NATIVE_ADD_ATTRIBUTE_MODIFIER.md section 3 at 82e8d02e and NATIVE_ATTR_EFFECTS_AND_ADD_NATIVE_GAPS.md alone (clean
//! room). AI-assisted (Claude Code; Antigravity). **UNVERIFIED** in the running game.
//!
//! [`AttributeSystem::add_modifier_native`] holds steps 3 to 9 of the note's preflight and the write. The script
//! native's wrapper (`ow_inventory::equip::natives`) does steps 1 and 2 first (the receiver, the None cases and the
//! argument shapes), and both the equip pack and the action-skill pack bind that one wrapper.
//!
//! **Steps, in order** (write-free, load-free, RNG-free up to step 9; the first failure is the answer):
//! 3. **A1:** the definition is an unloaded/failed/short-slot handle: `NotYet { NotPorted }` (binary audit confirms
//!    zero lazy loads; host residency boundary);
//! 4. **A0:** the context (or modifier) is an unloaded/failed/short-slot handle: `NotYet { NotPorted }`;
//! 5. the chain: `ValueResolverChain` declared, in the class layout, as a scalar (`array_dim == 1`) array of object
//!    references (the declared element type, so an empty array of another type is malformed too), else
//!    [`AddError::Malformed`]. An empty chain, or a None first entry, answers false. Only the entries before the first
//!    None entry are checked;
//! 6. **A2, every checked entry first:** an unloaded/failed/short-slot value resolver handle: `NotYet { NotPorted }`;
//! 7. **A3, every checked entry after that:** classified by the exhaustive 35-class write table
//!    ([`crate::effects::check_write_resolver`]): the 29 non-addable cooked concrete classes (28 read-only + `Badass`)
//!    and abstract base answer `NotWritable` (`false` in step 9); unwired addable classes (`AmmoResourceUpgrade`,
//!    `Currency`, `ShopTimerRate`) and any unknown unregistered class refuse `NotYet { NotPorted }`;
//! 8. **the storage probes, every checked entry last:** each resolver's read-only `probe_storage` for an add, inside a
//!    load-free scope ([`crate::eval::load_free`]): a handle it would load (a missing noun entry's default) refuses
//!    `NotYet { NotPorted }` instead. The probes' own refusals (the replication table's among them) pass unchanged;
//! 9. the write: [`crate::effects::add_modifier`], answering `succeeded()`.
//!
//! **Once the write starts, any `NotYet` is terminal** (NATIVE_RESOLVE_CONTEXT.md's rule, word for word): it goes
//! through `NotYet::after_partial_writes` and nothing is put back; any other error is returned unchanged.

use ow_core::{NotYet, ParityMode};
use ow_object::heap::Origin;
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::layout::PropKind;
use ow_object::value::Value;

use crate::api::{AttrError, EvalCx, ProbeOp};
use crate::effects::WriteOp;
use crate::registry::AttributeSystem;

/// The unit every text names.
pub const UNIT: &str = "AttributeDefinitionBase.AddAttributeModifier";

/// The note this module implements.
pub const RECORD: &str = "NATIVE_ADD_ATTRIBUTE_MODIFIER.md";

/// The chain the add walks.
pub const CHAIN: &str = "ValueResolverChain";

/// The tail of A0's, A1's and A2's texts.
pub const UNLOADED: &str = "is an unloaded handle (a load is a write)";

/// Why the shared rule did not answer.
#[derive(Debug)]
pub enum AddError {
    /// The definition's chain is not an array of object references (the wrapper's `VmError::Script`).
    Malformed(String),
    /// A0 to A3, a probe's refusal, or anything the write returned (a `NotYet` from the write already terminal).
    Attr(AttrError),
}

impl From<AttrError> for AddError {
    fn from(e: AttrError) -> Self {
        AddError::Attr(e)
    }
}

/// The `<path>` A0's to A2's texts name (review r1 of #616): an unloaded handle's path from the store's own record (it
/// has no outer yet), otherwise the object's full path by its outers.
fn name_of(parts: &crate::api::WorldParts<'_>, o: ObjRef) -> String {
    parts.defs.as_deref().and_then(|d| d.handle_path(o)).unwrap_or_else(|| crate::eval::object_path(parts.space, o))
}

fn unloaded(what: &str, name: String) -> AddError {
    AttrError::from(NotYet::not_ported(format!("{UNIT}: the {what} {name} {UNLOADED}"), RECORD)).into()
}

impl AttributeSystem {
    /// `AttributeDefinitionBase.AddAttributeModifier(Context, Modifier, bSuppressNotify)` on `attr`, after the wrapper's
    /// steps 1 and 2 (module documentation). The answer is the add's success.
    pub fn add_modifier_native(
        &self,
        attr: ObjRef,
        context: ObjRef,
        modifier: ObjRef,
        suppress_notify: bool,
        cx: &mut EvalCx<'_>,
    ) -> Result<bool, AddError> {
        {
            let reference = crate::eval::parity(cx) == ParityMode::Reference;
            let parts = cx.world.parts();
            let space = &*parts.space;
            let is_non_resident = |o: ObjRef| -> Result<bool, AddError> {
                let obj = space.heap.get(o).map_err(AttrError::from)?;
                let unloaded = parts
                    .defs
                    .as_deref()
                    .is_some_and(|d| d.is_unloaded(space, o) || d.is_failed(space, o));
                let slotless_resource = matches!(obj.origin, Origin::Resource { .. })
                    && obj.slots.is_empty()
                    && space
                        .classes
                        .get_layout(obj.class)
                        .is_some_and(|l| l.slot_count() > 0);
                Ok(unloaded || slotless_resource)
            };
            // 3. A1, 4. A0 (plus modifier residency).
            if is_non_resident(attr)? {
                return Err(unloaded("definition", name_of(&parts, attr)));
            }
            if is_non_resident(context)? {
                return Err(unloaded("context", name_of(&parts, context)));
            }
            if is_non_resident(modifier)? {
                return Err(unloaded("modifier", name_of(&parts, modifier)));
            }
            // 5. The chain: the entries before the first None.
            let malformed = || AddError::Malformed(format!("{UNIT}: {CHAIN} is not declared as an array of object references"));
            let class = space.heap.get(attr).map_err(AttrError::from)?.class;
            if !reference && !space.classes.get_layout(class).is_some_and(|l| l.is_defined()) {
                return Err(AttrError::from(NotYet::not_read(
                    format!("{UNIT}: {} has an undefined class layout", crate::eval::class_path(space, attr)),
                    RECORD,
                ))
                .into());
            }
            let Some(prop) = space.prop(class, CHAIN) else {
                return Err(malformed());
            };
            // The declared scalar element type, not the values (review r1 of #616): an empty array of ints or a
            // static array of arrays is malformed.
            let valid_chain = space.classes.decl(prop).is_some_and(|d| {
                d.array_dim == 1 && matches!(&d.kind, PropKind::Array(inner) if matches!(**inner, PropKind::Object { .. }))
            });
            if !valid_chain {
                return Err(malformed());
            }
            if !reference
                && parts
                    .defs
                    .as_deref()
                    .is_some_and(|d| d.is_skipped_or_inherited(space, attr, prop))
            {
                return Err(AttrError::from(NotYet::not_read(
                    format!(
                        "{UNIT}: {}.{CHAIN} was skipped during decode",
                        crate::eval::class_path(space, attr)
                    ),
                    RECORD,
                ))
                .into());
            }
            let chain = space.read(attr, PropAddr::scalar(prop)).map_err(AttrError::from)?;
            let Some(items) = chain.elements() else {
                return Err(malformed());
            };
            let mut entries = Vec::with_capacity(items.len());
            for item in items {
                match item {
                    Value::Object(Some(o)) => entries.push(*o),
                    Value::Object(None) => break,
                    _ => return Err(malformed()),
                }
            }
            if entries.is_empty() {
                return Ok(false);
            }
            // 6. A2, every entry.
            for &r in &entries {
                if is_non_resident(r)? {
                    return Err(unloaded("value resolver", name_of(&parts, r)));
                }
            }
            // 7. A3, every entry.
            for &r in &entries {
                if reference {
                    self.value_resolver(space, r)?;
                } else {
                    crate::effects::check_write_resolver(self, space, r, WriteOp::Add)?;
                }
            }
        }
        // 8. The storage probes, load-free.
        crate::eval::load_free(UNIT, || crate::effects::check_modifier_chain(self, attr, context, ProbeOp::Add, cx))?;
        // 9. The write: any NotYet from here on is terminal.
        crate::effects::add_modifier(self, attr, Some(context), modifier, suppress_notify, cx)
            .map(|outcome| outcome.succeeded())
            .map_err(|e| match e {
                AttrError::NotYet(n) => AddError::Attr(AttrError::NotYet(n.after_partial_writes())),
                other => AddError::Attr(other),
            })
    }
}

#[cfg(test)]
mod residency_tests {
    use super::*;
    use ow_object::heap::HeapError;
    use ow_object::layout::PropertyDecl;

    #[test]
    fn add_modifier_native_propagates_stale_and_truncated_runtime_slots_write_free() {
        let (mut w, c) = crate::effects::fixture::world();
        let sys = AttributeSystem::new_empty();
        let attr_decls = vec![
            PropertyDecl::new(w.space.names.intern("Tag"), PropKind::Int),
            PropertyDecl::new(
                w.space.names.intern(CHAIN),
                PropKind::Array(Box::new(PropKind::Object { class: c.object })),
            ),
        ];
        let attr_cls = w
            .space
            .classes
            .define("Test.AddNativeAttr", Some(c.object), attr_decls)
            .unwrap();
        let attr = w.space.alloc(attr_cls, "Attr", None, Origin::Runtime).unwrap();
        let ctx = w.space.alloc(c.object, "Ctx", None, Origin::Runtime).unwrap();
        let modifier = w.space.alloc(c.object, "Mod", None, Origin::Runtime).unwrap();

        // 1. Stale context propagates HeapError::Stale rather than being swallowed.
        let stale_ctx = w.space.alloc(c.object, "StaleCtx", None, Origin::Runtime).unwrap();
        w.space.heap.free(stale_ctx).unwrap();
        let before = w.space.heap.committed_writes();
        let err = sys
            .add_modifier_native(attr, stale_ctx, modifier, false, &mut EvalCx::new(&mut w))
            .unwrap_err();
        assert!(
            matches!(err, AddError::Attr(AttrError::Heap(HeapError::Stale(o))) if o == stale_ctx),
            "expected Stale for freed context, got {err:?}"
        );
        assert_eq!(w.space.heap.committed_writes(), before);

        // 2. Stale modifier propagates HeapError::Stale rather than returning Ok(false) on empty chain.
        let stale_mod = w.space.alloc(c.object, "StaleMod", None, Origin::Runtime).unwrap();
        w.space.heap.free(stale_mod).unwrap();
        let before = w.space.heap.committed_writes();
        let err = sys
            .add_modifier_native(attr, ctx, stale_mod, false, &mut EvalCx::new(&mut w))
            .unwrap_err();
        assert!(
            matches!(err, AddError::Attr(AttrError::Heap(HeapError::Stale(o))) if o == stale_mod),
            "expected Stale for freed modifier, got {err:?}"
        );
        assert_eq!(w.space.heap.committed_writes(), before);

        // 3. Truncated non-empty runtime attr propagates HeapError::SlotMissing, NOT NotPorted/unloaded.
        let trunc_attr = w.space.alloc(attr_cls, "TruncAttr", None, Origin::Runtime).unwrap();
        w.space.heap.get_mut(trunc_attr).unwrap().slots.truncate(1);
        let before = w.space.heap.committed_writes();
        let err = sys
            .add_modifier_native(trunc_attr, ctx, modifier, false, &mut EvalCx::new(&mut w))
            .unwrap_err();
        assert!(
            matches!(err, AddError::Attr(AttrError::Heap(HeapError::SlotMissing { .. }))),
            "expected SlotMissing for truncated runtime attr, got {err:?}"
        );
        assert_eq!(w.space.heap.committed_writes(), before);

        // 4. Slotless Origin::Resource stand-in still refuses with NotPorted write-free.
        let stand_in = w
            .space
            .alloc_stand_in(attr_cls, "StandInAttr", Origin::Resource { package: 0, index: 1 })
            .unwrap();
        let before = w.space.heap.committed_writes();
        let err = sys
            .add_modifier_native(stand_in, ctx, modifier, false, &mut EvalCx::new(&mut w))
            .unwrap_err();
        assert!(
            matches!(err, AddError::Attr(AttrError::NotYet(ref n)) if n.missing == ow_core::Missing::NotPorted),
            "expected NotPorted for slotless resource stand-in, got {err:?}"
        );
        assert_eq!(w.space.heap.committed_writes(), before);
    }
}
