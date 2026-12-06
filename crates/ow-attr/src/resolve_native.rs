//! Owner: lane IMPL-RESOLVE-CONTEXT (updated by IMPL-ATTR-BALANCED-AND-WORLD-MISC-GAPS, decision 2026-12-05-110).
//! The shared rule of the script native `AttributeDefinitionBase.ResolveContext` in `ParityMode::Off`, coded from
//! NATIVE_RESOLVE_CONTEXT.md section 5 and NATIVE_ATTR_BALANCED_AND_WORLD_MISC_GAPS.md section 1 alone (clean room).
//! AI-assisted (Claude Code / Antigravity). **UNVERIFIED** in the running game.
//!
//! [`AttributeSystem::resolve_context_native`] holds the preflight (R1, R2, R3) and the walk; the script native's
//! wrapper (`ow_inventory::equip::natives`) checks the receiver and the argument first, and both the equip pack and
//! the action-skill pack bind that one wrapper.
//!
//! Both `AttributeDefinitionBase.ResolveContext` and its inner chain walk perform zero lazy package loads, and
//! `AttributeDefinitionMultiContext` inherits `ContextResolverChain` unchanged (NATIVE_ATTR_BALANCED_AND_WORLD_MISC_GAPS.md
//! section 1, UNVERIFIED in game).
//!
//! **The preflight** (write-free, load-free, RNG-free; plain object-space reads, nothing that loads), in order:
//! 1. **R1:** the definition is an unloaded/failed definition handle: `NotYet { LayerAbsent("ow-defs") }` (host
//!    residency boundary; zero lazy package loads in the native);
//! 2. the chain: `ContextResolverChain` declared, in the class layout, as a scalar (`array_dim == 1`) array of object
//!    references (the declared element type, so an empty array of another type is malformed too; review r1 of #615),
//!    else [`ResolveError::Malformed`] (the wrapper's `VmError::Script`);
//! 3. **R2, every entry first:** the first non-None entry that is an unloaded/failed handle:
//!    `NotYet { LayerAbsent("ow-defs") }` (host residency boundary);
//! 4. **R3, every entry after that:** the first non-None entry whose class is not registered with the context
//!    resolver registry: the registry's own `NotYet { NotRead }`, "context resolver class <path>".
//!
//! **The walk:** [`crate::eval::resolve_context`] (the note's section 2). Once it starts, any `NotYet` is terminal
//! (the hub's ruling, the `GetValue` precedent, decision 2026-11-19-58): it goes through
//! `NotYet::after_partial_writes` and nothing is put back; any other error is returned unchanged.

use ow_core::NotYet;
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::layout::PropKind;
use ow_object::value::Value;

use crate::api::{AttrError, EvalCx};
use crate::registry::AttributeSystem;

/// The unit every text names.
pub const UNIT: &str = "AttributeDefinitionBase.ResolveContext";

/// The note this module implements.
pub const RECORD: &str = "NATIVE_RESOLVE_CONTEXT.md";

/// The follow-up analysis record closing the lazy-load `NotRead`s (decision 2026-12-05-110, UNVERIFIED in game).
pub const RECORD_GAPS: &str = "NATIVE_ATTR_BALANCED_AND_WORLD_MISC_GAPS.md";

/// The host residency layer named by R1 and R2 (zero lazy package loads in the native).
pub const RESIDENCY_LAYER: &str = "ow-defs";

/// The chain the walk reads.
pub const CHAIN: &str = "ContextResolverChain";

/// The tail of R1's and R2's texts.
pub const UNLOADED: &str = "is an unloaded handle (a load is a write)";

/// Why the shared rule did not answer.
#[derive(Debug)]
pub enum ResolveError {
    /// The definition's chain is not an array of object references (the wrapper's `VmError::Script`).
    Malformed(String),
    /// R1 to R3, or anything the walk returned (a `NotYet` from the walk already marked terminal).
    Attr(AttrError),
}

impl From<AttrError> for ResolveError {
    fn from(e: AttrError) -> Self {
        ResolveError::Attr(e)
    }
}

/// The `<path>` R1's and R2's texts name (review r1 of #615): an unloaded handle's path from the store's own record
/// (it has no outer yet), otherwise the object's full path by its outers.
fn name_of(parts: &crate::api::WorldParts<'_>, o: ObjRef) -> String {
    parts.defs.as_deref().and_then(|d| d.handle_path(o)).unwrap_or_else(|| crate::eval::object_path(parts.space, o))
}

impl AttributeSystem {
    /// `AttributeDefinitionBase.ResolveContext(ContextSource)` on `attr` after the wrapper's receiver and argument
    /// checks: the preflight (module documentation), then the walk. The answer is the context or None.
    pub fn resolve_context_native(
        &self,
        attr: ObjRef,
        source: Option<ObjRef>,
        cx: &mut EvalCx<'_>,
    ) -> Result<Option<ObjRef>, ResolveError> {
        {
            let parts = cx.world.parts();
            let space = &*parts.space;
            let unloaded = |o: ObjRef| -> Result<bool, AttrError> {
                let _ = space.heap.get(o)?;
                Ok(parts.defs.as_deref().is_some_and(|d| d.is_unloaded(space, o) || d.is_failed(space, o)))
            };
            // R1: host residency boundary (zero lazy package loads in the native).
            if unloaded(attr)? {
                return Err(AttrError::from(NotYet::layer_absent(
                    format!("{UNIT}: the definition {} {UNLOADED}", name_of(&parts, attr)),
                    RESIDENCY_LAYER,
                    RECORD_GAPS,
                ))
                .into());
            }
            // The chain's shape.
            let malformed = || ResolveError::Malformed(format!("{UNIT}: {CHAIN} is not declared as an array of object references"));
            let class = space.heap.get(attr).map_err(AttrError::from)?.class;
            let Some(prop) = space.prop(class, CHAIN) else {
                return Err(malformed());
            };
            // The declared element type and scalar dim (review r1 of #615): an empty array of ints or a static array is malformed.
            let ok_chain = space.classes.decl(prop).is_some_and(|d| {
                d.array_dim == 1
                    && matches!(&d.kind, PropKind::Array(inner) if matches!(**inner, PropKind::Object { .. }))
            });
            if !ok_chain {
                return Err(malformed());
            }
            if parts.defs.as_deref().is_some_and(|d| d.is_skipped_or_inherited(space, attr, prop)) {
                return Err(AttrError::from(NotYet::not_read(
                    format!("{UNIT}: {CHAIN} on {} was skipped when decoded", name_of(&parts, attr)),
                    RECORD_GAPS,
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
                    Value::Object(o) => entries.extend(*o),
                    _ => return Err(malformed()),
                }
            }
            // R2, every entry: host residency boundary (zero lazy package loads in the native).
            for &r in &entries {
                if unloaded(r)? {
                    return Err(AttrError::from(NotYet::layer_absent(
                        format!("{UNIT}: the context resolver {} {UNLOADED}", name_of(&parts, r)),
                        RESIDENCY_LAYER,
                        RECORD_GAPS,
                    ))
                    .into());
                }
            }
            // R3, every entry.
            for &r in &entries {
                self.context_resolver(space, r)?;
            }
        }
        // The walk: any NotYet from here on is terminal.
        crate::eval::resolve_context(self, attr, source, cx).map_err(|e| match e {
            AttrError::NotYet(n) => ResolveError::Attr(AttrError::NotYet(n.after_partial_writes())),
            other => ResolveError::Attr(other),
        })
    }
}

#[cfg(test)]
mod tests {
    use ow_core::Missing;
    use ow_core::rand::{CrtStream, Rand15};
    use ow_defs::DefStore;
    use ow_object::heap::{ObjectSpace, Origin};
    use ow_object::ids::PropId;
    use ow_object::layout::{PropKind, PropertyDecl};

    use super::*;
    use crate::api::{AttrWorld, EngineQuery, GlobalSlots, NumForms, WorldParts};

    struct DummyWorld {
        space: ObjectSpace,
        defs: Option<DefStore>,
        slots: GlobalSlots,
    }

    impl AttrWorld for DummyWorld {
        fn parts(&mut self) -> WorldParts<'_> {
            WorldParts::new(&mut self.space, self.defs.as_mut())
        }
        fn globals(&mut self) -> Result<ObjRef, AttrError> {
            Err(AttrError::World("no globals".into()))
        }
        fn game_info(&mut self) -> Result<Option<ObjRef>, AttrError> {
            Err(AttrError::World("no game info".into()))
        }
        fn engine_query(&mut self, _q: EngineQuery, _source: ObjRef) -> Result<Option<ObjRef>, AttrError> {
            Err(AttrError::World("no engine query".into()))
        }
        fn global_slots(&mut self) -> &mut GlobalSlots {
            &mut self.slots
        }
        fn attribute_changed(&mut self, _owner: ObjRef, _value_prop: PropId, _forms: NumForms) -> Result<(), AttrError> {
            Ok(())
        }
        fn rng(&mut self, _s: CrtStream) -> Result<&mut dyn Rand15, AttrError> {
            Err(AttrError::World("no rng".into()))
        }
    }

    #[test]
    fn resolve_context_native_rejects_static_array_chain_and_stale_handles_write_free() {
        let mut space = ObjectSpace::new();
        let obj_cls = space.classes.define("Core.Object", None, vec![]).unwrap();
        let mut chain_decl = PropertyDecl::new(
            space.names.intern(CHAIN),
            PropKind::Array(Box::new(PropKind::Object { class: obj_cls })),
        );
        chain_decl.array_dim = 2;
        let bad_cls = space
            .classes
            .define("Test.StaticChainDef", Some(obj_cls), vec![chain_decl])
            .unwrap();
        let def = space.alloc(bad_cls, "BadDef", None, Origin::Runtime).unwrap();
        let stale = space.alloc(obj_cls, "Stale", None, Origin::Runtime).unwrap();
        space.free(stale).unwrap();

        let mut world = DummyWorld {
            space,
            defs: Some(DefStore::new_empty()),
            slots: GlobalSlots::default(),
        };
        let sys = AttributeSystem::standard().unwrap();
        let before = world.space.heap.committed_writes();

        match sys.resolve_context_native(def, None, &mut EvalCx::new(&mut world)) {
            Err(ResolveError::Malformed(msg)) => assert!(msg.contains(CHAIN), "{msg}"),
            other => panic!("expected Malformed for static-array ContextResolverChain, got {other:?}"),
        }
        assert_eq!(world.space.heap.committed_writes(), before, "write-free on malformed chain");

        match sys.resolve_context_native(stale, None, &mut EvalCx::new(&mut world)) {
            Err(ResolveError::Attr(AttrError::Heap(_))) => {}
            other => panic!("expected Heap error for stale attr handle, got {other:?}"),
        }
        assert_eq!(world.space.heap.committed_writes(), before, "write-free on stale handle");
        let _ = Missing::LayerAbsent(RESIDENCY_LAYER);
    }

    #[test]
    fn resolve_context_native_refuses_direct_and_inherited_skipped_chain_tags() {
        use std::sync::atomic::{AtomicU32, Ordering};
        use ow_core::{ObjectPath, ParityMode};
        use ow_defs::identity::IdentityPolicy;
        use ow_package::testkit::Export;
        use ow_package::testkit::reflect::Declarations;

        static SKIP_N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "ow_attr_resolve_skip_{}_{}",
            std::process::id(),
            SKIP_N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let core_pkg = {
            let mut d = Declarations::new(&[]);
            let obj = d.cls("Object", 0);
            d.default_object(obj, "Object");
            d.build()
        };
        let eng_pkg = {
            let mut d = Declarations::new(&["Array", "Object"]);
            let core_imp = d.p.add_import("Core", "Package", 0, "Core");
            let obj_imp = d.p.add_import("Core", "Class", core_imp, "Object");
            let attr_cls = d.cls("AttributeDefinitionBase", obj_imp);
            d.array_of(attr_cls, CHAIN, "Object", obj_imp);
            d.default_object(attr_cls, "AttributeDefinitionBase");
            let none = d.none;

            let mut arch_body = 0i32.to_le_bytes().to_vec();
            arch_body.extend(d.p.tag(CHAIN, "IntProperty", &1i32.to_le_bytes()));
            arch_body.extend_from_slice(&none);
            let arch_idx = d.p.add_export(attr_cls, "ArchSkippedAttr", arch_body);

            let mut inh_body = 0i32.to_le_bytes().to_vec();
            inh_body.extend_from_slice(&none);
            let mut inh = Export::new(attr_cls, "ChildInheritedAttr", inh_body);
            inh.archetype = arch_idx;
            d.p.add_export_with(inh);

            d.build()
        };
        std::fs::write(dir.join("Core.upk"), core_pkg).unwrap();
        std::fs::write(dir.join("Engine.upk"), eng_pkg).unwrap();

        let mut defs = DefStore::open(dir.clone(), IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
        let mut space = ObjectSpace::new();
        let direct = defs.find(&mut space, &ObjectPath::parse("Engine.ArchSkippedAttr").unwrap()).unwrap().unwrap();
        let inherited = defs.find(&mut space, &ObjectPath::parse("Engine.ChildInheritedAttr").unwrap()).unwrap().unwrap();
        let mut world = DummyWorld { space, defs: Some(defs), slots: GlobalSlots::default() };
        let sys = AttributeSystem::standard().unwrap();

        for (label, obj) in [("direct skipped", direct), ("inherited skipped", inherited)] {
            let before = world.space.heap.committed_writes();
            match sys.resolve_context_native(obj, None, &mut EvalCx::new(&mut world)) {
                Err(ResolveError::Attr(AttrError::NotYet(n))) => {
                    assert_eq!(n.missing, Missing::NotRead, "{label}: {n:?}");
                    assert!(n.what.contains(CHAIN), "{label}: {n:?}");
                }
                other => panic!("{label}: expected NotRead, got {other:?}"),
            }
            assert_eq!(world.space.heap.committed_writes(), before, "{label}: write-free");
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
