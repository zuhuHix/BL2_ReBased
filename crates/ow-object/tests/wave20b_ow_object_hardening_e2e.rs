//! Wave 20B #2 adversarial hardening & `ParityMode::Off` edge-case tests for `ow-object`.
//!
//! Synthetic fixtures only (`AGENTS.md` rule 9). Verifies zero-panic handling on malformed offsets/sizes,
//! cyclic/deep class, struct, property, defaults, and resolver graphs, heap/layout bounds, and
//! `ParityMode::Off` vs `ParityMode::Reference` contract preservation.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use ow_core::ParityMode;
use ow_object::cdo::{class_default, default_export_in, instantiate_export, is_default_export};
use ow_object::class_body::{
    CLASS_INTERFACE, ClassBodyError, EX_END_OF_SCRIPT, MAX_COUNT, decode_class_body,
};
use ow_object::decode::{
    DecodeError, DecodeState, MAX_ARRAY_LENGTH, MAX_DEFAULTS_NESTING, MAX_STRUCT_DEPTH,
    ReferenceResolver, STRUCT_DEFAULTS_START, STRUCT_DEFAULTS_ZERO_WORD, ValueCx, to_value,
};
use ow_object::heap::{HeapError, ObjectSpace, Origin, Step};
use ow_object::ids::{ClassId, NameId, ObjRef, PropAddr, PropId, StructId};
use ow_object::layout::{AttrCompanions, LayoutError, PropKind, PropertyDecl};
use ow_object::prefix::PropertyPrefix;
use ow_object::reflect::{ClassKey, CodeIndex, DeclaredReadOnly, MAX_ENUM_COUNT, MAX_NESTING, ReflectError};
use ow_object::value::{DelegateValue, Value, same_value};
use ow_package::PackageId;
use ow_package::package::Package;
use ow_package::props::{PropEntry, PropValue};
use ow_package::reader::ReadError;
use ow_package::store::PackageStore;
use ow_package::testkit::reflect::{ClassBodySpec, Declarations, class_body};
use ow_package::testkit::{Export, PackageBuilder, ints};

static NEXT_TAG: AtomicUsize = AtomicUsize::new(0);

struct Tree(PathBuf);

impl Tree {
    fn new(label: &str) -> Self {
        let id = NEXT_TAG.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "ow-object-w20b-hardening-{}-{id}-{label}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap_or_default();
        Tree(dir)
    }

    fn write(&self, name: &str, bytes: &[u8]) {
        std::fs::write(self.0.join(name), bytes).expect("write synthetic package");
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct World {
    _tree: Tree,
    store: PackageStore,
    code: CodeIndex,
    space: ObjectSpace,
    state: DecodeState,
    core: PackageId,
}

impl World {
    fn open(label: &str, build: impl FnOnce(&mut Declarations)) -> Self {
        let mut d = Declarations::with_imports(&[
            "Class",
            "ScriptStruct",
            "Enum",
            "Function",
            "State",
            "IntProperty",
            "FloatProperty",
            "BoolProperty",
            "ByteProperty",
            "NameProperty",
            "StrProperty",
            "ObjectProperty",
            "ComponentProperty",
            "InterfaceProperty",
            "ClassProperty",
            "StructProperty",
            "ArrayProperty",
            "MapProperty",
            "DelegateProperty",
        ]);
        build(&mut d);
        let bytes = d.build();
        let tree = Tree::new(label);
        tree.write("Core.upk", &bytes);
        let mut store = PackageStore::open(tree.0.clone()).expect("open synthetic store");
        let mut code = CodeIndex::new();
        let core = code.package(&mut store, "Core").expect("load Core");
        World {
            _tree: tree,
            store,
            code,
            space: ObjectSpace::new(),
            state: DecodeState::new(),
            core,
        }
    }

    fn cx(&mut self, mode: ParityMode) -> ValueCx<'_> {
        ValueCx::new(
            &mut self.store,
            &mut self.code,
            &mut self.space,
            &mut self.state,
            mode,
        )
    }

    fn class(&mut self, name: &str) -> ClassKey {
        self.code
            .find_class(&mut self.store, &format!("Core.{name}"))
            .expect("find class")
    }

    fn export(&mut self, path: &str) -> i32 {
        let idx = self.code.find_export(&self.store, self.core, path);
        assert_ne!(idx, 0, "missing export {path}");
        idx
    }
}

fn tag_header(p: &mut PackageBuilder, name: &str, ty: &str, size: i32, index: i32) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(&p.fname(name, 0));
    b.extend_from_slice(&p.fname(ty, 0));
    b.extend_from_slice(&size.to_le_bytes());
    b.extend_from_slice(&index.to_le_bytes());
    b
}

fn tag_none(p: &mut PackageBuilder) -> Vec<u8> {
    p.fname("None", 0).to_vec()
}

fn tag_int(p: &mut PackageBuilder, name: &str, value: i32, index: i32) -> Vec<u8> {
    let mut b = tag_header(p, name, "IntProperty", 4, index);
    b.extend_from_slice(&value.to_le_bytes());
    b
}

fn tag_float(p: &mut PackageBuilder, name: &str, value: f32) -> Vec<u8> {
    let mut b = tag_header(p, name, "FloatProperty", 4, 0);
    b.extend_from_slice(&value.to_bits().to_le_bytes());
    b
}

fn tag_bool(p: &mut PackageBuilder, name: &str, value: bool) -> Vec<u8> {
    let mut b = tag_header(p, name, "BoolProperty", 0, 0);
    b.push(u8::from(value));
    b
}

fn tag_obj(p: &mut PackageBuilder, name: &str, reference: i32) -> Vec<u8> {
    let mut b = tag_header(p, name, "ObjectProperty", 4, 0);
    b.extend_from_slice(&reference.to_le_bytes());
    b
}

fn tag_byte_enum(
    p: &mut PackageBuilder,
    name: &str,
    enum_name: &str,
    value: &str,
    number: i32,
) -> Vec<u8> {
    let mut b = tag_header(p, name, "ByteProperty", 8, 0);
    b.extend_from_slice(&p.fname(enum_name, 0));
    b.extend_from_slice(&p.fname(value, number));
    b
}

fn tag_struct(p: &mut PackageBuilder, name: &str, struct_name: &str, payload: &[u8]) -> Vec<u8> {
    let mut b = tag_header(p, name, "StructProperty", payload.len() as i32, 0);
    b.extend_from_slice(&p.fname(struct_name, 0));
    b.extend_from_slice(payload);
    b
}

fn tag_array(p: &mut PackageBuilder, name: &str, count: i32, body: &[u8]) -> Vec<u8> {
    let mut b = tag_header(p, name, "ArrayProperty", 4 + body.len() as i32, 0);
    b.extend_from_slice(&count.to_le_bytes());
    b.extend_from_slice(body);
    b
}

fn prefix_4(tags: &[u8]) -> Vec<u8> {
    let mut b = ints(&[0]);
    b.extend_from_slice(tags);
    b
}

fn struct_payload(zero_word: u32, tags: &[u8]) -> Vec<u8> {
    let mut b = vec![0u8; STRUCT_DEFAULTS_START];
    b[STRUCT_DEFAULTS_ZERO_WORD..STRUCT_DEFAULTS_ZERO_WORD + 4]
        .copy_from_slice(&zero_word.to_le_bytes());
    b.extend_from_slice(tags);
    b
}

fn add_root_object(d: &mut Declarations) -> i32 {
    let body = class_body(&mut d.p, &ClassBodySpec::new(0, 1, 2));
    let obj = d.p.add_export(0, "Object", body);
    d.default_object(obj, "Object");
    obj
}

fn add_struct_export(d: &mut Declarations, outer: i32, super_: i32, name: &str, body: Vec<u8>) -> i32 {
    let mut e = Export::new(d.import("ScriptStruct"), name, body);
    e.outer = outer;
    e.super_ = super_;
    d.p.add_export_with(e)
}

// ---------------------------------------------------------------------------
// 1. Malformed offsets, sizes, headers, and overflow safety
// ---------------------------------------------------------------------------

#[test]
fn class_body_rejects_overflowing_and_malformed_exports() {
    let mut p = PackageBuilder::new_empty();
    let body = class_body(&mut p, &ClassBodySpec::new(0, 1, 2));
    let idx = p.add_export(0, "Object", body);
    let none = p.fname("None", 0).to_vec();
    p.add_export(idx, "Default__Object", [ints(&[0]), none].concat());
    let mut pkg = Package::from_decoded(PathBuf::new(), "Core".into(), p.build()).unwrap();

    // Negative offset / size and i32::MAX overflow.
    pkg.exports[0].offset = -5;
    assert_eq!(
        decode_class_body(&pkg, 1),
        Err(ClassBodyError::NegativeOffsetOrSize)
    );
    pkg.exports[0].offset = 0;
    pkg.exports[0].size = -1;
    assert_eq!(
        decode_class_body(&pkg, 1),
        Err(ClassBodyError::NegativeOffsetOrSize)
    );
    pkg.exports[0].offset = i32::MAX;
    pkg.exports[0].size = i32::MAX;
    assert!(decode_class_body(&pkg, 1).is_err());

    // Script without EndOfScript.
    let mut p2 = PackageBuilder::new_empty();
    let mut s = ClassBodySpec::new(0, 1, 2);
    s.script = vec![0x0b, 0x0b];
    let body2 = class_body(&mut p2, &s);
    p2.add_export(0, "BadScript", body2);
    let pkg2 = Package::from_decoded(PathBuf::new(), "Core".into(), p2.build()).unwrap();
    assert_eq!(
        decode_class_body(&pkg2, 1),
        Err(ClassBodyError::ScriptNotTerminated)
    );

    // Function map count past MAX_COUNT (offset 48 + 1 script byte = 49).
    let mut p3 = PackageBuilder::new_empty();
    let mut s3 = ClassBodySpec::new(0, 1, 2);
    s3.script = vec![EX_END_OF_SCRIPT];
    let mut body3 = class_body(&mut p3, &s3);
    body3[49..53].copy_from_slice(&(MAX_COUNT + 1).to_le_bytes());
    p3.add_export(0, "HugeCount", body3);
    let pkg3 = Package::from_decoded(PathBuf::new(), "Core".into(), p3.build()).unwrap();
    assert_eq!(
        decode_class_body(&pkg3, 1),
        Err(ClassBodyError::CountOutOfRange)
    );
    assert_eq!(decode_class_body(&pkg3, i32::MIN), Err(ClassBodyError::IndexOutOfRange));
    assert_eq!(decode_class_body(&pkg3, i32::MAX), Err(ClassBodyError::IndexOutOfRange));
}

#[test]
fn apply_tags_and_instantiate_reject_bad_prefixes_and_indices() {
    let mut w = World::open("bad_prefixes", |d| {
        let obj = add_root_object(d);
        let st_body = struct_payload(0, &tag_none(&mut d.p));
        let st = add_struct_export(d, obj, 0, "S", st_body);
        d.prop("Int", st, "X", 0);
        let holder = d.cls("Holder", obj);
        d.prop("Struct", holder, "SV", st);
        d.prop("Int", holder, "N", 0);
        let inst = prefix_4(&tag_none(&mut d.p));
        d.p.add_export(holder, "Inst", inst);
    });
    let holder = w.class("Holder");
    let inst = w.export("Inst");
    let core = w.core;
    let max_idx = w.store.get(core).exports.len() as i32;

    let mut cx = w.cx(ParityMode::Off);
    let cdo = class_default(&mut cx, holder).expect("cdo builds");
    assert_eq!(
        cx.apply_tags(cdo, holder, core, inst, 999),
        Err(DecodeError::PrefixOutsideExport)
    );
    assert_eq!(
        cx.apply_tags(cdo, holder, core, inst, 8),
        Err(DecodeError::PrefixOutsideExport)
    );
    assert_eq!(
        instantiate_export(&mut cx, core, 0, PropertyPrefix::Ordinary),
        Err(DecodeError::UnsupportedRequest)
    );
    assert_eq!(
        instantiate_export(&mut cx, core, -5, PropertyPrefix::Ordinary),
        Err(DecodeError::UnsupportedRequest)
    );
    assert!(instantiate_export(&mut cx, core, max_idx + 5, PropertyPrefix::Ordinary).is_err());
}

#[test]
fn reflect_read_property_and_read_enum_handle_malformed_headers_without_panic() {
    let mut w = World::open("malformed_props_enums", |d| {
        let obj = add_root_object(d);

        // Enum too short (< 16 bytes)
        let mut short_enum = Export::new(d.import("Enum"), "ShortEnum", vec![0u8; 8]);
        short_enum.outer = obj;
        let short_e = d.p.add_export_with(short_enum);
        let c1 = d.cls("ShortEnumHolder", obj);
        d.prop("Byte", c1, "E", short_e);

        // Enum with exact 16 bytes (no count word)
        let mut eq16_enum = Export::new(d.import("Enum"), "Eq16Enum", vec![0u8; 16]);
        eq16_enum.outer = obj;
        let eq16_e = d.p.add_export_with(eq16_enum);
        let c2 = d.cls("Eq16EnumHolder", obj);
        d.prop("Byte", c2, "E", eq16_e);

        // Enum with count > MAX_ENUM_COUNT
        let mut big_body = vec![0u8; 20];
        big_body[16..20].copy_from_slice(&(MAX_ENUM_COUNT + 1).to_le_bytes());
        let mut big_enum = Export::new(d.import("Enum"), "BigEnum", big_body);
        big_enum.outer = obj;
        let big_e = d.p.add_export_with(big_enum);
        let c3 = d.cls("BigEnumHolder", obj);
        d.prop("Byte", c3, "E", big_e);

        // Enum with trailing bytes
        let mut trail_body = vec![0u8; 21];
        trail_body[16..20].copy_from_slice(&0i32.to_le_bytes());
        let mut trail_enum = Export::new(d.import("Enum"), "TrailEnum", trail_body);
        trail_enum.outer = obj;
        let trail_e = d.p.add_export_with(trail_enum);
        let c4 = d.cls("TrailEnumHolder", obj);
        d.prop("Byte", c4, "E", trail_e);

        // Property with CPF_NET (0x20) and exact 40-byte header (no room for type ref at +42)
        let mut net_hdr = vec![0u8; 40];
        net_hdr[20..24].copy_from_slice(&0x20u32.to_le_bytes());
        let mut net_prop = Export::new(d.import("IntProperty"), "NetInt", net_hdr);
        net_prop.outer = obj;
        d.p.add_export_with(net_prop);

        // Property with size 39 (skipped as NotAProperty)
        let mut tiny_prop = Export::new(d.import("IntProperty"), "Tiny", vec![0u8; 39]);
        tiny_prop.outer = obj;
        d.p.add_export_with(tiny_prop);
    });

    for name in [
        "ShortEnumHolder",
        "Eq16EnumHolder",
        "BigEnumHolder",
        "TrailEnumHolder",
    ] {
        let key = w.class(name);
        let res = w
            .code
            .define_layout(&mut w.store, &mut w.space.names, &mut w.space.classes, key);
        assert!(res.is_err(), "{name} should fail: {res:?}");
    }
    let obj_export = w.export("Object");
    let decls = w
        .code
        .child_declarations(
            &mut w.store,
            &mut w.space.names,
            &mut w.space.classes,
            w.core,
            obj_export,
        )
        .expect("tiny property skipped and CPF_NET 40-byte header safe");
    assert_eq!(decls.len(), 1);
    assert_eq!(w.space.names.text(decls[0].name), "NetInt");
}

#[test]
fn apply_tags_rejects_negative_size_and_index_headers() {
    let mut w = World::open("bad_tag_headers", |d| {
        let obj = add_root_object(d);
        let c = d.cls("C", obj);
        d.prop("Int", c, "A", 0);

        let neg_size = prefix_4(&tag_header(&mut d.p, "A", "IntProperty", -1, 0));
        d.p.add_export(c, "NegSize", neg_size);

        let neg_idx = prefix_4(&tag_header(&mut d.p, "A", "IntProperty", 4, -1));
        d.p.add_export(c, "NegIndex", neg_idx);

        let huge_size = prefix_4(&tag_header(&mut d.p, "A", "IntProperty", i32::MAX, 0));
        d.p.add_export(c, "HugeSize", huge_size);
    });
    let c = w.class("C");
    let neg_size = w.export("NegSize");
    let neg_idx = w.export("NegIndex");
    let huge_size = w.export("HugeSize");
    let core = w.core;
    let mut cx = w.cx(ParityMode::Off);
    let cdo = class_default(&mut cx, c).expect("cdo");
    assert_eq!(
        cx.apply_tags(cdo, c, core, neg_size, 4),
        Err(DecodeError::NegativeSizeOrIndex)
    );
    assert_eq!(
        cx.apply_tags(cdo, c, core, neg_idx, 4),
        Err(DecodeError::NegativeSizeOrIndex)
    );
    assert_eq!(
        cx.apply_tags(cdo, c, core, huge_size, 4),
        Err(DecodeError::Read(ReadError::Truncated))
    );
}

// ---------------------------------------------------------------------------
// 2. Cyclic & depth guards across reflect, decode, cdo
// ---------------------------------------------------------------------------

#[test]
fn cyclic_class_super_and_self_super_terminate_cleanly() {
    let mut w = World::open("cyclic_classes", |d| {
        let _obj = add_root_object(d);
        let a_idx = d.p.next_export();
        let b_idx = a_idx + 1;

        let a_body = class_body(&mut d.p, &ClassBodySpec::new(b_idx, a_idx, b_idx + 1));
        let mut a = Export::new(0, "A", a_body);
        a.super_ = b_idx;
        let actual_a = d.p.add_export_with(a);
        assert_eq!(actual_a, a_idx);

        let b_body = class_body(&mut d.p, &ClassBodySpec::new(a_idx, b_idx, b_idx + 2));
        let mut b = Export::new(0, "B", b_body);
        b.super_ = a_idx;
        let actual_b = d.p.add_export_with(b);
        assert_eq!(actual_b, b_idx);

        d.default_object(a_idx, "A");
        d.default_object(b_idx, "B");

        let s_idx = d.p.next_export();
        let s_body = class_body(&mut d.p, &ClassBodySpec::new(s_idx, s_idx, s_idx + 1));
        let mut self_c = Export::new(0, "SelfSuper", s_body);
        self_c.super_ = s_idx;
        assert_eq!(d.p.add_export_with(self_c), s_idx);
        d.default_object(s_idx, "SelfSuper");

        d.real_class("IThing", 1, 1, 2 | CLASS_INTERFACE, &[], None);
    });

    let a = w.class("A");
    let b = w.class("B");
    let self_c = w.class("SelfSuper");
    let iface = w.class("IThing");

    assert_eq!(w.code.super_chain(a).count(), 5);
    assert!(w.code.is_child_of(a, b));
    assert!(w.code.is_child_of(b, a));
    assert_eq!(w.code.super_chain(self_c).count(), 5);
    assert!(w.code.resolved_interface_ancestry_incomplete(a).is_some());
    assert!(matches!(
        w.code.implements_declared_read_only(a, iface),
        Ok(DeclaredReadOnly::Unreadable(_))
    ));
    let err_a = w
        .code
        .define_layout(&mut w.store, &mut w.space.names, &mut w.space.classes, a)
        .unwrap_err();
    assert!(format!("{err_a:?}").contains("SuperCycle"), "{err_a:?}");
    let err_s = w
        .code
        .define_layout(&mut w.store, &mut w.space.names, &mut w.space.classes, self_c)
        .unwrap_err();
    assert!(format!("{err_s:?}").contains("SuperCycle"), "{err_s:?}");
}

#[test]
fn deep_class_super_chain_hits_max_nesting() {
    let total = MAX_NESTING + 10;
    let mut w = World::open("deep_classes", |d| {
        let mut prev = add_root_object(d);
        for i in 0..total {
            prev = d.cls(&format!("C{i}"), prev);
        }
    });
    let leaf_name = format!("Core.C{}", total - 1);
    let err = w.code.find_class(&mut w.store, &leaf_name).unwrap_err();
    assert!(matches!(err, ReflectError::TooDeep(MAX_NESTING)), "{err:?}");
}

#[test]
fn cyclic_struct_by_value_and_super_and_property_cycles_refused() {
    let mut w = World::open("cyclic_structs_props", |d| {
        let obj = add_root_object(d);

        // Self by-value struct: S { S Me; }
        let s_self = add_struct_export(d, obj, 0, "SelfVal", vec![]);
        d.prop("Struct", s_self, "Me", s_self);
        let c_self = d.cls("HoldSelf", obj);
        d.prop("Struct", c_self, "V", s_self);

        // Cyclic struct super: SA.super = SB, SB.super = SA
        let sa_idx = d.p.next_export();
        let sb_idx = sa_idx + 1;
        assert_eq!(add_struct_export(d, obj, sb_idx, "SA", vec![]), sa_idx);
        assert_eq!(add_struct_export(d, obj, sa_idx, "SB", vec![]), sb_idx);
        let c_sup = d.cls("HoldSup", obj);
        d.prop("Struct", c_sup, "V", sa_idx);

        // Self-referencing ArrayProperty
        let c_arr = d.cls("HoldArrCycle", obj);
        let arr_idx = d.p.next_export();
        let mut arr_hdr = vec![0u8; 44];
        arr_hdr[40..44].copy_from_slice(&arr_idx.to_le_bytes());
        let mut arr_exp = Export::new(d.import("ArrayProperty"), "Loop", arr_hdr);
        arr_exp.outer = c_arr;
        assert_eq!(d.p.add_export_with(arr_exp), arr_idx);
    });

    for name in ["HoldSelf", "HoldSup", "HoldArrCycle"] {
        let key = w.class(name);
        let err = w
            .code
            .define_layout(&mut w.store, &mut w.space.names, &mut w.space.classes, key)
            .unwrap_err();
        let text = format!("{err:?}");
        assert!(
            text.contains("StructCycle") || text.contains("PropertyCycle"),
            "{name}: {text}"
        );
    }
}

#[test]
fn cyclic_struct_defaults_in_off_mode_refused_without_hang() {
    let mut w = World::open("cyclic_struct_defaults", |d| {
        let obj = add_root_object(d);
        let sa = d.p.next_export();
        let sb = sa + 1;

        let none = tag_none(&mut d.p);
        let mut a_tags = tag_array(&mut d.p, "Items", 1, &none);
        a_tags.extend_from_slice(&none);
        assert_eq!(d.struct_("SA", Some(&a_tags)), sa);

        let mut b_tags = tag_array(&mut d.p, "Items", 1, &none);
        b_tags.extend_from_slice(&none);
        assert_eq!(d.struct_("SB", Some(&b_tags)), sb);

        d.array_of(sa, "Items", "Struct", sb);
        d.array_of(sb, "Items", "Struct", sa);

        let holder = d.cls("Holder", obj);
        d.prop("Struct", holder, "A", sa);
    });

    let holder = w.class("Holder");
    // Reference mode skips arrays in struct defaults, so defaults succeed cleanly.
    {
        let mut cx = w.cx(ParityMode::Reference);
        assert!(class_default(&mut cx, holder).is_ok());
    }
    // Off mode reads arrays in struct defaults and refuses the cycle cleanly.
    let mut state_off = DecodeState::new();
    let mut space_off = ObjectSpace::new();
    let mut code_off = CodeIndex::new();
    let mut store_off = PackageStore::open(w._tree.0.clone()).unwrap();
    let _core_off = code_off.package(&mut store_off, "Core").unwrap();
    let holder_off = code_off.find_class(&mut store_off, "Core.Holder").unwrap();
    let mut cx_off = ValueCx::new(
        &mut store_off,
        &mut code_off,
        &mut space_off,
        &mut state_off,
        ParityMode::Off,
    );
    let err = class_default(&mut cx_off, holder_off).unwrap_err();
    assert!(
        matches!(err, DecodeError::StructDefaultsCycle(_)),
        "expected StructDefaultsCycle, got {err:?}"
    );
}

#[test]
fn deep_struct_defaults_chain_hits_max_defaults_nesting_in_off_mode() {
    let chain = MAX_DEFAULTS_NESTING + 4;
    let mut w = World::open("deep_struct_defaults", |d| {
        let obj = add_root_object(d);
        let mut prev_s = 0i32;
        for i in 0..chain {
            let tags = if prev_s == 0 {
                tag_none(&mut d.p)
            } else {
                let none = tag_none(&mut d.p);
                let mut t = tag_array(&mut d.p, "Next", 1, &none);
                t.extend_from_slice(&none);
                t
            };
            let s = d.struct_(&format!("S{i}"), Some(&tags));
            if prev_s != 0 {
                d.array_of(s, "Next", "Struct", prev_s);
            }
            prev_s = s;
        }
        let holder = d.cls("Holder", obj);
        d.prop("Struct", holder, "Root", prev_s);
    });
    let holder = w.class("Holder");
    let mut cx = w.cx(ParityMode::Off);
    let err = class_default(&mut cx, holder).unwrap_err();
    assert_eq!(err, DecodeError::DefaultsTooDeep);
}

#[test]
fn deep_struct_tag_nesting_skips_inner_safely_in_to_value() {
    let mut w = World::open("deep_struct_tags", |d| {
        let obj = add_root_object(d);
        let node = d.struct_("Node", None);
        d.array_of(node, "Next", "Struct", node);
        d.prop("Int", node, "V", 0);
        let holder = d.cls("Holder", obj);
        d.prop("Struct", holder, "Root", node);
    });
    let holder = w.class("Holder");
    let core = w.core;
    let mut cx = w.cx(ParityMode::Off);
    let holder_id = cx.layout(holder).expect("layout Holder");
    let root_prop = cx.space.prop(holder_id, "Root").expect("Root prop");
    let decl = cx.space.classes.decl(root_prop).unwrap().clone();
    let PropKind::Struct(node_s) = decl.kind else {
        panic!("expected struct");
    };
    let mut tree = PropValue::Struct {
        ty: "Node".into(),
        start: 0,
        fields: vec![PropEntry::new("V", 0, PropValue::Int(1), None)],
    };
    for _ in 0..=(MAX_STRUCT_DEPTH + 4) {
        tree = PropValue::Struct {
            ty: "Node".into(),
            start: 0,
            fields: vec![PropEntry::new("Next", 0, PropValue::Array(vec![tree]), None)],
        };
    }
    let out = to_value(&tree, &decl, core, &mut cx).expect("deep struct skips inner cleanly");
    assert_eq!(out.as_struct().unwrap().ty, node_s);
}

struct DeepResolver {
    target_export: i32,
}

impl ReferenceResolver for DeepResolver {
    fn resolve(
        &self,
        cx: &mut ValueCx<'_>,
        package: PackageId,
        _reference: i32,
    ) -> Result<Option<ObjRef>, DecodeError> {
        let inst = instantiate_export(cx, package, self.target_export, PropertyPrefix::Ordinary)?;
        Ok(Some(inst.object))
    }
}

#[test]
fn resolver_budget_and_instantiation_cycle_guards() {
    let mut w = World::open("resolver_guards", |d| {
        let obj = add_root_object(d);
        let node = d.cls("Node", obj);
        d.prop("Object", node, "Ref", node);

        let a_ref = d.p.next_export();
        let b_ref = a_ref + 1;
        let mut a_tags = tag_obj(&mut d.p, "Ref", b_ref);
        a_tags.extend_from_slice(&tag_none(&mut d.p));
        assert_eq!(d.p.add_export(node, "A", prefix_4(&a_tags)), a_ref);

        let mut b_tags = tag_obj(&mut d.p, "Ref", a_ref);
        b_tags.extend_from_slice(&tag_none(&mut d.p));
        assert_eq!(d.p.add_export(node, "B", prefix_4(&b_tags)), b_ref);
    });
    let a_exp = w.export("A");
    let b_exp = w.export("B");
    let resolver = DeepResolver {
        target_export: b_exp,
    };

    // A -> B -> B (InstantiationCycle skipped cleanly).
    {
        let core = w.core;
        let mut cx = w.cx(ParityMode::Off).with_resolver(&resolver);
        let inst = instantiate_export(&mut cx, core, a_exp, PropertyPrefix::Ordinary)
            .expect("cycle skipped cleanly");
        assert!(cx.space.heap.contains(inst.object));
        assert!(
            cx.state
                .log
                .iter()
                .any(|l| l.contains("defaults: skipped Node.Ref")),
            "expected skip log: {:?}",
            cx.state.log
        );
    }

    // Tight resolve budget aborts whole load and rolls back allocated objects.
    let mut state = DecodeState::new();
    state.resolve_budget = 1;
    let mut space = ObjectSpace::new();
    let mut code = CodeIndex::new();
    let mut store = PackageStore::open(w._tree.0.clone()).unwrap();
    let core = code.package(&mut store, "Core").unwrap();
    let mut cx = ValueCx::new(&mut store, &mut code, &mut space, &mut state, ParityMode::Off)
        .with_resolver(&resolver);
    let err = instantiate_export(&mut cx, core, a_exp, PropertyPrefix::Ordinary).unwrap_err();
    assert_eq!(err, DecodeError::ResolveBudget(1));
    assert!(cx.space.heap.is_empty(), "aborted load must roll back heap");
}

// ---------------------------------------------------------------------------
// 3. Heap, layout, name table, and Value zero-panic checks
// ---------------------------------------------------------------------------

#[test]
fn heap_layout_and_names_edge_cases_never_panic() {
    let mut space = ObjectSpace::new();
    let n_none = space.names.intern("NONE");
    assert_eq!(n_none, NameId::NONE);
    assert_eq!(space.names.get(NameId::NONE).as_deref(), Some("None"));
    assert_eq!(space.names.intern("").index(), 1);
    assert_eq!(space.names.intern("Foo_0").number(), 1);
    assert_eq!(space.names.intern("Foo_01").number(), 0);
    assert_eq!(space.names.intern("Foo_2147483647").number(), 0);
    assert_eq!(space.names.intern("Foo_99999999999").number(), 0);
    assert_eq!(
        space.names.intern_number("Foo", u32::MAX),
        space.names.intern("Foo_4294967294")
    );

    // Invalid paths, bad array_dim, duplicate names, unknown supers.
    assert!(matches!(
        space.classes.define("", None, vec![]),
        Err(LayoutError::BadPath { .. })
    ));
    let x_name = space.names.intern("X");
    assert!(matches!(
        space.classes.define(
            "T.ZeroDim",
            None,
            vec![PropertyDecl::new(x_name, PropKind::Int).with_array_dim(0)]
        ),
        Err(LayoutError::BadArrayDim { dim: 0, .. })
    ));
    assert!(matches!(
        space.classes.define(
            "T.NegDim",
            None,
            vec![PropertyDecl::new(x_name, PropKind::Int).with_array_dim(-3)]
        ),
        Err(LayoutError::BadArrayDim { dim: -3, .. })
    ));
    let x_lower = space.names.intern("x");
    assert!(matches!(
        space.classes.define(
            "T.Dup",
            None,
            vec![
                PropertyDecl::new(x_name, PropKind::Int),
                PropertyDecl::new(x_lower, PropKind::Float)
            ]
        ),
        Err(LayoutError::DuplicateName { .. })
    ));

    // Struct, array, static array, map, and write_in bounds.
    let s_id = space
        .classes
        .define_struct(
            "T.Pair",
            None,
            vec![
                PropertyDecl::new(x_name, PropKind::Int),
                PropertyDecl::new(space.names.intern("Arr"), PropKind::Int).with_array_dim(2),
            ],
        )
        .unwrap();
    let cls = space
        .classes
        .define(
            "T.Obj",
            None,
            vec![
                PropertyDecl::new(space.names.intern("P"), PropKind::Struct(s_id)),
                PropertyDecl::new(
                    space.names.intern("List"),
                    PropKind::Array(Box::new(PropKind::Int)),
                ),
                PropertyDecl::new(
                    space.names.intern("M"),
                    PropKind::Map {
                        key: None,
                        value: None,
                    },
                ),
            ],
        )
        .unwrap();
    let o = space.alloc(cls, "O", None, Origin::Runtime).unwrap();
    let p_prop = space.prop(cls, "P").unwrap();
    let l_prop = space.prop(cls, "List").unwrap();

    // Out-of-bounds resolve (including u32::MAX index).
    assert!(matches!(
        space.classes.resolve(cls, PropAddr::element(p_prop, u32::MAX)),
        Err(LayoutError::IndexOutOfRange { .. })
    ));
    assert!(matches!(
        space.classes.resolve(
            cls,
            PropAddr::scalar(PropId {
                slot: u32::MAX,
                declared_in: cls
            })
        ),
        Err(LayoutError::NotAProperty(_))
    ));
    assert!(!space.classes.is_child_of(ClassId::new(999), cls));
    assert_eq!(space.classes.prop(ClassId::new(999), x_name), None);
    assert!(space.classes.props(ClassId::new(999)).is_err());

    // write_in edge paths.
    assert!(matches!(
        space.write_in(o, l_prop.into(), &[Step::Element(0)], Value::Int(1)),
        Err(HeapError::BadPath { at: 0, .. })
    ));
    assert!(matches!(
        space.write_in(o, l_prop.into(), &[Step::Field(0)], Value::Int(1)),
        Err(HeapError::BadPath { at: 0, .. })
    ));
    assert!(matches!(
        space.write_in(o, p_prop.into(), &[Step::Field(u32::MAX)], Value::Int(1)),
        Err(HeapError::BadPath { at: 0, .. })
    ));
    assert!(matches!(
        space.write_in(o, p_prop.into(), &[Step::Element(0)], Value::Int(1)),
        Err(HeapError::BadPath { at: 0, .. })
    ));

    // check_value with wrong struct field counts & wrong struct type.
    assert!(matches!(
        space.write(o, p_prop.into(), Value::structure(s_id, vec![Value::Int(1)])),
        Err(HeapError::WrongFieldCount { .. })
    ));
    assert!(matches!(
        space.write(o, p_prop.into(), Value::structure(StructId::new(99), vec![])),
        Err(HeapError::WrongStruct { .. })
    ));

    // free / free_many edge cases.
    assert_eq!(space.free_many(&[o, o]).unwrap_err(), HeapError::FreedTwice(o));
    space.free(o).unwrap();
    assert_eq!(space.free(o).unwrap_err(), HeapError::Stale(o));
    assert!(space.free_many(&[]).unwrap().is_empty());

    // Bad attribute companions leave class declared-only.
    let val_p = PropertyDecl::new(space.names.intern("Val"), PropKind::FloatAttribute)
        .with_flags(PropertyDecl::STACK_ATTRIBUTE)
        .with_attr(AttrCompanions {
            value: PropId {
                slot: 0,
                declared_in: ClassId::new(1),
            },
            base: PropId {
                slot: 1,
                declared_in: ClassId::new(1),
            },
            stack: PropId {
                slot: 2,
                declared_in: ClassId::new(1),
            },
        });
    assert!(matches!(
        space.classes.define("T.BadAttr", None, vec![val_p]),
        Err(LayoutError::BadAttribute { .. })
    ));
    let bad_attr_id = space.classes.by_path("T.BadAttr").unwrap();
    assert!(!space.classes.layout(bad_attr_id).is_defined());

    // Value equality and truth edge cases.
    assert!(!same_value(&Value::Float(f32::NAN), &Value::Float(f32::NAN)));
    assert!(same_value(&Value::Float(-0.0), &Value::Float(0.0)));
    assert!(Value::Float(f32::NAN).truth(&space.names));
    assert!(!Value::Float(-0.0).truth(&space.names));
    assert!(same_value(&Value::None, &Value::Class(None)));
    assert!(same_value(&Value::Class(None), &Value::Object(None)));
    assert!(same_value(
        &Value::Delegate(Some(DelegateValue {
            object: None,
            function: NameId::NONE
        })),
        &Value::Delegate(Some(DelegateValue {
            object: None,
            function: NameId::NONE
        }))
    ));
}

// ---------------------------------------------------------------------------
// 4. ParityMode::Off vs ParityMode::Reference & taint propagation
// ---------------------------------------------------------------------------

#[test]
fn off_vs_reference_enum_widths_missing_values_and_taint_propagation() {
    let mut w = World::open("off_vs_ref_enums", |d| {
        let obj = add_root_object(d);
        let en = d.enum_(obj, "EMode", &["EM_Zero", "EM_One", "EM_Two"]);
        let c = d.cls("Holder", obj);
        d.prop("Byte", c, "Mode", en);
        d.array_of(c, "Modes", "Byte", en);
        d.array_of(c, "Flags", "Bool", 0);
        let st_body = struct_payload(0, &tag_none(&mut d.p));
        let st = add_struct_export(d, obj, 0, "Pair", st_body);
        d.prop("Byte", st, "Mode", en);
        d.prop("Struct", c, "Inner", st);

        // Missing enum value
        let mut miss = tag_byte_enum(&mut d.p, "Mode", "EMode", "EM_Missing", 0);
        miss.extend_from_slice(&tag_none(&mut d.p));
        d.p.add_export(c, "Miss", prefix_4(&miss));

        // Enum array with 8-byte name elements (Off decodes; Reference expects 1 byte and skips)
        let mut elems = d.p.fname("EM_Two", 0).to_vec();
        elems.extend_from_slice(&d.p.fname("EM_One", 0));
        let mut arr_t = tag_array(&mut d.p, "Modes", 2, &elems);
        arr_t.extend_from_slice(&tag_none(&mut d.p));
        d.p.add_export(c, "ArrEnum", prefix_4(&arr_t));

        // Bool array with 1-byte elements (Off decodes; Reference expects 4 bytes and skips)
        let mut bool_t = tag_array(&mut d.p, "Flags", 3, &[1, 0, 1]);
        bool_t.extend_from_slice(&tag_none(&mut d.p));
        d.p.add_export(c, "ArrBool", prefix_4(&bool_t));

        // Nested struct with skipped enum field -> taint propagates in Off
        let mut inner_body = tag_byte_enum(&mut d.p, "Mode", "EMode", "EM_Missing", 0);
        inner_body.extend_from_slice(&tag_none(&mut d.p));
        let mut nested_t = tag_struct(&mut d.p, "Inner", "Pair", &inner_body);
        nested_t.extend_from_slice(&tag_none(&mut d.p));
        d.p.add_export(c, "NestedSkip", prefix_4(&nested_t));
    });

    let miss = w.export("Miss");
    let arr_enum = w.export("ArrEnum");
    let arr_bool = w.export("ArrBool");
    let nested_skip = w.export("NestedSkip");

    // Reference mode: missing enum -> 0, 8-byte enum array & 1-byte bool array skipped.
    {
        let core = w.core;
        let mut cx = w.cx(ParityMode::Reference);
        let inst_miss = instantiate_export(&mut cx, core, miss, PropertyPrefix::Ordinary).unwrap();
        let mode_p = cx
            .space
            .prop(cx.space.heap.get(inst_miss.object).unwrap().class, "Mode")
            .unwrap();
        assert_eq!(
            cx.space.read(inst_miss.object, mode_p.into()).unwrap(),
            &Value::Byte(0)
        );

        let inst_ae =
            instantiate_export(&mut cx, core, arr_enum, PropertyPrefix::Ordinary).unwrap();
        let modes_p = cx
            .space
            .prop(cx.space.heap.get(inst_ae.object).unwrap().class, "Modes")
            .unwrap();
        assert_eq!(
            cx.space.read(inst_ae.object, modes_p.into()).unwrap(),
            &Value::array(vec![])
        );
        assert!(cx.state.log.iter().any(|l| l.contains("Holder.Modes")));

        let inst_ab =
            instantiate_export(&mut cx, core, arr_bool, PropertyPrefix::Ordinary).unwrap();
        let flags_p = cx
            .space
            .prop(cx.space.heap.get(inst_ab.object).unwrap().class, "Flags")
            .unwrap();
        assert_eq!(
            cx.space.read(inst_ab.object, flags_p.into()).unwrap(),
            &Value::array(vec![])
        );
    }

    // Off mode: missing enum skipped + tainted, enum/bool arrays decoded cleanly, nested skip tainted.
    let mut store = PackageStore::open(w._tree.0.clone()).unwrap();
    let mut code = CodeIndex::new();
    let core = code.package(&mut store, "Core").unwrap();
    let mut space = ObjectSpace::new();
    let mut state = DecodeState::new();
    let mut cx = ValueCx::new(&mut store, &mut code, &mut space, &mut state, ParityMode::Off);

    let inst_miss = instantiate_export(&mut cx, core, miss, PropertyPrefix::Ordinary).unwrap();
    let mode_p = cx
        .space
        .prop(cx.space.heap.get(inst_miss.object).unwrap().class, "Mode")
        .unwrap();
    assert!(cx.state.prop_taints.contains(&(inst_miss.object, mode_p, true)));

    let inst_ae = instantiate_export(&mut cx, core, arr_enum, PropertyPrefix::Ordinary).unwrap();
    let modes_p = cx
        .space
        .prop(cx.space.heap.get(inst_ae.object).unwrap().class, "Modes")
        .unwrap();
    assert_eq!(
        cx.space.read(inst_ae.object, modes_p.into()).unwrap(),
        &Value::array(vec![Value::Byte(2), Value::Byte(1)])
    );
    assert!(cx.state.prop_taints.contains(&(inst_ae.object, modes_p, false)));

    let inst_ab = instantiate_export(&mut cx, core, arr_bool, PropertyPrefix::Ordinary).unwrap();
    let flags_p = cx
        .space
        .prop(cx.space.heap.get(inst_ab.object).unwrap().class, "Flags")
        .unwrap();
    assert_eq!(
        cx.space.read(inst_ab.object, flags_p.into()).unwrap(),
        &Value::array(vec![Value::Bool(true), Value::Bool(false), Value::Bool(true)])
    );

    let inst_ns =
        instantiate_export(&mut cx, core, nested_skip, PropertyPrefix::Ordinary).unwrap();
    let inner_p = cx
        .space
        .prop(cx.space.heap.get(inst_ns.object).unwrap().class, "Inner")
        .unwrap();
    assert!(
        cx.state.prop_taints.contains(&(inst_ns.object, inner_p, true)),
        "nested field skip must taint parent property in Off mode"
    );
}

#[test]
fn load_discarded_and_to_value_and_default_export_helpers() {
    let mut w = World::open("misc_edge_cases", |d| {
        let obj = add_root_object(d);
        let st_body = struct_payload(0, &tag_none(&mut d.p));
        let st = add_struct_export(d, obj, 0, "Vec3", st_body);
        d.prop("Float", st, "X", 0);
        d.prop("Float", st, "Y", 0);
        let c = d.cls("C", obj);
        d.default_object(c, "C");
        d.prop("Struct", c, "V", st);
        d.prop("Int", c, "A", 0);
        d.prop("Bool", c, "F", 0);
        let mut t = tag_float(&mut d.p, "X", 3.5);
        t.extend_from_slice(&tag_bool(&mut d.p, "F", true));
        t.extend_from_slice(&tag_int(&mut d.p, "A", 7, 5)); // index past static array
        t.extend_from_slice(&tag_none(&mut d.p));
        d.p.add_export(c, "Inst", prefix_4(&t));
    });

    let c = w.class("C");
    let exports = &w.store.get(w.core).exports;
    let c_export = w.code.class(c).export;
    assert_eq!(
        default_export_in(exports, c_export, "Default__C"),
        Some(c_export + 1)
    );
    assert!(is_default_export(
        &exports[c_export as usize],
        c_export,
        "Default__C"
    ));

    // load_discarded frees everything it allocated.
    let core = w.core;
    let mut cx = w.cx(ParityMode::Off);
    let before = cx.space.heap.len();
    let res = cx.load_discarded(|cx| class_default(cx, c));
    assert!(res.is_ok());
    assert_eq!(cx.space.heap.len(), before);
    assert!(cx.state.class_default(c).is_none());

    // to_value rejects oversized array and kind mismatches.
    let arr_decl = PropertyDecl::new(
        cx.space.names.intern("Big"),
        PropKind::Array(Box::new(PropKind::Int)),
    );
    let big = PropValue::Array(vec![PropValue::Int(0); MAX_ARRAY_LENGTH as usize + 1]);
    assert_eq!(
        to_value(&big, &arr_decl, core, &mut cx),
        Err(DecodeError::InvalidArrayLength)
    );
    let int_decl = PropertyDecl::new(cx.space.names.intern("I"), PropKind::Int);
    assert!(matches!(
        to_value(&PropValue::Bool(true), &int_decl, core, &mut cx),
        Err(DecodeError::KindMismatch { .. })
    ));
}
