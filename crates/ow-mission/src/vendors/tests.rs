//! Tests of the vending-machine reading and rules on an invented map (AGENTS.md rule 9: every path, class use and
//! number is invented; the class and property names are the vocabulary the reading follows).

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_core::{DetMap, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_package::testkit::{PackageBuilder, ints};

use super::*;

// ---- an invented package builder (exports are outermost objects holding the dotted path in their name) ----------

#[derive(Clone)]
pub(crate) enum V {
    Bool(bool),
    Int(i32),
    Float(f32),
    Name(&'static str),
    Ref(&'static str),
    Enum(&'static str, &'static str),
    Struct(&'static str, Vec<(&'static str, V)>),
    Array(Vec<V>),
}

pub(crate) type Fields = Vec<(&'static str, V)>;

#[derive(Default)]
pub(crate) struct Syn {
    exports: Vec<(&'static str, &'static str, Fields)>,
    /// Per export: the bytes before its tags (default: the 4-byte net index) and the bytes after them.
    frames: Vec<(Vec<u8>, Vec<u8>)>,
    imports: Vec<(String, i32)>,
}

impl Syn {
    pub(crate) fn add(&mut self, path: &'static str, class: &'static str, fields: Fields) {
        self.add_framed(path, class, fields, ints(&[0]), Vec::new());
    }

    /// [`Syn::add`] with `prefix` before the tags and `tail` after them (invented bytes).
    pub(crate) fn add_framed(
        &mut self,
        path: &'static str,
        class: &'static str,
        fields: Fields,
        prefix: Vec<u8>,
        tail: Vec<u8>,
    ) {
        self.exports.push((path, class, fields));
        self.frames.push((prefix, tail));
    }

    fn import(&mut self, b: &mut PackageBuilder, class: &str, outer: i32, name: &str) -> i32 {
        let key = format!("{class}/{outer}/{name}");
        if let Some((_, r)) = self.imports.iter().find(|(k, _)| *k == key) {
            return *r;
        }
        let r = b.add_import("Core", class, outer, name);
        self.imports.push((key, r));
        r
    }

    pub(crate) fn build(mut self) -> Vec<u8> {
        let mut b = PackageBuilder::new_empty();
        b.name("None");
        let classes: Vec<(&str, &str)> = self.exports.iter().map(|(p, c, _)| (*p, *c)).collect();
        let mut indices = Vec::new();
        for (path, class) in classes {
            let (package, name) = class.split_once('.').unwrap();
            let outer = self.import(&mut b, "Package", 0, package);
            let class_ref = self.import(&mut b, "Class", outer, name);
            indices.push(b.add_export(class_ref, path, Vec::new()));
        }
        let all: Vec<Fields> = self.exports.iter().map(|(_, _, f)| f.clone()).collect();
        for (i, fields) in all.iter().enumerate() {
            let (prefix, tail) = self.frames[i].clone();
            let mut payload = prefix;
            payload.extend(self.body(&mut b, fields));
            payload.extend(tail);
            b.set_payload(indices[i], payload);
        }
        b.build()
    }

    fn reference(&mut self, b: &mut PackageBuilder, path: &'static str) -> i32 {
        match self.exports.iter().position(|(q, _, _)| *q == path) {
            Some(i) => i32::try_from(i).unwrap() + 1,
            None => self.import(b, "Object", 0, path),
        }
    }

    fn value(&mut self, b: &mut PackageBuilder, name: &str, v: &V) -> Vec<u8> {
        match v {
            V::Bool(x) => b.bool_tag(name, *x),
            V::Int(x) => b.int_tag(name, *x),
            V::Float(x) => b.float_tag(name, *x),
            V::Name(s) => b.name_tag(name, s),
            V::Ref(p) => {
                let r = self.reference(b, p);
                b.object_tag(name, r)
            }
            V::Enum(e, value) => b.enum_tag(name, e, value),
            V::Struct(s, fields) => {
                let body = self.body(b, fields);
                b.struct_tag(name, s, &body)
            }
            V::Array(items) => {
                let mut data = Vec::new();
                for item in items {
                    match item {
                        V::Struct(_, fields) => data.extend(self.body(b, fields)),
                        V::Ref(p) => {
                            let r = self.reference(b, p);
                            data.extend(ints(&[r]));
                        }
                        _ => panic!("fixture arrays hold structs or references"),
                    }
                }
                b.array_tag(name, i32::try_from(items.len()).unwrap(), &data)
            }
        }
    }

    fn body(&mut self, b: &mut PackageBuilder, fields: &[(&'static str, V)]) -> Vec<u8> {
        let mut out = Vec::new();
        for (n, v) in fields {
            out.extend(self.value(b, n, v));
        }
        out.extend(b.none());
        out
    }
}

fn konst(x: f32) -> V {
    V::Struct("AttributeInitializationData", vec![
        ("BaseValueConstant", V::Float(x)),
        ("BaseValueScaleConstant", V::Float(1.0)),
    ])
}

fn balanced(field: &'static str, path: &'static str, w: f32) -> V {
    V::Struct("BalancedInventoryData", vec![(field, V::Ref(path)), ("Probability", konst(w))])
}

fn config(name: &'static str, pool: &'static str, p: f32) -> V {
    V::Struct("LootConfigurationData", vec![
        ("ConfigurationName", V::Name(name)),
        (
            "ItemAttachments",
            V::Array(vec![V::Struct("LootAttachmentData", vec![
                ("ItemPool", V::Ref(pool)),
                ("PoolProbability", konst(p)),
            ])]),
        ),
    ])
}

pub(crate) const POINT: &str = "WillowGame.WillowPopulationOpportunityPoint";
const POOL: &str = "WillowGame.ItemPoolDefinition";
const GUN: &str = "WillowGame.WeaponBalanceDefinition";

/// The map package: a weapons shop point, a point that is no shop, a shop point without a factory, the streaming
/// object naming the side level, and the shops' data.
pub(crate) fn map() -> Vec<u8> {
    map_with(Syn::default())
}

/// [`map`] with the exports of `s` first.
pub(crate) fn map_with(mut s: Syn) -> Vec<u8> {
    s.add("TheWorld.PersistentLevel.WillowPopulationOpportunityPoint_0", POINT, vec![(
        "PopulationDef",
        V::Ref("GD_Population_Shopping.VendingMachine.Pop_Guns"),
    )]);
    s.add("TheWorld.PersistentLevel.WillowPopulationOpportunityPoint_1", POINT, vec![(
        "PopulationDef",
        V::Ref("GD_Population_Treasure.Pop_Box"),
    )]);
    s.add("TheWorld.PersistentLevel.WillowPopulationOpportunityPoint_2", POINT, vec![(
        "PopulationDef",
        V::Ref("GD_Population_Shopping.VendingMachine.Pop_Broken"),
    )]);
    s.add("TheWorld.PersistentLevel.LevelStreamingKismet_0", "Engine.LevelStreamingKismet", vec![(
        "PackageName",
        V::Name("Toy_Side"),
    )]);
    s.add("GD_Population_Shopping.VendingMachine.Pop_Guns", "WillowGame.WillowPopulationDefinition", vec![]);
    s.add(
        "GD_Population_Shopping.VendingMachine.Pop_Guns.Factory",
        "WillowGame.PopulationFactoryVendingMachine",
        vec![("ObjectBalanceDefinition", V::Ref("Bal.Guns")), ("CommerceMarkup", konst(1.5))],
    );
    s.add("GD_Population_Shopping.VendingMachine.Pop_Broken", "WillowGame.WillowPopulationDefinition", vec![]);
    s.add("GD_Population_Shopping.VendingMachine.Pop_Meds", "WillowGame.WillowPopulationDefinition", vec![]);
    s.add(
        "GD_Population_Shopping.VendingMachine.Pop_Meds.Factory",
        "WillowGame.PopulationFactoryVendingMachine",
        vec![
            ("ShopType", V::Enum("EShopType", "SType_Health")),
            ("ObjectBalanceDefinition", V::Ref("Bal.Meds")),
        ],
    );
    s.add("Bal.Guns", "WillowGame.InteractiveObjectBalanceDefinition", vec![(
        "DefaultLoot",
        V::Array(vec![config("Inventory", "Pool.Stock", 1.0), config("FeaturedItem", "Pool.Featured", 0.5)]),
    )]);
    s.add("Bal.Meds", "WillowGame.InteractiveObjectBalanceDefinition", vec![(
        "DefaultLoot",
        V::Array(vec![config("Inventory", "Pool.Missing", 1.0)]),
    )]);
    s.add("Pool.Stock", POOL, vec![
        ("Quantity", konst(2.0)),
        (
            "BalancedItems",
            V::Array(vec![
                balanced("InvBalanceDefinition", "Bal.A", 3.0),
                balanced("InvBalanceDefinition", "Bal.B", 1.0),
                balanced("ItmPoolDefinition", "Pool.Sub", 4.0),
            ]),
        ),
    ]);
    s.add("Pool.Sub", POOL, vec![(
        "BalancedItems",
        V::Array(vec![balanced("InvBalanceDefinition", "Bal.A", 1.0)]),
    )]);
    s.add("Pool.Featured", POOL, vec![(
        "BalancedItems",
        V::Array(vec![balanced("InvBalanceDefinition", "Bal.C", 1.0)]),
    )]);
    for b in ["Bal.A", "Bal.B", "Bal.C"] {
        s.add(b, GUN, vec![]);
    }
    s.build()
}

/// The side level: one health shop point whose data is in the map package.
fn side() -> Vec<u8> {
    let mut s = Syn::default();
    s.add("TheWorld.PersistentLevel.WillowPopulationOpportunityPoint_0", POINT, vec![(
        "PopulationDef",
        V::Ref("GD_Population_Shopping.VendingMachine.Pop_Meds"),
    )]);
    s.build()
}

fn willow_game() -> Vec<u8> {
    let mut s = Syn::default();
    s.add("Default__GlobalsDefinition", "WillowGame.GlobalsDefinition", vec![(
        "MinutesBetweenShopResets",
        V::Float(12.5),
    )]);
    s.build()
}

fn startup() -> Vec<u8> {
    let mut s = Syn::default();
    s.add("Toy.Startup", "Core.Object", vec![]);
    s.build()
}

static NEXT: AtomicU32 = AtomicU32::new(0);

pub(crate) struct Map {
    pub(crate) view: MapView,
    dir: PathBuf,
}

impl Drop for Map {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The view of the map `Toy_P` over the invented `map` package (and the side level, `WillowGame.upk` and
/// `Startup.upk` of this file), in `mode`.
pub(crate) fn open_map(mode: ParityMode, map: Vec<u8>) -> Map {
    let dir = std::env::temp_dir().join(format!(
        "ow-mission-vendors-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let files = [
        ("WillowGame/CookedPCConsole/Toy_P.upk", map),
        ("WillowGame/CookedPCConsole/Toy_Side.upk", side()),
        ("WillowGame/CookedPCConsole/WillowGame.upk", willow_game()),
        ("WillowGame/CookedPCConsole/Startup.upk", startup()),
    ];
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (*n, b.as_slice())).collect();
    let mut defs = DefStore::from_synthetic(&dir, &refs, IdentityPolicy::FirstInScanOrder, mode).unwrap();
    let census = defs.census().unwrap();
    let root = defs.packages().root().to_path_buf();
    let view = MapView::open_for_mode(&census, &root, "Toy_P", mode).unwrap();
    Map { view, dir }
}

fn open(mode: ParityMode) -> Map {
    open_map(mode, map())
}

fn machines(map: &Map) -> Vec<(usize, MachineRead)> {
    map.view.machines()
}

// ---- tests -------------------------------------------------------------------------------------------------------

#[test]
fn the_shop_kind_follows_the_factory_class_and_shop_type() {
    let f = "WillowGame.PopulationFactoryVendingMachine";
    assert_eq!(shop_kind(f, None), Ok(ShopKind::Weapons));
    assert_eq!(shop_kind(f, Some("SType_Items")), Ok(ShopKind::Items));
    assert_eq!(shop_kind(f, Some("SType_Health")), Ok(ShopKind::Health));
    assert!(shop_kind(f, Some("SType_Other")).is_err());
    assert_eq!(shop_kind("WillowGame.PopulationFactoryBlackMarket", None), Ok(ShopKind::BlackMarket));
    assert!(shop_kind("WillowGame.PopulationFactoryBalancedAIPawn", None).is_err());
}

#[test]
fn the_map_lists_its_streamed_levels_and_its_shop_points_only() {
    let map = open(ParityMode::Off);
    let names: Vec<&str> = map.view.levels.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, ["Toy_P", "Toy_Side"]);
    let found = machines(&map);
    assert_eq!(found.len(), 3, "two shops and one broken shop point; the treasure point is no shop");
    let MachineRead::Machine(guns) = &found[0].1 else { panic!("{:?}", found[0]) };
    assert_eq!(guns.id, "Toy_P:WillowPopulationOpportunityPoint_0");
    assert_eq!(guns.kind, ShopKind::Weapons);
    assert_eq!(guns.balance, "Bal.Guns");
    assert_eq!(guns.inventory.len(), 1);
    assert_eq!(guns.inventory[0].pool, "Pool.Stock");
    assert_eq!(guns.featured[0].pool, "Pool.Featured");
    assert!(guns.markup.is_some());
    assert!(guns.featured_markup.is_none());
    assert!(matches!(&found[1].1, MachineRead::Skipped(r) if r.contains("no population factory")));
    let MachineRead::Machine(meds) = &found[2].1 else { panic!("{:?}", found[2]) };
    assert_eq!((found[2].0, meds.kind), (1, ShopKind::Health));
    assert_eq!(meds.id, "Toy_Side:WillowPopulationOpportunityPoint_0");
}

#[test]
fn the_reference_listing_flattens_each_pool_as_the_tool_does() {
    let map = open(ParityMode::Reference);
    let found = machines(&map);
    let MachineRead::Machine(guns) = &found[0].1 else { panic!() };
    let pools = &map.view.levels[0].pools;
    let mut values = map.view.values(0).unwrap();
    let rows = listing(pools, &mut values, &guns.inventory, 8, ParityMode::Reference).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].probability.map(PyNum::f), Some(1.0));
    // Two draws: Bal.A 2 x 3/8 directly plus 2 x 4/8 through the sub-pool, Bal.B 2 x 1/8; largest first.
    let got: Vec<(&str, f64, &str)> =
        rows[0].items.iter().map(|l| (l.balance.as_str(), l.weight, l.class.as_str())).collect();
    assert_eq!(got, [("Bal.A", 1.75, "WeaponBalanceDefinition"), ("Bal.B", 0.25, "WeaponBalanceDefinition")]);
    assert!(rows[0].unresolved.is_empty(), "{:?}", rows[0].unresolved);
    let featured = listing(pools, &mut values, &guns.featured, 8, ParityMode::Reference).unwrap();
    assert_eq!(featured[0].probability.map(PyNum::f), Some(0.5));
    assert_eq!(featured[0].items.len(), 1);
}

#[test]
fn a_pool_no_package_holds_lists_nothing_and_says_so() {
    let map = open(ParityMode::Reference);
    let found = machines(&map);
    let MachineRead::Machine(meds) = &found[2].1 else { panic!() };
    let level = found[2].0;
    let mut values = map.view.values(level).unwrap();
    let rows =
        listing(&map.view.levels[level].pools, &mut values, &meds.inventory, 8, ParityMode::Reference).unwrap();
    assert!(rows[0].items.is_empty());
    assert_eq!(rows[0].unresolved, ["pool not found in the packages"]);
}

#[test]
fn the_listing_is_the_tools_reading_and_off_mode_refuses_it() {
    let map = open(ParityMode::Off);
    let found = machines(&map);
    let MachineRead::Machine(guns) = &found[0].1 else { panic!() };
    let mut values = map.view.values(0).unwrap();
    let e = listing(&map.view.levels[0].pools, &mut values, &guns.inventory, 8, ParityMode::Off).unwrap_err();
    assert!(matches!(e, VendorError::WrongMode { .. }), "{e:?}");
}

#[test]
fn generate_inventory_runs_two_phase_attachment_roll_with_cap_filter_and_featured_override() {
    use ow_attr::api::{AttrError, AttrWorld, EvalCx, GlobalSlots, WorldParts};
    use ow_attr::registry::AttributeSystem;
    use ow_balance::types::{AwesomeLevel, BalanceSnapshot, ExpLevel, GameStage, LevelCapUpgrades, OpLevel, PlayerCount, Playthrough};
    use ow_core::rand::{CrtRand, CrtStream, Rand15};
    use ow_items::merge::RollData;
    use ow_items::registry::build_from_census;
    use ow_items::roll::{RollCx, RollWorld};
    use ow_object::heap::ObjectSpace;

    struct DummyWorld {
        space: ObjectSpace,
        slots: GlobalSlots,
    }
    impl AttrWorld for DummyWorld {
        fn parts(&mut self) -> WorldParts<'_> {
            WorldParts::new(&mut self.space, None)
        }
        fn globals(&mut self) -> Result<ow_object::ids::ObjRef, AttrError> {
            Err(NotYet::layer_absent("globals", "test", "test").into())
        }
        fn game_info(&mut self) -> Result<Option<ow_object::ids::ObjRef>, AttrError> {
            Ok(None)
        }
        fn global_slots(&mut self) -> &mut GlobalSlots {
            &mut self.slots
        }
        fn attribute_changed(
            &mut self,
            _: ow_object::ids::ObjRef,
            _: ow_object::ids::PropId,
            _: ow_attr::api::NumForms,
        ) -> Result<(), AttrError> {
            Ok(())
        }
        fn rng(&mut self, _: CrtStream) -> Result<&mut dyn Rand15, AttrError> {
            unreachable!("RollWorld provides RNG")
        }
    }

    let mut off_syn = Syn::default();
    off_syn.add("Default__ItemPoolDefinition", POOL, vec![("Quantity", konst(1.0))]);
    off_syn.add("Mfr.Toy", "WillowGame.ManufacturerDefinition", vec![]);
    off_syn.add("WepType.Toy", "WillowGame.WeaponTypeDefinition", vec![]);
    let mfr_grade = V::Array(vec![V::Struct(
        "ItemBrowserData",
        vec![
            ("Manufacturer", V::Ref("Mfr.Toy")),
            (
                "Grades",
                V::Array(vec![V::Struct(
                    "GameStageGradeWeightData",
                    vec![(
                        "GameStageRequirement",
                        V::Struct("GameStageRange", vec![("MinGameStage", V::Int(1)), ("MaxGameStage", V::Int(100))]),
                    )],
                )]),
            ),
        ],
    )]);
    let off_map_bytes = {
        let mut s = off_syn;
        s.add("TheWorld.PersistentLevel.WillowPopulationOpportunityPoint_0", POINT, vec![(
            "PopulationDef",
            V::Ref("GD_Population_Shopping.VendingMachine.Pop_Guns"),
        )]);
        s.add("GD_Population_Shopping.VendingMachine.Pop_Guns", "WillowGame.WillowPopulationDefinition", vec![]);
        s.add(
            "GD_Population_Shopping.VendingMachine.Pop_Guns.Factory",
            "WillowGame.PopulationFactoryVendingMachine",
            vec![("ObjectBalanceDefinition", V::Ref("Bal.Guns"))],
        );
        s.add("Bal.Guns", "WillowGame.InteractiveObjectBalanceDefinition", vec![(
            "DefaultLoot",
            V::Array(vec![config("Inventory", "Pool.Stock", 1.0), config("FeaturedItem", "Pool.Featured", 1.0)]),
        )]);
        s.add("Pool.Stock", POOL, vec![
            ("Quantity", konst(2.0)),
            (
                "BalancedItems",
                V::Array(vec![
                    balanced("InvBalanceDefinition", "Bal.A", 3.0),
                    balanced("InvBalanceDefinition", "Bal.B", 1.0),
                ]),
            ),
        ]);
        s.add("Pool.Featured", POOL, vec![
            ("Quantity", konst(1.0)),
            (
                "BalancedItems",
                V::Array(vec![balanced("InvBalanceDefinition", "Bal.C", 1.0)]),
            ),
        ]);
        for b in ["Bal.A", "Bal.B", "Bal.C"] {
            s.add(b, GUN, vec![
                ("InventoryDefinition", V::Ref("WepType.Toy")),
                ("Manufacturers", mfr_grade.clone()),
            ]);
        }
        s.build()
    };

    let dir = std::env::temp_dir().join(format!(
        "ow-mission-vendors-off-gen-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let files = [
        ("WillowGame/CookedPCConsole/Toy_P.upk", off_map_bytes),
        ("WillowGame/CookedPCConsole/WillowGame.upk", willow_game()),
        ("WillowGame/CookedPCConsole/Startup.upk", startup()),
    ];
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (*n, b.as_slice())).collect();
    let mut defs = DefStore::from_synthetic(&dir, &refs, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let census = defs.census().unwrap();
    let root = defs.packages().root().to_path_buf();
    let view = MapView::open(&census, &root, "Toy_P").unwrap();
    let found = view.machines();
    let MachineRead::Machine(guns) = &found[0].1 else { panic!() };
    let pool_input = PoolData::from_files(&census, &root, &["WillowGame/CookedPCConsole/Toy_P.upk"]);
    let pools = PoolData::new(pool_input.clone()).unwrap();
    let reg = build_from_census(pool_input.clone(), "BL2");
    let roll_data = RollData::new(&pool_input).unwrap();
    let sys = AttributeSystem::standard().unwrap();
    let snap = BalanceSnapshot::new(
        Playthrough::NORMAL,
        OpLevel::NONE,
        PlayerCount::SINGLE,
        ExpLevel::new(8),
        GameStage(8),
        AwesomeLevel::new(0),
        LevelCapUpgrades::ALL,
    )
    .unwrap();

    // Reference mode is rejected cleanly as WrongMode.
    {
        let mut w = DummyWorld { space: ObjectSpace::new(), slots: GlobalSlots::default() };
        let mut rng = CrtRand::new(1);
        let mut rw = RollWorld::new(&mut w, &mut rng, false);
        let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), &sys, &roll_data, ParityMode::Reference);
        let err = generate_inventory(guns, &pools, &reg, &mut cx, &GenerateInventoryOptions::default()).unwrap_err();
        assert!(matches!(err, VendorError::WrongMode { .. }), "{err:?}");
    }

    // Missing Inventory configuration returns empty immediately with zero RNG draws.
    {
        let mut w = DummyWorld { space: ObjectSpace::new(), slots: GlobalSlots::default() };
        let mut rng = CrtRand::new(1);
        let mut rw = RollWorld::new(&mut w, &mut rng, false);
        let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), &sys, &roll_data, ParityMode::Off);
        let opts = GenerateInventoryOptions { has_inventory_config: false, ..Default::default() };
        let out = generate_inventory(guns, &pools, &reg, &mut cx, &opts).unwrap();
        assert!(out.shelf.is_empty() && out.featured.is_none());
        assert_eq!(out.shelf_overflow, 0);
        assert_eq!(out.featured_overflow, 0);
    }

    // Two-phase roll with 30-slot shelf cap (no deduplication), completed mission-item filter, and featured override!
    // Build a synthetic machine with 18 copies of Pool.Stock (2 drops each = 36 drops -> 30 shelf + 6 overflow)
    // and 2 copies of Pool.Featured at prob 1.0 (2 featured drops -> 1 featured + 1 overflow).
    let mut big_machine = (**guns).clone();
    big_machine.inventory = vec![guns.inventory[0].clone(); 18];
    let mut feat_att = guns.featured[0].clone();
    feat_att.probability = Pv::Map(DetMap::from([
        ("BaseValueConstant".to_string(), Pv::Float(1.0)),
        ("BaseValueScaleConstant".to_string(), Pv::Float(1.0)),
    ]));
    big_machine.featured = vec![feat_att.clone(), feat_att];

    // Without filter: 30 shelf + 6 overflow, 1 featured + 1 overflow, stage restored.
    {
        let mut w = DummyWorld { space: ObjectSpace::new(), slots: GlobalSlots::default() };
        let mut rng = CrtRand::new(42);
        let mut rw = RollWorld::new(&mut w, &mut rng, false);
        let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), &sys, &roll_data, ParityMode::Off);
        let opts = GenerateInventoryOptions {
            featured_stage: Some(12),
            featured_awesome_level: Some(3),
            ..Default::default()
        };
        let out = generate_inventory(&big_machine, &pools, &reg, &mut cx, &opts).unwrap();
        assert_eq!(out.shelf.len(), SHELF_SLOTS);
        assert_eq!(out.shelf_overflow, 6);
        assert!(out.featured.is_some());
        assert_eq!(out.featured_overflow, 1);
        assert_eq!(cx.balance.stage.0, 8, "original GameStage restored");
        assert_eq!(cx.balance.awesome.get(), 0, "original AwesomeLevel restored");
    }

    // With mission-item filter rejecting Bal.B: skipped drops do not consume shelf slots!
    {
        let mut w = DummyWorld { space: ObjectSpace::new(), slots: GlobalSlots::default() };
        let mut rng = CrtRand::new(42);
        let mut rw = RollWorld::new(&mut w, &mut rng, false);
        let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), &sys, &roll_data, ParityMode::Off);
        let filter = |d: &PoolDrop| d.balance == "Bal.B";
        let opts = GenerateInventoryOptions {
            is_completed_mission_item: Some(&filter),
            ..Default::default()
        };
        let out = generate_inventory(&big_machine, &pools, &reg, &mut cx, &opts).unwrap();
        assert!(out.shelf.iter().all(|d| d.balance != "Bal.B"));
        assert_eq!(out.shelf.len() + out.shelf_overflow + out.filtered_mission_items, 36);
        assert!(out.filtered_mission_items > 0, "at least one Bal.B drop filtered");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_reset_interval_countdown_and_authority_tick_follow_spec() {
    let map = open(ParityMode::Off);
    let minutes = map.view.minutes_between_resets().unwrap();
    assert_eq!(minutes, 12.5);
    assert_eq!(reset_interval_seconds(12.5), 750.0);
    assert_eq!(reset_countdown(750.0, 1.0), Ok(749.0));
    assert_eq!(reset_countdown(0.5, 2.0), Ok(0.0));
    assert_eq!(client_reset_countdown(10.0, 2.0, 3.0), Ok(4.0));
    assert!(reset_countdown(f32::NAN, 1.0).is_err());
    assert!(reset_countdown(10.0, -1.0).is_err());

    // Authority tick: 10-second resend, shopping deferral at 0.0, then reset + reload when shopping stops.
    let s0 = ShopResetState::new(1.0); // 60.0 s, resend 10.0 s
    let t1 = tick_shop_reset(s0, 1.0, 4.5, 1.0, false).unwrap();
    assert!(!t1.reset_fired && !t1.deferred_by_shopping && t1.replicated_update.is_none());
    assert_eq!(t1.state.seconds_until_reset, 55.5);

    // Crossing the 10-second resend threshold replicates truncated whole seconds (49.0) and resets resend to 10.0.
    let t2 = tick_shop_reset(t1.state, 1.0, 6.2, 1.0, false).unwrap();
    assert!(!t2.reset_fired && !t2.deferred_by_shopping);
    assert_eq!(t2.replicated_update, Some(49.0));
    assert_eq!(t2.state.seconds_until_resend, 10.0);

    // Reaching <= 0.0 while a player is shopping defers at 0.0 and updates replicated seconds once.
    let t3 = tick_shop_reset(t2.state, 2.0, 30.0, 1.0, true).unwrap();
    assert!(!t3.reset_fired && t3.deferred_by_shopping);
    assert_eq!(t3.state.seconds_until_reset, 0.0);
    assert_eq!(t3.replicated_update, Some(0.0));
    let t4 = tick_shop_reset(t3.state, 2.0, 1.0, 1.0, true).unwrap();
    assert!(!t4.reset_fired && t4.deferred_by_shopping && t4.replicated_update.is_none());

    // Once no player is shopping, reset fires and reloads minutes * 60.0 with resend = 10.0.
    let t5 = tick_shop_reset(t4.state, 1.0, 0.5, 12.5, false).unwrap();
    assert!(t5.reset_fired && !t5.deferred_by_shopping);
    assert_eq!(t5.state.seconds_until_reset, 750.0);
    assert_eq!(t5.state.seconds_until_resend, 10.0);
    assert_eq!(t5.replicated_update, Some(750.0));
}

#[test]
fn the_shop_price_is_value_times_markup_truncated_in_single_precision() {
    let m = Markup::new(0.5, 2.0);
    assert_eq!(m.at(3), 3.5);
    assert_eq!(shop_price(10, m.at(3)), Ok(35));
    // Truncated toward zero, the script's float-to-int cast. VENDORS.md section 3 writes floor: the same on every live
    // (positive) row; for a negative product (no data gives one) trunc gives -13 where floor would give -14, and
    // which the game's stock native does is UNVERIFIED.
    assert_eq!(shop_price(7, 1.99), Ok(13));
    assert_eq!(shop_price(-7, 1.99), Ok(-13));
    // The int converts to a float first: above 2^24 it rounds to an even value.
    assert_eq!(shop_price(16_777_217, 1.0), Ok(16_777_216));
    assert!(shop_price(i32::MAX, 4.0).is_err());
    assert!(shop_price(1, f32::NAN).is_err());
}

#[test]
fn the_live_markup_constants_are_the_recorded_ones() {
    // VENDORS.md section 3: 0.14 per level plus 4.1 (an invented value and level below).
    let factor = Markup::SANCTUARY_LIVE.at(10);
    assert_eq!(factor, 10.0f32 * 0.14 + 4.1);
    assert_eq!(shop_price(100, factor), Ok(550));
}

#[test]
fn the_sale_price_is_raw_monetary_value_times_quantity_and_currency_caps_match() {
    assert_eq!(sell_price(10, 3), Ok(10));
    assert_eq!(sell_price(10, 72), Ok(10), "no level multiplier");
    assert_eq!(sell_price_for_quantity(10, 4), Ok(40));
    assert!(sell_price_for_quantity(i32::MAX, 2).is_err());
    assert_eq!(capped_currency_amount(0, 120_000_000), 99_999_999);
    assert_eq!(capped_currency_amount(1, 750), 500);
    assert_eq!(capped_currency_amount(2, 1500), 999);
    assert_eq!(capped_currency_amount(12, -5), -5, "negative not clamped up to 0");
    assert_eq!(capped_currency_amount(13, 100), 0, "currency > 12 returns 0");
}

#[test]
fn flatten_adds_shares_down_the_tree() {
    let map = open(ParityMode::Reference);
    let mut values = map.view.values(0).unwrap();
    let tree = expand(&mut values, "Pool.Stock", 8).unwrap();
    let mut out = DetMap::new();
    flatten(&tree, 2.0, &mut out, 0).unwrap();
    assert_eq!(out.get("Bal.A"), Some(&3.5));
    assert_eq!(out.get("Bal.B"), Some(&0.5));
}

#[test]
fn a_placed_point_is_read_at_the_first_prefix_that_decodes_exactly() {
    // 26 invented zero bytes before the tags: walked from 4 or from 8 they read as the `None` tag at once and leave
    // the rest as trailing bytes, so only the 26-byte prefix decodes exactly.
    let mut s = Syn::default();
    s.add_framed(
        "TheWorld.PersistentLevel.WillowPopulationOpportunityPoint_9",
        POINT,
        vec![
            ("PopulationDef", V::Ref("GD_Population_Shopping.VendingMachine.Pop_Guns")),
            ("ToyRadius", V::Float(5000.0)),
            ("ToyOdds", V::Float(0.1)),
        ],
        vec![0u8; 26],
        Vec::new(),
    );
    let map = open_map(ParityMode::Off, map_with(s));
    let point = map.view.levels[0].props("TheWorld.PersistentLevel.WillowPopulationOpportunityPoint_9");
    let point = point.unwrap().expect("held by the level");
    assert_eq!(point.at("PopulationDef").as_str(), Some("GD_Population_Shopping.VendingMachine.Pop_Guns"));
    // Floats as the registry's conversion gives them (`%.9g`, read back): a whole one is an int, 0.1f its 9 digits.
    assert_eq!(point.at("ToyRadius"), &Pv::Int(5000));
    assert_eq!(point.at("ToyOdds"), &Pv::Float(0.100000001));
    let found = map.view.machines();
    let MachineRead::Machine(m) = &found[0].1 else { panic!("{:?}", found[0]) };
    assert_eq!((m.id.as_str(), m.kind), ("Toy_P:WillowPopulationOpportunityPoint_9", ShopKind::Weapons));
}

#[test]
fn a_point_that_fits_no_prefix_is_skipped_with_the_reason() {
    // A 4-byte prefix, the `None` tag and 3 invented trailing bytes: 4 leaves trailing bytes, 8 runs past the
    // payload, 26 is past it.
    let mut s = Syn::default();
    s.add_framed(
        "TheWorld.PersistentLevel.WillowPopulationOpportunityPoint_10",
        POINT,
        vec![],
        ints(&[0]),
        vec![1, 2, 3],
    );
    let map = open_map(ParityMode::Off, map_with(s));
    let e = map.view.levels[0].props("TheWorld.PersistentLevel.WillowPopulationOpportunityPoint_10").unwrap_err();
    assert!(e.contains("did not decode with an established prefix"), "{e}");
    let found = map.view.machines();
    let MachineRead::Skipped(reason) = &found[0].1 else { panic!("{:?}", found[0]) };
    assert!(reason.contains("WillowPopulationOpportunityPoint_10") && reason.contains("did not decode"), "{reason}");
}

#[test]
fn a_repeated_configuration_name_keeps_the_last_one() {
    let mut s = Syn::default();
    s.add("TheWorld.PersistentLevel.WillowPopulationOpportunityPoint_7", POINT, vec![(
        "PopulationDef",
        V::Ref("GD_Population_Shopping.VendingMachine.Pop_Twice"),
    )]);
    s.add("GD_Population_Shopping.VendingMachine.Pop_Twice", "WillowGame.WillowPopulationDefinition", vec![]);
    s.add(
        "GD_Population_Shopping.VendingMachine.Pop_Twice.Factory",
        "WillowGame.PopulationFactoryVendingMachine",
        vec![("ObjectBalanceDefinition", V::Ref("Bal.Twice"))],
    );
    s.add("Bal.Twice", "WillowGame.InteractiveObjectBalanceDefinition", vec![(
        "DefaultLoot",
        V::Array(vec![config("Inventory", "Pool.Stock", 1.0), config("Inventory", "Pool.Featured", 1.0)]),
    )]);
    let map = open_map(ParityMode::Off, map_with(s));
    let found = map.view.machines();
    let MachineRead::Machine(m) = &found[0].1 else { panic!("{:?}", found[0]) };
    assert_eq!(m.inventory.len(), 1);
    assert_eq!(m.inventory[0].pool, "Pool.Featured");
}

#[test]
fn shop_reset_rejects_post_multiply_overflow_and_out_of_i32_range() {
    // minutes = f32::MAX overflows minutes * 60.0 to +inf -> rejected before writing state.
    let s = ShopResetState {
        seconds_until_reset: 1.0,
        seconds_until_resend: 10.0,
        replicated_seconds: 1.0,
    };
    assert!(matches!(tick_shop_reset(s, 1.0, 2.0, f32::MAX, false), Err(VendorError::Data(_))));
    // minutes within f32 but exceeding i32::MAX seconds (~3.6e7 minutes -> ~2.16e9 s) rejected before trunc_i32.
    assert!(matches!(tick_shop_reset(s, 1.0, 2.0, 40_000_000.0, false), Err(VendorError::Data(_))));
    // rate * dt overflowing to +inf rejected in both tick_shop_reset and client_reset_countdown.
    assert!(matches!(tick_shop_reset(s, f32::MAX, 2.0, 20.0, false), Err(VendorError::Data(_))));
    assert!(matches!(client_reset_countdown(10.0, f32::MAX, 2.0), Err(VendorError::Data(_))));
    // Replicated resend seconds >= 2^31 rejected before trunc_i32 wraps to i32::MIN.
    let huge = ShopResetState {
        seconds_until_reset: 3_000_000_000.0,
        seconds_until_resend: 5.0,
        replicated_seconds: 100.0,
    };
    assert!(matches!(tick_shop_reset(huge, 1.0, 10.0, 20.0, false), Err(VendorError::Data(_))));
}

/// Sol r1 Finding #1: `MapView::open` initializes `LevelView.pools` runtime class drops, and `vendors::roll_attachment`
/// supplies a `ClassDropContext` so rolling a stock-shaped empty global class mod pool produces drops in Off mode
/// while keeping `ParityMode::Reference` unchanged.
#[test]
fn level_view_initializes_class_drops_for_vendor_off_rolls() {
    const PCID: &str = "WillowGame.PlayerClassIdentifierDefinition";
    const GLOBALS_DEF: &str = "WillowGame.GlobalsDefinition";
    const SHIELD_BAL: &str = "WillowGame.InventoryBalanceDefinition";
    const SHIELD_DEF: &str = "WillowGame.ShieldDefinition";
    const MFR: &str = "WillowGame.ManufacturerDefinition";

    let mut s = Syn::default();
    s.add("TheWorld.PersistentLevel.WorldInfo_0", "Engine.WorldInfo", vec![]);
    s.add("Mfr.Toy", MFR, vec![]);
    s.add("Def.ToyShield", SHIELD_DEF, vec![]);
    s.add(
        "Bal.ToyCM",
        SHIELD_BAL,
        vec![
            ("InventoryDefinition", V::Ref("Def.ToyShield")),
            (
                "Manufacturers",
                V::Array(vec![V::Struct(
                    "ManufacturerGradeData",
                    vec![
                        ("Manufacturer", V::Ref("Mfr.Toy")),
                        (
                            "Grades",
                            V::Array(vec![V::Struct(
                                "GradeData",
                                vec![
                                    (
                                        "GameStageRequirement",
                                        V::Struct(
                                            "GameStageRequirement",
                                            vec![
                                                ("MinGameStage", V::Int(1)),
                                                ("MaxGameStage", V::Int(50)),
                                            ],
                                        ),
                                    ),
                                    ("MinSpawnProbabilityModifier", konst(1.0)),
                                    ("MaxSpawnProbabilityModifier", konst(1.0)),
                                ],
                            )]),
                        ),
                    ],
                )]),
            ),
        ],
    );
    let cm_fields = [
        ("CommonClassMods", "CM.Siren_01", "GD_Itempools.ClassModPools.Pool_ClassMod_01_Common"),
        ("UncommonClassMods", "CM.Siren_02", "GD_Itempools.ClassModPools.Pool_ClassMod_02_Uncommon"),
        ("RareClassMods", "CM.Siren_03", "GD_Itempools.ClassModPools.Pool_ClassMod_04_Rare"),
        ("VeryRareClassMods", "CM.Siren_04", "GD_Itempools.ClassModPools.Pool_ClassMod_05_VeryRare"),
        ("LegendaryClassMods", "CM.Siren_05", "GD_Itempools.ClassModPools.Pool_ClassMod_06_Legendary"),
        ("SlayerOfTerramorphousClassMods", "CM.Siren_06", "GD_Itempools.ClassModPools.Pool_ClassMod_06_SlayerOfTerramorphous"),
    ];
    let mut gd_fields = Vec::new();
    let mut siren_fields = Vec::new();
    for (field, per_class, global_pool) in cm_fields {
        s.add(
            per_class,
            "WillowGame.ItemPoolDefinition",
            vec![
                ("Quantity", konst(1.0)),
                (
                    "BalancedItems",
                    V::Array(vec![V::Struct(
                        "BalancedInventoryData",
                        vec![
                            ("InvBalanceDefinition", V::Ref("Bal.ToyCM")),
                            ("Probability", konst(1.0)),
                            ("bDropOnDeath", V::Bool(true)),
                        ],
                    )]),
                ),
            ],
        );
        // Stock global class mod pool starts EMPTY in the package!
        s.add(global_pool, "WillowGame.ItemPoolDefinition", vec![("Quantity", konst(1.0))]);
        gd_fields.push((field, V::Ref(global_pool)));
        siren_fields.push((field, V::Ref(per_class)));
    }
    s.add("GD_Globals.General.Globals", GLOBALS_DEF, gd_fields);
    s.add("GD_PlayerClassId.Siren", PCID, siren_fields);

    let map = open_map(ParityMode::Off, s.build());
    let pools = &map.view.levels[0].pools;
    assert!(
        pools.class_drops_initialized(),
        "LevelView::level must initialize runtime class drops"
    );
    assert_eq!(pools.player_class_identifiers(), ["GD_PlayerClassId.Siren"]);
    // Reference listing still sees the raw empty package pool unchanged!
    let mut values = map.view.values(0).unwrap();
    let att = Attachment {
        pool: "GD_Itempools.ClassModPools.Pool_ClassMod_01_Common".to_string(),
        probability: Pv::Null,
    };
    let rows = listing(pools, &mut values, std::slice::from_ref(&att), 8, ParityMode::Reference).unwrap();
    assert!(rows[0].items.is_empty(), "Reference listing must remain unchanged on raw empty package pool");

    // End-to-end Off roll via vendors::roll_attachment supplies ClassDropContext and drops Bal.ToyCM!
    let mut defs = DefStore::open(map.dir.clone(), IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let census = defs.census().unwrap();
    let root = defs.packages().root().to_path_buf();
    let input = CensusInput::from_store(census, &root);
    let data = ow_items::merge::RollData::new(&input).unwrap();
    let reg = ow_items::registry::build_from_census(input, &root.to_string_lossy());
    let sys = ow_attr::AttributeSystem::standard().unwrap();
    let snap = ow_balance::types::BalanceSnapshot::new(
        ow_balance::types::Playthrough::NORMAL,
        ow_balance::types::OpLevel::NONE,
        ow_balance::types::PlayerCount::SINGLE,
        ow_balance::types::ExpLevel::new(8),
        ow_balance::types::GameStage(8),
        ow_balance::types::AwesomeLevel::new(0),
        ow_balance::types::LevelCapUpgrades::ALL,
    )
    .unwrap();
    struct BareTestWorld {
        space: ow_object::heap::ObjectSpace,
        slots: ow_attr::api::GlobalSlots,
    }
    impl ow_attr::api::AttrWorld for BareTestWorld {
        fn parts(&mut self) -> ow_attr::api::WorldParts<'_> {
            ow_attr::api::WorldParts::new(&mut self.space, None)
        }
        fn globals(&mut self) -> Result<ow_object::ids::ObjRef, ow_attr::api::AttrError> {
            Err(ow_core::NotYet::layer_absent("globals", "test", "test").into())
        }
        fn game_info(&mut self) -> Result<Option<ow_object::ids::ObjRef>, ow_attr::api::AttrError> {
            Ok(None)
        }
        fn global_slots(&mut self) -> &mut ow_attr::api::GlobalSlots {
            &mut self.slots
        }
        fn attribute_changed(
            &mut self,
            _: ow_object::ids::ObjRef,
            _: ow_object::ids::PropId,
            _: ow_attr::api::NumForms,
        ) -> Result<(), ow_attr::api::AttrError> {
            Ok(())
        }
        fn rng(&mut self, _: ow_core::rand::CrtStream) -> Result<&mut dyn ow_core::rand::Rand15, ow_attr::api::AttrError> {
            Err(ow_core::NotYet::layer_absent("rng", "test", "test").into())
        }
    }
    let mut world = BareTestWorld {
        space: ow_object::heap::ObjectSpace::new(),
        slots: ow_attr::api::GlobalSlots::default(),
    };
    let mut rng = ow_core::rand::CrtRand::new(1);
    let mut rw = ow_items::roll::RollWorld::new(&mut world, &mut rng, false);
    let mut cx = ow_items::roll::RollCx::new(&snap, ow_attr::api::EvalCx::new(&mut rw), &sys, &data, ParityMode::Off);
    let drops = roll_attachment(pools, &reg, &att, &mut cx).unwrap();
    assert_eq!(drops.len(), 1);
    assert_eq!(drops[0].balance, "Bal.ToyCM");
}

/// Sol r2 Finding #1: `ParityMode::Reference` `MapView::open` / `open_for_mode(..., Reference)` NEVER runs
/// `initialize_class_drops`, so an unrelated malformed class-drop export (non-int `KeyedItemPoolDefinition.Key`)
/// cannot prevent Reference vendor listings from opening, whereas Off-mode `open_for_mode(..., Off)` surfaces it.
#[test]
fn reference_map_view_open_ignores_malformed_class_drop_exports() {
    let mut s = Syn::default();
    s.add("TheWorld.PersistentLevel.WorldInfo_0", "Engine.WorldInfo", vec![]);
    // Malformed KeyedItemPoolDefinition: Key holds Float instead of Int, which makes initialize_class_drops error!
    s.add(
        "Pool.MalformedKeyed",
        "WillowGame.KeyedItemPoolDefinition",
        vec![("Key", V::Float(3.5))],
    );
    let dir = std::env::temp_dir().join(format!(
        "ow-mission-vendors-ref-guard-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let files = [
        ("WillowGame/CookedPCConsole/Toy_P.upk", s.build()),
        ("WillowGame/CookedPCConsole/WillowGame.upk", willow_game()),
        ("WillowGame/CookedPCConsole/Startup.upk", startup()),
    ];
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (*n, b.as_slice())).collect();
    let mut defs = DefStore::from_synthetic(&dir, &refs, IdentityPolicy::FirstInScanOrder, ParityMode::Reference).unwrap();
    let census = defs.census().unwrap();
    let root = defs.packages().root().to_path_buf();

    // Both MapView::open and MapView::open_for_mode(..., Reference) succeed without running initialize_class_drops!
    let view_open = MapView::open(&census, &root, "Toy_P").unwrap();
    assert!(!view_open.levels[0].pools.class_drops_initialized());
    let view_ref = MapView::open_for_mode(&census, &root, "Toy_P", ParityMode::Reference).unwrap();
    assert!(!view_ref.levels[0].pools.class_drops_initialized());

    // Off-mode open_for_mode runs initialize_class_drops and reports the malformed KeyedItemPoolDefinition.
    assert!(
        MapView::open_for_mode(&census, &root, "Toy_P", ParityMode::Off).is_err(),
        "Off-mode open_for_mode must run initialize_class_drops"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Sol r2 Finding #2: `MapView::open_for_mode(..., Off)` includes installed DLC `*_Startup_SF.upk` packages alongside
/// `Startup.upk` in `LevelView.pools`, so an Aster sub-pool in `Aster_Startup_SF.upk` associates cleanly onto a
/// `PlayerClassIdentifierDefinition` exported from `Startup.upk`.
#[test]
fn vendor_off_open_associates_aster_subpool_across_startup_packages() {
    let mut startup_pkg = Syn::default();
    startup_pkg.add("GD_PlayerClassId.Siren", "WillowGame.PlayerClassIdentifierDefinition", vec![]);

    let mut aster_pkg = Syn::default();
    aster_pkg.add(
        "CM.Def_Siren_Aster",
        "WillowGame.ClassModDefinition",
        vec![("RequiredPlayerClass", V::Ref("GD_PlayerClassId.Siren"))],
    );
    aster_pkg.add(
        "CM.Bal_Siren_Aster",
        "WillowGame.ClassModBalanceDefinition",
        vec![("ClassModDefinitions", V::Array(vec![V::Ref("CM.Def_Siren_Aster")]))],
    );
    aster_pkg.add(
        "GD_Aster_ItemPools.ClassModPools.Pool_ClassMod_Siren_Aster",
        "WillowGame.ItemPoolDefinition",
        vec![
            ("Quantity", konst(1.0)),
            (
                "BalancedItems",
                V::Array(vec![V::Struct(
                    "BalancedInventoryData",
                    vec![
                        ("InvBalanceDefinition", V::Ref("CM.Bal_Siren_Aster")),
                        ("Probability", konst(1.0)),
                        ("bDropOnDeath", V::Bool(true)),
                    ],
                )]),
            ),
        ],
    );
    aster_pkg.add(
        ow_items::pools::ASTER_CLASS_MOD_POOL,
        "WillowGame.ItemPoolDefinition",
        vec![("Quantity", konst(1.0))],
    );

    let mut map_pkg = Syn::default();
    map_pkg.add("TheWorld.PersistentLevel.WorldInfo_0", "Engine.WorldInfo", vec![]);

    let dir = std::env::temp_dir().join(format!(
        "ow-mission-vendors-aster-xpkg-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let files = [
        ("WillowGame/CookedPCConsole/Toy_P.upk", map_pkg.build()),
        ("WillowGame/CookedPCConsole/WillowGame.upk", willow_game()),
        ("WillowGame/CookedPCConsole/Startup.upk", startup_pkg.build()),
        ("DLC/Aster/Compat/Content/Aster_Startup_SF.upk", aster_pkg.build()),
    ];
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (*n, b.as_slice())).collect();
    let mut defs = DefStore::from_synthetic(&dir, &refs, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let census = defs.census().unwrap();
    let root = defs.packages().root().to_path_buf();

    let view = MapView::open_for_mode(&census, &root, "Toy_P", ParityMode::Off).unwrap();
    let pools = &view.levels[0].pools;
    assert_eq!(
        pools.aster_class_mods("GD_PlayerClassId.Siren"),
        Some("GD_Aster_ItemPools.ClassModPools.Pool_ClassMod_Siren_Aster"),
        "vendor Off open must associate Aster sub-pool in Aster_Startup_SF.upk with Siren in Startup.upk"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
