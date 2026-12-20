//! Tests of the level navigation join (lane IMPL-MAPLOAD-NAVLIST) on invented classes with the note's class and field
//! names, defined by hand (AGENTS.md rule 9). AI-assisted (Claude Code).

use std::rc::Rc;

use ow_attr::AttributeSystem;
use ow_core::ParityMode;
use ow_core::notyet::Missing;
use ow_defs::DefStore;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_vm::api::Vm;
use ow_vm::error::VmError;

use super::*;

struct Fx {
    vm: Vm,
    wi: ObjRef,
}

fn fx_mode(parity: ParityMode) -> Fx {
    fx_with(parity, false)
}

/// The fixture; `narrow_cover`: `WorldInfo.CoverList` declares `Engine.NarrowCoverLink`, a subclass of `CoverLink`.
fn fx_with(parity: ParityMode, narrow_cover: bool) -> Fx {
    let mut s = ObjectSpace::new();
    let object = s.classes.define("Core.Object", None, vec![]).unwrap();
    let obj = PropKind::Object { class: object };
    let d = |s: &mut ObjectSpace, n: &str| PropertyDecl::new(s.names.intern(n), obj.clone());
    let actor = s.classes.define("Engine.Actor", Some(object), vec![]).unwrap();
    let decls = vec![d(&mut s, "nextNavigationPoint")];
    let nav = s.classes.define("Engine.NavigationPoint", Some(actor), decls).unwrap();
    let decls = vec![d(&mut s, "NextCoverLink")];
    let cover = s.classes.define("Engine.CoverLink", Some(nav), decls).unwrap();
    let narrow = s.classes.define("Engine.NarrowCoverLink", Some(cover), vec![]).unwrap();
    let decls = vec![d(&mut s, "NextPylon")];
    s.classes.define("Engine.Pylon", Some(nav), decls).unwrap();
    s.classes.define("Engine.PlayerStart", Some(nav), vec![]).unwrap();
    s.classes.define("Engine.Prop", Some(actor), vec![]).unwrap();
    let cover_list = if narrow_cover {
        PropertyDecl::new(s.names.intern("CoverList"), PropKind::Object { class: narrow })
    } else {
        d(&mut s, "CoverList")
    };
    let decls = vec![d(&mut s, "NavigationPointList"), cover_list, d(&mut s, "PylonList")];
    let wi_class = s.classes.define("Engine.WorldInfo", Some(actor), decls).unwrap();
    let wi = s.alloc(wi_class, "WorldInfo_0", None, Origin::Runtime).unwrap();
    let vm = Vm::new(s, DefStore::new_empty(), Rc::new(AttributeSystem::new_empty()), parity);
    Fx { vm, wi }
}

fn fx() -> Fx {
    fx_mode(ParityMode::Off)
}

impl Fx {
    fn obj(&mut self, class: &str, name: &str) -> ObjRef {
        let c = self.vm.space.classes.by_path(class).unwrap();
        self.vm.space.alloc(c, name, None, Origin::Runtime).unwrap()
    }

    fn set(&mut self, o: ObjRef, field: &str, v: Option<ObjRef>) {
        let c = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(c, field).unwrap_or_else(|| panic!("no {field}"));
        self.vm.space.write(o, PropAddr::scalar(p), Value::Object(v)).unwrap();
    }

    fn get(&self, o: ObjRef, field: &str) -> Option<ObjRef> {
        let c = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(c, field).unwrap();
        match self.vm.space.read(o, PropAddr::scalar(p)).unwrap() {
            Value::Object(r) => *r,
            other => panic!("{other:?}"),
        }
    }

    /// Links `chain` along `kind`'s link, the last entry's link left as it is.
    fn chain(&mut self, kind: ListKind, chain: &[ObjRef]) {
        for w in chain.windows(2) {
            self.set(w[0], kind.link(), Some(w[1]));
        }
    }

    /// The world's list of `kind`, walked (at most 32 entries).
    fn world(&self, kind: ListKind) -> Vec<ObjRef> {
        let mut out = Vec::new();
        let mut cur = self.get(self.wi, kind.head());
        while let Some(o) = cur {
            out.push(o);
            assert!(out.len() <= 32, "a looping list");
            cur = self.get(o, kind.link());
        }
        out
    }

    fn join(&mut self, lists: &LevelLists) -> Result<JoinOutcome, VmError> {
        let wi = self.wi;
        join_level_lists(&mut self.vm, wi, lists)
    }

    /// Every list field of `objects` and the world's heads, to compare before and after a refusal.
    fn snapshot(&self, objects: &[ObjRef]) -> Vec<Option<ObjRef>> {
        let mut out = Vec::new();
        for kind in ListKind::ALL {
            out.push(self.get(self.wi, kind.head()));
            for &o in objects {
                let c = self.vm.space.heap.get(o).unwrap().class;
                if self.vm.space.prop(c, kind.link()).is_some() {
                    out.push(self.get(o, kind.link()));
                }
            }
        }
        out
    }
}

fn pair(start: ObjRef, end: ObjRef) -> ListPair {
    ListPair { start: Some(start), end: Some(end) }
}

/// The data-validation refusal is `VmError::Script` naming `what` (gaps section 1.3).
fn refused(r: Result<JoinOutcome, VmError>, what: &str) {
    match r {
        Err(VmError::Script { message, .. }) => {
            assert!(message.contains(what), "{message}");
        }
        other => panic!("expected Script error naming {what:?}, got {other:?}"),
    }
}

/// A level whose navigation chain is two pylons that are also its pylon chain, and one cover link, joined onto a world
/// with one navigation point: each chain goes in front of the world's list, in its own order; one actor sits in two
/// kinds.
#[test]
fn a_level_joins_in_front_of_the_worlds_lists() {
    let mut x = fx();
    let old = x.obj("Engine.PlayerStart", "OldStart");
    let wi = x.wi;
    x.set(wi, "NavigationPointList", Some(old));
    let (p1, p2) = (x.obj("Engine.Pylon", "Pylon_1"), x.obj("Engine.Pylon", "Pylon_2"));
    let c1 = x.obj("Engine.CoverLink", "CoverLink_1");
    x.chain(ListKind::Navigation, &[p1, p2]);
    x.chain(ListKind::Pylon, &[p2, p1]);
    let lists = LevelLists { navigation: pair(p1, p2), cover: pair(c1, c1), pylon: pair(p2, p1) };
    let out = x.join(&lists).unwrap();
    assert_eq!(
        out,
        JoinOutcome { navigation: KindOutcome::Joined, cover: KindOutcome::Joined, pylon: KindOutcome::Joined }
    );
    assert_eq!(x.world(ListKind::Navigation), vec![p1, p2, old]);
    assert_eq!(x.world(ListKind::Cover), vec![c1]);
    assert_eq!(x.world(ListKind::Pylon), vec![p2, p1]);
    // A second level goes in front of the first.
    let s = x.obj("Engine.PlayerStart", "Start");
    let lists = LevelLists { navigation: pair(s, s), ..LevelLists::default() };
    let out = x.join(&lists).unwrap();
    assert_eq!(out.navigation, KindOutcome::Joined);
    assert_eq!((out.cover, out.pylon), (KindOutcome::Empty, KindOutcome::Empty));
    assert_eq!(x.world(ListKind::Navigation), vec![s, p1, p2, old]);
}

/// Null pairs are no-ops, each on its own; a level with none writes nothing.
#[test]
fn null_pairs_are_no_ops() {
    let mut x = fx();
    let old = x.obj("Engine.PlayerStart", "OldStart");
    let wi = x.wi;
    x.set(wi, "NavigationPointList", Some(old));
    let before = x.snapshot(&[old]);
    let out = x.join(&LevelLists::default()).unwrap();
    assert_eq!(out, JoinOutcome { navigation: KindOutcome::Empty, cover: KindOutcome::Empty, pylon: KindOutcome::Empty });
    assert_eq!(x.snapshot(&[old]), before);
}

/// A second join of the same level is a no-op (the port's answer), and a level only partly in the world's lists is
/// refused.
#[test]
fn a_second_join_is_a_no_op_and_a_partial_one_is_refused() {
    let mut x = fx();
    let (p1, p2) = (x.obj("Engine.Pylon", "Pylon_1"), x.obj("Engine.Pylon", "Pylon_2"));
    x.chain(ListKind::Navigation, &[p1, p2]);
    x.chain(ListKind::Pylon, &[p1, p2]);
    let lists = LevelLists { navigation: pair(p1, p2), pylon: pair(p1, p2), ..LevelLists::default() };
    x.join(&lists).unwrap();
    let before = x.snapshot(&[p1, p2]);
    let out = x.join(&lists).unwrap();
    assert_eq!((out.navigation, out.pylon), (KindOutcome::AlreadyJoined, KindOutcome::AlreadyJoined));
    assert_eq!(x.snapshot(&[p1, p2]), before, "nothing written");
    // The pylon list taken out again by hand: navigation is joined, pylon is not.
    let wi = x.wi;
    x.set(wi, "PylonList", None);
    let before = x.snapshot(&[p1, p2]);
    refused(x.join(&lists), PARTLY_JOINED);
    assert_eq!(x.snapshot(&[p1, p2]), before);
}

/// Each preflight refusal of one kind stops the whole join: a valid navigation chain is not spliced either.
#[test]
fn every_refusal_comes_before_any_splice() {
    let mut x = fx();
    let old = x.obj("Engine.PlayerStart", "OldStart");
    let wi = x.wi;
    x.set(wi, "NavigationPointList", Some(old));
    let (a, b) = (x.obj("Engine.PlayerStart", "A"), x.obj("Engine.PlayerStart", "B"));
    x.chain(ListKind::Navigation, &[a, b]);
    let nav = pair(a, b);
    let (c1, c2, c3) =
        (x.obj("Engine.CoverLink", "Cover_1"), x.obj("Engine.CoverLink", "Cover_2"), x.obj("Engine.CoverLink", "Cover_3"));
    let all = [old, a, b, c1, c2, c3];
    let case = |x: &mut Fx, cover: ListPair, links: &[(ObjRef, Option<ObjRef>)], what: &str| {
        for &(o, next) in links {
            x.set(o, "NextCoverLink", next);
        }
        let before = x.snapshot(&all);
        refused(x.join(&LevelLists { navigation: nav, cover, ..LevelLists::default() }), what);
        assert_eq!(x.snapshot(&all), before, "{what}: nothing spliced");
        assert_eq!(x.world(ListKind::Navigation), vec![old], "{what}");
    };
    // A half-null pair, either way round.
    case(&mut x, ListPair { start: Some(c1), end: None }, &[], HALF);
    case(&mut x, ListPair { start: None, end: Some(c1) }, &[], HALF);
    // The walk misses its end: c1 -> c2 -> None, the end c3.
    case(&mut x, pair(c1, c3), &[(c1, Some(c2)), (c2, None)], MISSES_END);
    // The end links on: c1 -> c2 -> c3, the end c2.
    case(&mut x, pair(c1, c2), &[(c1, Some(c2)), (c2, Some(c3)), (c3, None)], PAST_END);
    // A loop: c1 -> c2 -> c1, the end c3 never met.
    case(&mut x, pair(c1, c3), &[(c1, Some(c2)), (c2, Some(c1))], LOOP);
    // An entry not of the kind's class: a navigation point in a cover chain.
    case(&mut x, pair(c1, a), &[(c1, Some(a))], NOT_OF_KIND);
    // Through an entry of the world's cover list: the world holds c2, the level's chain c1 -> c2 -> c3.
    x.set(wi, "CoverList", Some(c2));
    case(&mut x, pair(c1, c3), &[(c1, Some(c2)), (c2, None)], SHARED);
    // A world list that loops.
    case(&mut x, pair(c1, c1), &[(c2, Some(c3)), (c3, Some(c2)), (c1, None)], WORLD_LOOP);
    // A world list holding an entry of another class.
    x.set(wi, "CoverList", Some(a));
    case(&mut x, pair(c1, c1), &[(c1, None)], NOT_OF_KIND);
}

/// A runtime object with no package export tail is a `VmError::Script` data error (not `NotRead`), and writes nothing.
#[test]
fn runtime_level_without_export_tail_is_script_error() {
    let mut x = fx();
    let level = x.obj("Engine.Prop", "PersistentLevel");
    match level_list_pairs(&x.vm, level) {
        Err(VmError::Script { message, .. }) => assert!(message.contains(PAIRS), "{message}"),
        other => panic!("{other:?}"),
    }
    let wi = x.wi;
    refused(join_level(&mut x.vm, wi, level), PAIRS);
    assert_eq!(x.snapshot(&[]), vec![None, None, None]);
}

/// Builds a synthetic BL2 version 832 `Engine.Level` untagged tail (after the `None` property terminator)
/// matching `NATIVE_WORLD_NAV_DATASTORE_LEVELUP_AND_PATH_NAME_GAPS.md` section 1.1.
fn synthetic_level_body(
    none_idx: i32,
    level_export: i32,
    actors: &[i32],
    refs: LevelListRefs,
) -> Vec<u8> {
    let mut b = Vec::new();
    let push_i32 = |b: &mut Vec<u8>, v: i32| b.extend_from_slice(&v.to_le_bytes());
    let push_fstr = |b: &mut Vec<u8>, s: &str| {
        if s.is_empty() {
            push_i32(b, 0);
        } else {
            push_i32(b, (s.len() + 1) as i32);
            b.extend_from_slice(s.as_bytes());
            b.push(0);
        }
    };
    let push_bulk = |b: &mut Vec<u8>, elem_size: i32, data: &[u8]| {
        push_i32(b, elem_size);
        push_i32(b, (data.len() / elem_size as usize) as i32);
        b.extend_from_slice(data);
    };
    // 4-byte net index + `None` tagged-property terminator (8 bytes: name_idx + number=0).
    push_i32(&mut b, 0);
    push_i32(&mut b, none_idx);
    push_i32(&mut b, 0);
    // 1. Actors owner + array.
    push_i32(&mut b, level_export);
    push_i32(&mut b, actors.len() as i32);
    for &a in actors {
        push_i32(&mut b, a);
    }
    // 2. URL: Protocol, Host, Map, Portal, Options[], Port, Valid.
    push_fstr(&mut b, "unreal");
    push_fstr(&mut b, "");
    push_fstr(&mut b, "ToyMap");
    push_fstr(&mut b, "");
    push_i32(&mut b, 1);
    push_fstr(&mut b, "Name=Maya");
    push_i32(&mut b, 7777);
    push_i32(&mut b, 1);
    // 3. Model, ModelComponents[], GameSequences[].
    push_i32(&mut b, 0);
    push_i32(&mut b, 0);
    push_i32(&mut b, 0);
    // 4. TextureToInstancesMap (1 entry with 1 20-byte record) + DynamicTextureInstances (1 entry with 1 32-byte record).
    push_i32(&mut b, 1);
    push_i32(&mut b, 0);
    push_i32(&mut b, 1);
    b.extend_from_slice(&[0u8; 20]);
    push_i32(&mut b, 1);
    push_i32(&mut b, 0);
    push_i32(&mut b, 1);
    b.extend_from_slice(&[0u8; 32]);
    // 5. Byte-skipped block (4 bytes).
    push_i32(&mut b, 4);
    b.extend_from_slice(&[1, 2, 3, 4]);
    // 6. Cached physics data.
    push_bulk(&mut b, 1, &[0xAA, 0xBB]);
    push_i32(&mut b, 1);
    b.extend_from_slice(&[0u8; 20]);
    push_i32(&mut b, 1);
    push_i32(&mut b, 1);
    push_bulk(&mut b, 1, &[0xCC]);
    push_i32(&mut b, 0);
    push_i32(&mut b, 1);
    push_bulk(&mut b, 1, &[0xDD]);
    push_i32(&mut b, 1);
    push_i32(&mut b, 34_079_889);
    // 7. ForceStreamTextures (1 8-byte entry).
    push_i32(&mut b, 1);
    b.extend_from_slice(&[0u8; 8]);
    // 8. CachedConvexBSPData + version.
    push_i32(&mut b, 1);
    push_bulk(&mut b, 1, &[0xEE]);
    push_i32(&mut b, 1);
    // 9. Six list references.
    push_i32(&mut b, refs.nav_start);
    push_i32(&mut b, refs.nav_end);
    push_i32(&mut b, refs.cover_start);
    push_i32(&mut b, refs.cover_end);
    push_i32(&mut b, refs.pylon_start);
    push_i32(&mut b, refs.pylon_end);
    b
}

/// Gaps section 1.1: structural decoding of empty and non-empty nav/cover/pylon pairs from a synthetic v832 level
/// export, end-to-end `join_level`, plus strict rejection of truncated tails and negative counts.
#[test]
fn level_tail_structural_decoder_extracts_pairs_and_rejects_malformed_tails() {
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::{Export, PackageBuilder};

    let build_pkg = |body_fn: &dyn Fn(i32, i32, &[i32]) -> Vec<u8>| -> Vec<u8> {
        let mut p = PackageBuilder::new_empty();
        let none_idx = p.name("None");
        let engine = p.add_import("Core", "Package", 0, "Engine");
        let level_cls = p.add_import("Core", "Class", engine, "Level");
        let pylon_cls = p.add_import("Core", "Class", engine, "Pylon");
        let cover_cls = p.add_import("Core", "Class", engine, "CoverLink");
        // Reserve export 1 for PersistentLevel, exports 2..=4 for Pylon_1, Pylon_2, Cover_1.
        let level_idx = 1;
        let body = body_fn(none_idx, level_idx, &[2, 3, 4]);
        let added = p.add_export(level_cls, "PersistentLevel", body);
        assert_eq!(added, level_idx);
        for (cls, name) in [(pylon_cls, "Pylon_1"), (pylon_cls, "Pylon_2"), (cover_cls, "Cover_1")] {
            let mut e = Export::new(cls, name, vec![0u8; 4]);
            e.outer = level_idx;
            p.add_export_with(e);
        }
        p.build()
    };

    // 1. Non-empty nav/cover/pylon pairs decoded and joined end-to-end via `join_level`.
    let wanted = LevelListRefs {
        nav_start: 2,
        nav_end: 3,
        cover_start: 4,
        cover_end: 4,
        pylon_start: 2,
        pylon_end: 3,
    };
    let bytes = build_pkg(&|none_idx, lvl, actors| synthetic_level_body(none_idx, lvl, actors, wanted));
    let dir = std::env::temp_dir().join(format!("ow-world-nav-tail-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let defs = DefStore::from_synthetic(
        &dir,
        &[("ToyNavMap.upk", bytes.as_slice())],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut x = fx();
    x.vm.defs = defs;
    let pkg_name = ow_core::PackageName::parse("ToyNavMap").unwrap();
    let pkg_id = x.vm.defs.code_mut().1.load(&pkg_name).unwrap();
    assert_eq!(decode_level_list_refs(x.vm.defs.packages().get(pkg_id), 1).unwrap(), wanted);

    let level_c = x.vm.space.classes.by_path("Engine.Prop").unwrap();
    let pylon_c = x.vm.space.classes.by_path("Engine.Pylon").unwrap();
    let cover_c = x.vm.space.classes.by_path("Engine.CoverLink").unwrap();
    let level = x.vm.space.alloc(level_c, "PersistentLevel", None, Origin::Export { package: pkg_id, index: 1 }).unwrap();
    let p1 = x.vm.space.alloc(pylon_c, "Pylon_1", None, Origin::Export { package: pkg_id, index: 2 }).unwrap();
    let p2 = x.vm.space.alloc(pylon_c, "Pylon_2", None, Origin::Export { package: pkg_id, index: 3 }).unwrap();
    let c1 = x.vm.space.alloc(cover_c, "Cover_1", None, Origin::Export { package: pkg_id, index: 4 }).unwrap();
    x.chain(ListKind::Navigation, &[p1, p2]);
    x.chain(ListKind::Pylon, &[p1, p2]);

    let wi = x.wi;
    let out = join_level(&mut x.vm, wi, level).unwrap();
    assert_eq!(out, JoinOutcome { navigation: KindOutcome::Joined, cover: KindOutcome::Joined, pylon: KindOutcome::Joined });
    assert_eq!(x.world(ListKind::Navigation), vec![p1, p2]);
    assert_eq!(x.world(ListKind::Cover), vec![c1]);
    assert_eq!(x.world(ListKind::Pylon), vec![p1, p2]);

    // 2. Empty pairs decode cleanly to all-zero refs.
    let empty_bytes = build_pkg(&|none_idx, lvl, actors| synthetic_level_body(none_idx, lvl, actors, LevelListRefs::default()));
    let empty_pkg = ow_package::package::Package::from_bytes(
        std::path::PathBuf::from("ToyEmpty.upk"),
        "ToyEmpty".into(),
        &empty_bytes,
    )
    .unwrap();
    assert_eq!(decode_level_list_refs(&empty_pkg, 1).unwrap(), LevelListRefs::default());

    // 3. Truncated tail is rejected cleanly (never panics, never NotRead).
    let trunc_bytes = build_pkg(&|none_idx, lvl, actors| {
        let mut full = synthetic_level_body(none_idx, lvl, actors, wanted);
        full.truncate(full.len() - 4);
        full
    });
    let trunc_pkg = ow_package::package::Package::from_bytes(
        std::path::PathBuf::from("ToyTrunc.upk"),
        "ToyTrunc".into(),
        &trunc_bytes,
    )
    .unwrap();
    assert!(decode_level_list_refs(&trunc_pkg, 1).unwrap_err().contains("truncated"));

    // 4. Negative count is rejected cleanly.
    let neg_bytes = build_pkg(&|none_idx, lvl, _actors| {
        let mut b = Vec::new();
        b.extend_from_slice(&0i32.to_le_bytes());
        b.extend_from_slice(&none_idx.to_le_bytes());
        b.extend_from_slice(&0i32.to_le_bytes());
        b.extend_from_slice(&lvl.to_le_bytes());
        b.extend_from_slice(&(-5i32).to_le_bytes());
        b
    });
    let neg_pkg = ow_package::package::Package::from_bytes(
        std::path::PathBuf::from("ToyNeg.upk"),
        "ToyNeg".into(),
        &neg_bytes,
    )
    .unwrap();
    assert!(decode_level_list_refs(&neg_pkg, 1).unwrap_err().contains("negative count"));

    let _ = std::fs::remove_dir_all(&dir);
}

/// Under Reference the join is `NotPorted` (the C++ reference has none), and writes nothing.
#[test]
fn reference_has_no_join() {
    let mut x = fx_mode(ParityMode::Reference);
    let s = x.obj("Engine.PlayerStart", "Start");
    match x.join(&LevelLists { navigation: pair(s, s), ..LevelLists::default() }) {
        Err(VmError::NotYet(n)) => assert_eq!(n.missing, Missing::NotPorted, "{n}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(x.world(ListKind::Navigation), vec![]);
    // `join_level` checks the mode before the pairs read (review r1 of #544, item 6).
    let level = x.obj("Engine.Prop", "PersistentLevel");
    let wi = x.wi;
    match join_level(&mut x.vm, wi, level) {
        Err(VmError::NotYet(n)) => assert_eq!(n.missing, Missing::NotPorted, "{n}"),
        other => panic!("{other:?}"),
    }
}

/// Review r1 of #544, item 1: a start the world's head field cannot hold (its declared class is narrower than the
/// kind's) is refused in the preflight, so the navigation list is not spliced before the cover write would fail.
#[test]
fn a_start_the_head_field_cannot_hold_is_refused_before_any_splice() {
    let mut x = fx_with(ParityMode::Off, true);
    let s = x.obj("Engine.PlayerStart", "Start");
    let c = x.obj("Engine.CoverLink", "Cover");
    let before = x.snapshot(&[s, c]);
    refused(x.join(&LevelLists { navigation: pair(s, s), cover: pair(c, c), ..LevelLists::default() }), DECLARED);
    assert_eq!(x.snapshot(&[s, c]), before, "nothing spliced");
    assert_eq!(x.world(ListKind::Navigation), vec![]);
    // A start of the declared class joins.
    let n = x.obj("Engine.NarrowCoverLink", "Narrow");
    let out = x.join(&LevelLists { navigation: pair(s, s), cover: pair(n, n), ..LevelLists::default() }).unwrap();
    assert_eq!((out.navigation, out.cover), (KindOutcome::Joined, KindOutcome::Joined));
}

/// A pylon-kind refusal stops the navigation splice too.
#[test]
fn a_pylon_refusal_stops_the_whole_join() {
    let mut x = fx();
    let s = x.obj("Engine.PlayerStart", "Start");
    let (p1, p2) = (x.obj("Engine.Pylon", "Pylon_1"), x.obj("Engine.Pylon", "Pylon_2"));
    let before = x.snapshot(&[s, p1, p2]);
    refused(x.join(&LevelLists { navigation: pair(s, s), pylon: pair(p1, p2), ..LevelLists::default() }), MISSES_END);
    refused(
        x.join(&LevelLists { navigation: pair(s, s), pylon: ListPair { start: None, end: Some(p2) }, ..LevelLists::default() }),
        HALF,
    );
    assert_eq!(x.snapshot(&[s, p1, p2]), before);
}

/// Malformed shapes are script errors: a receiver that is not a `WorldInfo`.
#[test]
fn the_receiver_must_be_a_world_info() {
    let mut x = fx();
    let prop = x.obj("Engine.Prop", "Prop");
    match join_level_lists(&mut x.vm, prop, &LevelLists::default()) {
        Err(VmError::Script { message, .. }) => assert!(message.contains("is not a WorldInfo"), "{message}"),
        other => panic!("{other:?}"),
    }
}

/// Class ancestry checks precede residency checks: slotless wrong-class receivers and list entries return
/// `VmError::Script`, never `NotPorted`.
#[test]
fn slotless_wrong_class_is_script_error_not_residency() {
    let mut x = fx();
    // Give `Engine.Prop` a slotless cover link (which has slots declared) to test non-WorldInfo & non-NavigationPoint.
    let wrong_wi = x.obj("Engine.CoverLink", "SlotlessWrongWi");
    x.vm.space.heap.get_mut(wrong_wi).unwrap().slots.clear();
    match join_level_lists(&mut x.vm, wrong_wi, &LevelLists::default()) {
        Err(VmError::Script { message, .. }) => assert!(message.contains("is not a WorldInfo"), "{message}"),
        other => panic!("expected Script error for slotless non-WorldInfo, got {other:?}"),
    }
    let wrong_pylon = x.obj("Engine.CoverLink", "SlotlessWrongPylon");
    x.vm.space.heap.get_mut(wrong_pylon).unwrap().slots.clear();
    refused(x.join(&LevelLists { pylon: pair(wrong_pylon, wrong_pylon), ..LevelLists::default() }), NOT_OF_KIND);
}

/// Direct, cooked-archetype-inherited, and runtime-archetype-inherited decode-skipped navigation link properties
/// refuse write-free with `NotYet::not_read`; undefined class stubs refuse cleanly instead of returning false.
#[test]
fn skipped_link_property_and_undefined_stub_refuse_write_free() {
    use std::sync::atomic::{AtomicU32, Ordering};
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::{Export, ints};
    use ow_package::testkit::script::ScriptToy;

    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "ow-world-nav-join-skip-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);

    let mut t = ScriptToy::with_imports(&["Class", "ObjectProperty"]);
    let obj = t.class("Object", 0);
    let nav = t.class("NavigationPoint", obj);
    t.prop("Object", nav, "nextNavigationPoint", 0, nav);
    let cover = t.class("CoverLink", obj);
    t.prop("Object", cover, "NextCoverLink", 0, cover);
    let pylon = t.class("Pylon", obj);
    t.prop("Object", pylon, "NextPylon", 0, pylon);
    let wi_cls = t.class("WorldInfo", obj);
    t.prop("Object", wi_cls, "NavigationPointList", 0, nav);
    t.prop("Object", wi_cls, "CoverList", 0, cover);
    t.prop("Object", wi_cls, "PylonList", 0, pylon);

    let none = t.none;
    let mut bad_p = ints(&[0]);
    bad_p.extend(t.p.tag("nextNavigationPoint", "DelegateProperty", &[0; 12]));
    bad_p.extend_from_slice(&none);
    let direct_exp = t.p.add_export(nav, "NavSkipped_0", bad_p);
    let mut child_p = ints(&[0]);
    child_p.extend_from_slice(&none);
    t.p.add_export_with(Export {
        archetype: direct_exp,
        ..Export::new(nav, "NavSkippedChild_0", child_p)
    });
    let bytes = t.p.build();

    let defs = DefStore::from_synthetic(&dir, &[("Engine.upk", &bytes)], IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let wi_id = vm.find_class("Engine.WorldInfo").unwrap();
    let _ = vm.find_class("Engine.CoverLink").unwrap();
    let _ = vm.find_class("Engine.Pylon").unwrap();
    let wi = vm.space.alloc(wi_id, "WI", None, Origin::Runtime).unwrap();
    let direct = vm.defs.find(&mut vm.space, &ow_core::ObjectPath::parse("Engine.NavSkipped_0").unwrap()).unwrap().unwrap();
    vm.defs.ensure_loaded(&mut vm.space, direct).unwrap();
    let cooked_child = vm
        .defs
        .find(&mut vm.space, &ow_core::ObjectPath::parse("Engine.NavSkippedChild_0").unwrap())
        .unwrap()
        .unwrap();
    vm.defs.ensure_loaded(&mut vm.space, cooked_child).unwrap();
    let nav_cls = vm.space.heap.get(direct).unwrap().class;
    let runtime_child = vm.space.alloc(nav_cls, "NavRuntimeChild", None, Origin::Runtime).unwrap();
    vm.space.heap.get_mut(runtime_child).unwrap().archetype = Some(direct);

    for (label, node) in [
        ("direct", direct),
        ("cooked archetype", cooked_child),
        ("runtime archetype", runtime_child),
    ] {
        let before = crate::pools::Counters::read(&vm);
        let err = join_level_lists(&mut vm, wi, &LevelLists { navigation: pair(node, node), ..LevelLists::default() }).unwrap_err();
        assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("skipped")), "{label}: {err:?}");
        assert_eq!(crate::pools::Counters::read(&vm), before, "{label}: write-free");
    }

    // Undefined class stub refuses cleanly with NotRead.
    let stub_cls = vm.space.classes.declare("Test.UndefinedNavStub").unwrap();
    let stub_node = vm.space.alloc(nav_cls, "StubNode", None, Origin::Runtime).unwrap();
    vm.space.heap.get_mut(stub_node).unwrap().class = stub_cls;
    let err = join_level_lists(&mut vm, wi, &LevelLists { navigation: pair(stub_node, stub_node), ..LevelLists::default() }).unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "got {err:?}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn decode_level_game_sequences_validates_bounds_overflow_imports_and_oob() {
    use ow_package::package::Package;
    use ow_package::testkit::{Export, PackageBuilder};

    let build_pkg = |tail_bytes: Vec<u8>| -> Package {
        let mut p = PackageBuilder::new_empty();
        p.names(["None"]);
        let none = p.none();
        let mut body = vec![0u8; 4];
        body.extend_from_slice(&none);
        body.extend_from_slice(&tail_bytes);
        let level = p.add_export_with(Export::new(0, "PersistentLevel", body));
        assert_eq!(level, 1);
        let seq = p.add_export_with(Export::new(0, "Main_Sequence", vec![0u8; 12]));
        assert_eq!(seq, 2);
        let bytes = p.build();
        Package::from_bytes(std::path::PathBuf::from("ToySeq.upk"), "ToySeq".into(), &bytes).unwrap()
    };

    let push_i32 = |b: &mut Vec<u8>, v: i32| b.extend_from_slice(&v.to_le_bytes());
    let push_fstr = |b: &mut Vec<u8>, s: &str| {
        if s.is_empty() {
            push_i32(b, 0);
        } else {
            push_i32(b, (s.len() + 1) as i32);
            b.extend_from_slice(s.as_bytes());
            b.push(0);
        }
    };
    let prefix_to_gs = |gs_count: i32, entries: &[i32]| -> Vec<u8> {
        let mut t = Vec::new();
        push_i32(&mut t, 1); // Actors.Owner = level(1)
        push_i32(&mut t, 0); // Actors.Count
        push_fstr(&mut t, "unreal"); // URL.Protocol
        push_fstr(&mut t, ""); // URL.Host
        push_fstr(&mut t, "Toy"); // URL.Map
        push_fstr(&mut t, ""); // URL.Portal
        push_i32(&mut t, 0); // URL.Options
        push_i32(&mut t, 7777); // URL.Port
        push_i32(&mut t, 1); // URL.Valid
        push_i32(&mut t, 0); // Model
        push_i32(&mut t, 0); // ModelComponents
        push_i32(&mut t, gs_count);
        for &e in entries {
            push_i32(&mut t, e);
        }
        t
    };

    // 1. Valid GameSequences[2] = [0, 2] filters null and returns [2].
    let valid = build_pkg(prefix_to_gs(2, &[0, 2]));
    assert_eq!(decode_level_game_sequences(&valid, 1).unwrap(), vec![2]);

    // 2. Truncated tail right after URL.Protocol must fail cleanly (no silent synthetic fallback).
    let mut trunc_proto = Vec::new();
    push_i32(&mut trunc_proto, 1);
    push_i32(&mut trunc_proto, 0);
    push_fstr(&mut trunc_proto, "unreal");
    let err = decode_level_game_sequences(&build_pkg(trunc_proto), 1).unwrap_err();
    assert!(err.contains("URL.Host"), "{err}");

    // 3. Truncated mid-GameSequences[].
    let err = decode_level_game_sequences(&build_pkg(prefix_to_gs(3, &[2])), 1).unwrap_err();
    assert!(err.contains("GameSequences"), "{err}");

    // 4. Negative gs_count.
    let err = decode_level_game_sequences(&build_pkg(prefix_to_gs(-5, &[])), 1).unwrap_err();
    assert!(err.contains("negative count"), "{err}");

    // 5. Huge gs_count (byte count exceeds tail / overflow guard).
    let err = decode_level_game_sequences(&build_pkg(prefix_to_gs(i32::MAX, &[])), 1).unwrap_err();
    assert!(err.contains("GameSequences"), "{err}");

    // 6. Import reference (r < 0) rejected.
    let err = decode_level_game_sequences(&build_pkg(prefix_to_gs(1, &[-1])), 1).unwrap_err();
    assert!(err.contains("import reference"), "{err}");

    // 7. Out-of-bounds export index rejected.
    let err = decode_level_game_sequences(&build_pkg(prefix_to_gs(1, &[99])), 1).unwrap_err();
    assert!(err.contains("GameSequences entry (99)"), "{err}");
}
