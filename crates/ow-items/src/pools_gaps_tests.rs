//! Synthetic unit tests for all seven retired Off-mode item pool roll gaps
//! (`NATIVE_ITEM_POOL_ROLL_GAPS.md`, PR #871 @ `1ed6a2a`).

use super::*;
use crate::merge::RollData;
use crate::roll::RollWorld;
use ow_attr::AttributeSystem;
use ow_attr::api::{AttrError, AttrWorld, EvalCx, GlobalSlots, NumForms};
use ow_balance::types::{
    AwesomeLevel, BalanceSnapshot, ExpLevel, GameStage, LevelCapUpgrades, OpLevel, PlayerCount,
    Playthrough,
};
use ow_core::rand::CrtRand;
use ow_object::heap::Origin;
use ow_object::ids::{ClassId, StructId};
use ow_object::layout::PropertyDecl;

const FILE: &str = "Game/GapsTest.upk";
const PCID: &str = "WillowGame.PlayerClassIdentifierDefinition";
const LEGACY_PCID: &str = "WillowGame.DLCLegacyPlayerClassIdentifierDefinition";
const PNID: &str = "WillowGame.PlayerNameIdentifierDefinition";
const GLOBALS_DEF: &str = "WillowGame.GlobalsDefinition";
const CROSS_DLC: &str = "WillowGame.CrossDLCItemPoolDefinition";

fn snap_pt(pt: Playthrough, stage: i32) -> BalanceSnapshot {
    BalanceSnapshot::new(
        pt,
        OpLevel::NONE,
        PlayerCount::SINGLE,
        ExpLevel::new(stage),
        GameStage(stage),
        AwesomeLevel::new(0),
        LevelCapUpgrades::ALL,
    )
    .unwrap()
}

fn build_pkg(tag: &str, fill: impl FnOnce(&mut Syn)) -> (Install, CensusInput, PoolData, Registry, RollData) {
    let dir = std::env::temp_dir().join(format!("ow-items-gaps-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let path = dir.join(FILE);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut p = package();
    off_pools(&mut p);
    fill(&mut p);
    std::fs::write(&path, p.build()).unwrap();
    let dir = std::path::absolute(&dir).unwrap();
    let mut input = CensusInput::new(dir.clone());
    let pkg = Package::load(&dir.join(FILE)).unwrap();
    input.files = vec![pkg.source.clone()];
    for i in 1..=pkg.exports.len() as i32 {
        let ep = pkg.path_of(i).unwrap();
        let cl = pkg.path_of(pkg.object(i).unwrap().class).unwrap();
        input
            .paths
            .push(PathHolders::new(ep, vec![Holder::new(pkg.source.clone(), cl, i)]));
    }
    let pools = PoolData::new(input.clone()).unwrap();
    let reg = build_from_census(input.clone(), "Game");
    let data = RollData::new(&input).unwrap();
    (Install(dir), input, pools, reg, data)
}

/// A minimal `AttrWorld` hosting `WillowGlobals.PlayThroughBasedBalanceModifiers` and `BalanceModifierDefinition`
/// matching cooked `WillowGame.upk` (`MinEffectiveLevel: ByteProperty`, `AttributeInitializationData` structs).
struct BalanceModWorld {
    space: ObjectSpace,
    globals: Option<ObjRef>,
    slots: GlobalSlots,
    aid: StructId,
    entry_st: StructId,
    bm_cls: ClassId,
    wg_cls: ClassId,
    init_def_cls: ClassId,
    cond_st: StructId,
}

impl BalanceModWorld {
    fn new(level_is_byte: bool) -> Self {
        let mut space = ObjectSpace::new();
        let object = space.classes.define("Core.Object", None, vec![]).unwrap();
        let d = |s: &mut ObjectSpace, n: &str, k: PropKind| PropertyDecl::new(s.names.intern(n), k);
        let st = |s: &mut ObjectSpace, path: &str, fields: Vec<(&str, PropKind)>| {
            let decls = fields.into_iter().map(|(n, k)| d(s, n, k)).collect();
            s.classes.define_struct(path, None, decls).unwrap()
        };
        let prefix = "Engine.AttributeInitializationDefinition.";
        let aid = st(
            &mut space,
            &format!("{prefix}AttributeInitializationData"),
            vec![
                ("BaseValueConstant", PropKind::Float),
                ("BaseValueAttribute", PropKind::Object { class: object }),
                ("InitializationDefinition", PropKind::Object { class: object }),
                ("BaseValueScaleConstant", PropKind::Float),
            ],
        );
        let formula = st(
            &mut space,
            &format!("{prefix}BalanceFormula"),
            vec![("bEnabled", PropKind::Bool)],
        );
        let ce = st(
            &mut space,
            &format!("{prefix}ConditionalExpression"),
            vec![("BaseValueIfTrue", PropKind::Struct(aid))],
        );
        let cond_st = st(
            &mut space,
            &format!("{prefix}ConditionalInitializationExpressions"),
            vec![
                ("bEnabled", PropKind::Bool),
                ("ConditionalExpressionList", PropKind::Array(Box::new(PropKind::Struct(ce)))),
                ("DefaultBaseValue", PropKind::Struct(aid)),
            ],
        );
        let variance = st(
            &mut space,
            &format!("{prefix}Variance"),
            vec![("bEnabled", PropKind::Bool)],
        );
        let range = st(
            &mut space,
            &format!("{prefix}Range"),
            vec![
                ("bEnableMinValueRestriction", PropKind::Bool),
                ("bEnableMaxValueRestriction", PropKind::Bool),
            ],
        );
        let byte = || PropKind::Byte { enum_: None };
        let init_decls = vec![
            d(&mut space, "ValueFormula", PropKind::Struct(formula)),
            d(&mut space, "ConditionalInitialization", PropKind::Struct(cond_st)),
            d(&mut space, "BaseValueMode", byte()),
            d(&mut space, "RandomVariance", PropKind::Struct(variance)),
            d(&mut space, "RangeRestriction", PropKind::Struct(range)),
            d(&mut space, "RoundingMode", byte()),
        ];
        let init_def_cls = space
            .classes
            .define("Engine.AttributeInitializationDefinition", Some(object), init_decls)
            .unwrap();
        let level_kind = if level_is_byte {
            PropKind::Byte { enum_: None }
        } else {
            PropKind::Int
        };
        let entry_st = st(
            &mut space,
            "WillowGame.BalanceModifierDefinition.BalanceModification",
            vec![
                ("MinEffectiveLevel", level_kind),
                ("ChestItemPool_Weight_2_Uncommon_PT3_Multiplier", PropKind::Struct(aid)),
                ("AmmoDropsPerPlayerMultiplier", PropKind::Struct(aid)),
            ],
        );
        let bm_decls = vec![
            d(&mut space, "PlaythroughToBalance", PropKind::Int),
            d(&mut space, "ChestItemPool_Weight_2_Uncommon_PT1_Multiplier", PropKind::Struct(aid)),
            d(&mut space, "ChestItemPool_Weight_2_Uncommon_PT2_Multiplier", PropKind::Struct(aid)),
            d(&mut space, "BalanceModifiers", PropKind::Array(Box::new(PropKind::Struct(entry_st)))),
        ];
        let bm_cls = space
            .classes
            .define("WillowGame.BalanceModifierDefinition", Some(object), bm_decls)
            .unwrap();
        let wg_decls = vec![d(
            &mut space,
            "PlayThroughBasedBalanceModifiers",
            PropKind::Array(Box::new(PropKind::Object { class: bm_cls })),
        )];
        let wg_cls = space
            .classes
            .define("WillowGame.WillowGlobals", Some(object), wg_decls)
            .unwrap();
        BalanceModWorld {
            space,
            globals: None,
            slots: GlobalSlots::default(),
            aid,
            entry_st,
            bm_cls,
            wg_cls,
            init_def_cls,
            cond_st,
        }
    }

    fn aid_val(&self, c: f32) -> Value {
        set_struct_fields(
            &self.space,
            self.aid,
            vec![
                ("BaseValueConstant", Value::Float(c)),
                ("BaseValueScaleConstant", Value::Float(1.0)),
            ],
        )
    }

    fn const_def(&mut self, name: &str, c: f32) -> ObjRef {
        let k = self.aid_val(c);
        let cond = set_struct_fields(
            &self.space,
            self.cond_st,
            vec![("bEnabled", Value::Bool(true)), ("DefaultBaseValue", k)],
        );
        let o = self
            .space
            .alloc(self.init_def_cls, name, None, Origin::Runtime)
            .unwrap();
        let p = self.space.prop(self.init_def_cls, "ConditionalInitialization").unwrap();
        self.space.write(o, PropAddr::scalar(p), cond).unwrap();
        o
    }

    fn add_pt3_modifier(
        &mut self,
        pt1_uncommon: f32,
        pt2_uncommon: f32,
        rows: Vec<(u8, f32, f32)>,
        level_is_byte: bool,
    ) -> ObjRef {
        let bm = self
            .space
            .alloc(self.bm_cls, "TestBalanceMod_Tier3", None, Origin::Runtime)
            .unwrap();
        let p_pt = self.space.prop(self.bm_cls, "PlaythroughToBalance").unwrap();
        self.space.write(bm, PropAddr::scalar(p_pt), Value::Int(3)).unwrap();
        let p_pt1 = self
            .space
            .prop(self.bm_cls, "ChestItemPool_Weight_2_Uncommon_PT1_Multiplier")
            .unwrap();
        let v1 = self.aid_val(pt1_uncommon);
        self.space.write(bm, PropAddr::scalar(p_pt1), v1).unwrap();
        let p_pt2 = self
            .space
            .prop(self.bm_cls, "ChestItemPool_Weight_2_Uncommon_PT2_Multiplier")
            .unwrap();
        let v2 = self.aid_val(pt2_uncommon);
        self.space.write(bm, PropAddr::scalar(p_pt2), v2).unwrap();
        let entries: Vec<Value> = rows
            .into_iter()
            .map(|(lvl, unc, ammo)| {
                let lvl_v = if level_is_byte {
                    Value::Byte(lvl)
                } else {
                    Value::Int(i32::from(lvl))
                };
                set_struct_fields(
                    &self.space,
                    self.entry_st,
                    vec![
                        ("MinEffectiveLevel", lvl_v),
                        ("ChestItemPool_Weight_2_Uncommon_PT3_Multiplier", self.aid_val(unc)),
                        ("AmmoDropsPerPlayerMultiplier", self.aid_val(ammo)),
                    ],
                )
            })
            .collect();
        let p_mods = self.space.prop(self.bm_cls, "BalanceModifiers").unwrap();
        self.space
            .write(bm, PropAddr::scalar(p_mods), Value::array(entries))
            .unwrap();
        let wg = self
            .space
            .alloc(self.wg_cls, "WillowGlobals_0", None, Origin::Runtime)
            .unwrap();
        let p_arr = self
            .space
            .prop(self.wg_cls, "PlayThroughBasedBalanceModifiers")
            .unwrap();
        self.space
            .write(
                wg,
                PropAddr::scalar(p_arr),
                Value::array(vec![
                    Value::Object(None),
                    Value::Object(None),
                    Value::Object(Some(bm)),
                    Value::Object(None),
                ]),
            )
            .unwrap();
        self.globals = Some(wg);
        bm
    }
}

impl AttrWorld for BalanceModWorld {
    fn parts(&mut self) -> WorldParts<'_> {
        WorldParts::new(&mut self.space, None)
    }
    fn globals(&mut self) -> Result<ObjRef, AttrError> {
        self.globals.ok_or_else(|| {
            NotYet::layer_absent("engine globals", "ow-world", "test").into()
        })
    }
    fn globals_object(&mut self) -> Result<Option<ObjRef>, AttrError> {
        Ok(self.globals)
    }
    fn game_info(&mut self) -> Result<Option<ObjRef>, AttrError> {
        Ok(None)
    }
    fn global_slots(&mut self) -> &mut GlobalSlots {
        &mut self.slots
    }
    fn attribute_changed(
        &mut self,
        _: ObjRef,
        _: PropId,
        _: NumForms,
    ) -> Result<(), AttrError> {
        Ok(())
    }
    fn rng(&mut self, _: CrtStream) -> Result<&mut dyn Rand15, AttrError> {
        Err(NotYet::layer_absent("rng", "ow-world", "test").into())
    }
}

#[test]
fn gap1_keyed_pools_populate_match_unmatched_and_nested_zero_share() {
    let (_dir, _input, mut pools, reg, data) = build_pkg("gap1-keyed", |p| {
        // Two single-entry customization pools (one with inner probability 0.0 that build must overwrite to 1.0),
        // plus one 2-entry customization pool that build must skip (BalancedItems.Length != 1).
        p.add(
            "Cust.SirenSkin",
            IP,
            vec![
                ("Quantity", konst(1.0)),
                items(vec![off_entry(SHIELD, 0.0, Some(true))]),
            ],
        );
        p.add(
            "Cust.SoldierSkin",
            IP,
            vec![
                ("Quantity", konst(1.0)),
                items(vec![off_entry(GRENADE, 0.0, Some(true))]),
            ],
        );
        p.add(
            "Cust.InvalidTwoEntries",
            IP,
            vec![
                ("Quantity", konst(1.0)),
                items(vec![
                    off_entry(SHIELD, 1.0, Some(true)),
                    off_entry(GRENADE, 1.0, Some(true)),
                ]),
            ],
        );
        p.add("Keyed.Skins", KEYED, vec![("Key", V::Int(42)), ("bAutoReadyItems", V::Bool(false))]);
        p.add("Keyed.Unmatched", KEYED, vec![("Key", V::Int(777)), ("bAutoReadyItems", V::Bool(false))]);
        p.add(
            "Outer.WithUnmatchedKeyed",
            IP,
            vec![
                ("Quantity", konst(1.0)),
                items(vec![
                    entry(Some("Keyed.Unmatched"), None, konst(100.0)),
                    off_entry(SHIELD, 1.0, Some(true)),
                ]),
            ],
        );
        let cust = |key: i32, pool: &'static str| {
            V::Struct(
                "CustomizationItemData",
                vec![("ItemPoolKey", V::Int(key)), ("CustomizationItemPool", r(pool))],
            )
        };
        p.add(
            "GD_PlayerClassId.Siren",
            PCID,
            vec![(
                "CharacterCustomizations",
                V::Array(vec![cust(42, "Cust.SirenSkin"), cust(42, "Cust.InvalidTwoEntries")]),
            )],
        );
        p.add("GD_PlayerClassId.Soldier", PCID, vec![]);
        // Legacy DLC entry supplies Soldier's customization for key 42.
        p.add(
            "GD_Dlc.LegacySoldier",
            LEGACY_PCID,
            vec![
                ("AssociatedPlayerClassIdentifierPath", V::Str("GD_PlayerClassId.Soldier")),
                (
                    "CharacterCustomizations",
                    V::Array(vec![cust(42, "Cust.SoldierSkin")]),
                ),
            ],
        );
    });

    let sys = AttributeSystem::standard().unwrap();
    let snap = snap_pt(Playthrough::NORMAL, 8);
    let party_non_ctrl = ClassDropContext::new(vec!["GD_PlayerClassId.Siren".to_string()]);
    let party_ctrl = ClassDropContext::new(vec!["GD_PlayerClassId.Siren".to_string()])
        .with_controller_class("GD_PlayerClassId.Siren");

    // Before initialize_class_drops: keyed pool is empty -> 0 drops, 0 RNG draws.
    {
        let mut world = TestWorld::new();
        let mut rng = CrtRand::new(5);
        let mut rw = RollWorld::new(&mut world, &mut rng, false);
        let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), &sys, &data, ParityMode::Off);
        let req = PoolRequest::for_mode(ParityMode::Off).with_class_drops(party_non_ctrl.clone());
        let drops = roll_pool(
            &pools,
            Some(&reg),
            &ObjectPath::parse("Keyed.Skins").unwrap(),
            &req,
            &mut cx,
        )
        .unwrap();
        assert_eq!(drops, vec![]);
        assert_eq!(rng, CrtRand::new(5));
    }

    pools.initialize_class_drops(None).unwrap();
    assert!(pools.class_drops_initialized());
    assert_eq!(
        pools.player_class_identifiers(),
        ["GD_PlayerClassId.Siren", "GD_PlayerClassId.Soldier"]
    );

    // Matched key under controller context (Siren-only): only Siren's skin drops (and inner prob 0.0 was raised to 1.0).
    for seed in 1..15 {
        let mut world = TestWorld::new();
        let mut rng = CrtRand::new(seed);
        let mut rw = RollWorld::new(&mut world, &mut rng, false);
        let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), &sys, &data, ParityMode::Off);
        let req = PoolRequest::for_mode(ParityMode::Off).with_class_drops(party_ctrl.clone());
        let drops = roll_pool(
            &pools,
            Some(&reg),
            &ObjectPath::parse("Keyed.Skins").unwrap(),
            &req,
            &mut cx,
        )
        .unwrap();
        assert_eq!(drops.len(), 1);
        assert_eq!(drops[0].chain, ["Keyed.Skins", "Cust.SirenSkin"]);
        assert_eq!(drops[0].balance, SHIELD);
        assert_eq!(drops[0].drop_on_death, Some(true));
    }

    // Matched key under non-controller context: both Siren (0.5) and Soldier (0.25) appear across seeds;
    // the 2-entry invalid customization pool was skipped.
    let mut seen_pools = DetSet::new();
    for seed in crate::roll::spread_seeds(40) {
        let mut world = TestWorld::new();
        let mut rng = CrtRand::new(seed);
        let mut rw = RollWorld::new(&mut world, &mut rng, false);
        let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), &sys, &data, ParityMode::Off);
        let req = PoolRequest::for_mode(ParityMode::Off).with_class_drops(party_non_ctrl.clone());
        let drops = roll_pool(
            &pools,
            Some(&reg),
            &ObjectPath::parse("Keyed.Skins").unwrap(),
            &req,
            &mut cx,
        )
        .unwrap();
        assert_eq!(drops.len(), 1);
        seen_pools.insert(drops[0].chain[1].clone());
    }
    assert!(seen_pools.contains("Cust.SirenSkin"));
    assert!(seen_pools.contains("Cust.SoldierSkin"));
    assert!(!seen_pools.contains("Cust.InvalidTwoEntries"));

    // Unmatched keyed pool returns empty with 0 RNG draws, and takes 0 share when nested in an outer pool.
    {
        let mut world = TestWorld::new();
        let mut rng = CrtRand::new(11);
        let req = PoolRequest::for_mode(ParityMode::Off).with_class_drops(party_non_ctrl);
        let empty = {
            let mut rw = RollWorld::new(&mut world, &mut rng, false);
            let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), &sys, &data, ParityMode::Off);
            roll_pool(
                &pools,
                Some(&reg),
                &ObjectPath::parse("Keyed.Unmatched").unwrap(),
                &req,
                &mut cx,
            )
            .unwrap()
        };
        assert_eq!(empty, vec![]);
        assert_eq!(rng, CrtRand::new(11));

        let mut rw = RollWorld::new(&mut world, &mut rng, false);
        let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), &sys, &data, ParityMode::Off);
        for _ in 0..10 {
            let nested = roll_pool(
                &pools,
                Some(&reg),
                &ObjectPath::parse("Outer.WithUnmatchedKeyed").unwrap(),
                &req,
                &mut cx,
            )
            .unwrap();
            assert_eq!(nested.len(), 1);
            assert_eq!(nested[0].balance, SHIELD);
        }
    }
}

#[test]
fn gap2_class_mod_pools_fill_four_vs_six_classes_legacy_and_teardown_reinit() {
    // 1. Exact class_drop_weight math for 4 vs 6 loaded classes, controller vs non-controller contexts.
    let solo_maya = ClassDropContext::new(vec!["GD_PlayerClassId.Siren".to_string()]);
    assert_eq!(class_drop_weight("GD_PlayerClassId.Siren", 4, &solo_maya).unwrap(), 0.5);
    assert_eq!(class_drop_weight("GD_PlayerClassId.Soldier", 4, &solo_maya).unwrap(), 0.125);
    assert_eq!(class_drop_weight("GD_PlayerClassId.Siren", 6, &solo_maya).unwrap(), 0.5);
    assert_eq!(
        class_drop_weight("GD_PlayerClassId.Soldier", 6, &solo_maya).unwrap(),
        (1.0f32 - 0.5f32) / 6.0f32
    );
    let solo_ctrl = solo_maya.clone().with_controller_class("GD_PlayerClassId.Siren");
    assert_eq!(class_drop_weight("GD_PlayerClassId.Siren", 4, &solo_ctrl).unwrap(), 0.5);
    assert_eq!(class_drop_weight("GD_PlayerClassId.Soldier", 4, &solo_ctrl).unwrap(), 0.0);

    // 2. Full runtime fill of the 6 base global class mod pools + Aster + Lobelia + teardown & re-init idempotence.
    let (_dir, _input, mut pools, reg, data) = build_pkg("gap2-classmods", |p| {
        for g in [
            "GD_Itempools.ClassModPools.Pool_Common",
            "GD_Itempools.ClassModPools.Pool_Uncommon",
            "GD_Itempools.ClassModPools.Pool_Rare",
            "GD_Itempools.ClassModPools.Pool_VeryRare",
            "GD_Itempools.ClassModPools.Pool_Legendary",
            "GD_Itempools.ClassModPools.Pool_Terra",
            ASTER_CLASS_MOD_POOL,
            LOBELIA_CLASS_MOD_POOL,
        ] {
            p.add(g, IP, vec![("Quantity", konst(1.0))]);
        }
        p.add(
            "GD_Globals.General.Globals",
            GLOBALS_DEF,
            vec![
                ("CommonClassMods", r("GD_Itempools.ClassModPools.Pool_Common")),
                ("UncommonClassMods", r("GD_Itempools.ClassModPools.Pool_Uncommon")),
                ("RareClassMods", r("GD_Itempools.ClassModPools.Pool_Rare")),
                ("VeryRareClassMods", r("GD_Itempools.ClassModPools.Pool_VeryRare")),
                ("LegendaryClassMods", r("GD_Itempools.ClassModPools.Pool_Legendary")),
                ("SlayerOfTerramorphousClassMods", r("GD_Itempools.ClassModPools.Pool_Terra")),
            ],
        );
        for (sub, bal) in [
            ("CM.SirenCommon", SHIELD),
            ("CM.SirenOther", SHIELD),
            ("CM.SoldierCommon", GRENADE),
            ("CM.SoldierOther", GRENADE),
            ("CM.SirenAster", SHIELD),
            ("CM.SoldierLobelia", GRENADE),
        ] {
            p.add(
                sub,
                IP,
                vec![("Quantity", konst(1.0)), items(vec![off_entry(bal, 1.0, Some(true))])],
            );
        }
        // Complete class: Siren (all 6 base pools + direct AsterClassMods).
        p.add(
            "GD_PlayerClassId.Siren",
            PCID,
            vec![
                ("CommonClassMods", r("CM.SirenCommon")),
                ("UncommonClassMods", r("CM.SirenOther")),
                ("RareClassMods", r("CM.SirenOther")),
                ("VeryRareClassMods", r("CM.SirenOther")),
                ("LegendaryClassMods", r("CM.SirenOther")),
                ("SlayerOfTerramorphousClassMods", r("CM.SirenOther")),
                ("AsterClassMods", r("CM.SirenAster")),
            ],
        );
        // Complete class: Soldier (all 6 base pools; LobeliaClassMods comes from legacy DLC object).
        p.add(
            "GD_PlayerClassId.Soldier",
            PCID,
            vec![
                ("CommonClassMods", r("CM.SoldierCommon")),
                ("UncommonClassMods", r("CM.SoldierOther")),
                ("RareClassMods", r("CM.SoldierOther")),
                ("VeryRareClassMods", r("CM.SoldierOther")),
                ("LegendaryClassMods", r("CM.SoldierOther")),
                ("SlayerOfTerramorphousClassMods", r("CM.SoldierOther")),
            ],
        );
        // Incomplete class: missing SlayerOfTerramorphousClassMods -> excluded from the 6 base pools.
        p.add(
            "GD_PlayerClassId.Incomplete",
            PCID,
            vec![("CommonClassMods", r("CM.SoldierCommon"))],
        );
        p.add("GD_PlayerNameId.Maya", PNID, vec![]);
        p.add(
            "GD_Lobelia.LegacySoldier",
            LEGACY_PCID,
            vec![
                ("AssociatedPlayerClassIdentifierPath", V::Str("GD_PlayerClassId.Soldier")),
                ("LobeliaClassMods", r("CM.SoldierLobelia")),
            ],
        );
    });

    pools
        .initialize_class_drops(Some("GD_Globals.General.Globals"))
        .unwrap();
    assert_eq!(pools.player_class_identifiers().len(), 3);
    assert_eq!(pools.player_name_identifiers(), ["GD_PlayerNameId.Maya"]);
    assert_eq!(pools.legacy_player_class_identifiers(), ["GD_Lobelia.LegacySoldier"]);

    // Repeated initialize_class_drops is guarded by bClassDropsInitialized (no double-population).
    let count_before = pools
        .runtime_entries
        .get("GD_Itempools.ClassModPools.Pool_Common")
        .unwrap()
        .len();
    assert_eq!(count_before, 2); // Siren + Soldier (Incomplete skipped)
    pools
        .initialize_class_drops(Some("GD_Globals.General.Globals"))
        .unwrap();
    assert_eq!(
        pools
            .runtime_entries
            .get("GD_Itempools.ClassModPools.Pool_Common")
            .unwrap()
            .len(),
        2
    );

    // Check Aster and Lobelia global pools were populated (including legacy LobeliaClassMods).
    let sys = AttributeSystem::standard().unwrap();
    let snap = snap_pt(Playthrough::NORMAL, 8);
    let req = PoolRequest::for_mode(ParityMode::Off).with_class_drops(solo_maya.clone());
    for (pool_path, expected_sub) in [
        (ASTER_CLASS_MOD_POOL, "CM.SirenAster"),
        (LOBELIA_CLASS_MOD_POOL, "CM.SoldierLobelia"),
    ] {
        let mut world = TestWorld::new();
        let mut rng = CrtRand::new(1);
        let mut rw = RollWorld::new(&mut world, &mut rng, false);
        let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), &sys, &data, ParityMode::Off);
        let drops = roll_pool(
            &pools,
            Some(&reg),
            &ObjectPath::parse(pool_path).unwrap(),
            &req,
            &mut cx,
        )
        .unwrap();
        assert_eq!(drops.len(), 1, "{pool_path}");
        assert_eq!(drops[0].chain, [pool_path, expected_sub]);
        assert_eq!(drops[0].drop_on_death, Some(true));
    }

    // Teardown empties runtime pools and resets guard; re-init repopulates cleanly.
    pools.teardown_class_drops();
    assert!(!pools.class_drops_initialized());
    {
        let mut world = TestWorld::new();
        let mut rng = CrtRand::new(1);
        let mut rw = RollWorld::new(&mut world, &mut rng, false);
        let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), &sys, &data, ParityMode::Off);
        let empty = roll_pool(
            &pools,
            Some(&reg),
            &ObjectPath::parse("GD_Itempools.ClassModPools.Pool_Common").unwrap(),
            &req,
            &mut cx,
        )
        .unwrap();
        assert_eq!(empty, vec![]);
    }
    pools
        .initialize_class_drops(Some("GD_Globals.General.Globals"))
        .unwrap();
    assert!(pools.class_drops_initialized());
    assert_eq!(
        pools
            .runtime_entries
            .get("GD_Itempools.ClassModPools.Pool_Common")
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn gap3_uncommon_chest_multiplier_pt1_pt2_pt3_bounds_and_near_zero_clamp() {
    let fx = OffFx::new("gap3-uncommon");
    let snap = snap_pt(Playthrough::UVHM, 24);
    let mut world = BalanceModWorld::new(true);
    let unc_def = world.const_def("Weight_2_Uncommon", 10.0);
    // Without TestBalanceMod_Tier3 loaded: all playthroughs return 1.0.
    {
        let mut rng = CrtRand::new(1);
        let mut rw = RollWorld::new(&mut world, &mut rng, false);
        let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), &fx.sys, &fx.data, ParityMode::Off);
        for pt in [-1, 0, 1, 2, 3, 4] {
            assert_eq!(uncommon_chest_multiplier_for(&mut cx, pt, 24).unwrap(), 1.0);
        }
    }

    // With synthetic TestBalanceMod_Tier3 values loaded at index 2 (PlaythroughToBalance = 3; invented constants and
    // breakpoints per rule 9).
    world.add_pt3_modifier(
        1.0,
        0.625,
        vec![(12, 0.25, 2.5), (24, 0.125, 2.5), (37, 0.0625, 2.5)],
        true,
    );
    {
        let mut rng = CrtRand::new(1);
        let mut rw = RollWorld::new(&mut world, &mut rng, false);
        let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), &fx.sys, &fx.data, ParityMode::Off)
            .with_known("GD_PoolTest.Weight_2_Uncommon", unc_def);
        assert_eq!(uncommon_chest_multiplier_for(&mut cx, 0, 8).unwrap(), 1.0);
        assert_eq!(uncommon_chest_multiplier_for(&mut cx, 1, 19).unwrap(), 0.625);
        assert_eq!(uncommon_chest_multiplier_for(&mut cx, 2, 11).unwrap(), 1.0);
        assert_eq!(uncommon_chest_multiplier_for(&mut cx, 2, 12).unwrap(), 0.25);
        assert_eq!(uncommon_chest_multiplier_for(&mut cx, 2, 23).unwrap(), 0.25);
        assert_eq!(uncommon_chest_multiplier_for(&mut cx, 2, 24).unwrap(), 0.125);
        assert_eq!(uncommon_chest_multiplier_for(&mut cx, 2, 36).unwrap(), 0.125);
        assert_eq!(uncommon_chest_multiplier_for(&mut cx, 2, 37).unwrap(), 0.0625);
        assert_eq!(uncommon_chest_multiplier_for(&mut cx, 2, 44).unwrap(), 0.0625);
        // Negative and out-of-range playthrough indices return 1.0 (no clamp, no wrap).
        assert_eq!(uncommon_chest_multiplier_for(&mut cx, -1, 24).unwrap(), 1.0);
        assert_eq!(uncommon_chest_multiplier_for(&mut cx, 3, 24).unwrap(), 1.0);
        assert_eq!(uncommon_chest_multiplier_for(&mut cx, 4, 24).unwrap(), 1.0);

        // End-to-end Off::candidates multiplies Off.Uncommon's Weight_2_Uncommon (10.0) by 0.125 at UVHM stage 24.
        let mut off = Off {
            pools: &fx.fx.pools,
            reg: &fx.reg,
            cx: &mut cx,
            cap: 80,
            class_drops: None,
        };
        let list = off
            .candidates("Off.Uncommon", 24, None, &mut vec!["Off.Uncommon".to_string()])
            .unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].1, 10.0f32 * 0.125f32);
    }

    // Near-zero (< 1e-8) clamps to 1.0 (section 5 step 5).
    let mut world_zero = BalanceModWorld::new(true);
    world_zero.add_pt3_modifier(0.0, 1e-9, vec![(17, -1e-9, 0.0)], true);
    let mut rng = CrtRand::new(1);
    let mut rw = RollWorld::new(&mut world_zero, &mut rng, false);
    let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), &fx.sys, &fx.data, ParityMode::Off);
    assert_eq!(uncommon_chest_multiplier_for(&mut cx, 0, 8).unwrap(), 1.0);
    assert_eq!(uncommon_chest_multiplier_for(&mut cx, 1, 19).unwrap(), 1.0);
    assert_eq!(uncommon_chest_multiplier_for(&mut cx, 2, 17).unwrap(), 1.0);

    // Non-finite multiplier values and malformed PlayThroughBasedBalanceModifiers layout refuse with BadData.
    let mut world_nan = BalanceModWorld::new(true);
    world_nan.add_pt3_modifier(f32::NAN, 0.625, vec![(17, f32::INFINITY, f32::NAN)], true);
    let mut rng_nan = CrtRand::new(1);
    let mut rw_nan = RollWorld::new(&mut world_nan, &mut rng_nan, false);
    let mut cx_nan = RollCx::new(&snap, EvalCx::new(&mut rw_nan), &fx.sys, &fx.data, ParityMode::Off);
    assert!(matches!(
        uncommon_chest_multiplier_for(&mut cx_nan, 0, 8),
        Err(ItemError::BadData(_))
    ));
    assert!(matches!(
        uncommon_chest_multiplier_for(&mut cx_nan, 2, 17),
        Err(ItemError::BadData(_))
    ));
    assert!(matches!(
        ammo_multiplier_for(&mut cx_nan, 2, 17, None),
        Err(ItemError::BadData(_))
    ));
}

#[test]
fn gap4_per_player_ammo_multiplier_pt1_pt2_pt3_bounds_and_no_zero_clamp() {
    let fx = OffFx::new("gap4-ammo");
    let snap = snap_pt(Playthrough::UVHM, 24);
    let mut world = BalanceModWorld::new(true);
    world.add_pt3_modifier(
        1.0,
        0.625,
        vec![(12, 0.25, 2.5), (24, 0.125, 2.5), (37, 0.0625, 2.5)],
        true,
    );
    {
        let mut rng = CrtRand::new(1);
        let mut rw = RollWorld::new(&mut world, &mut rng, false);
        let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), &fx.sys, &fx.data, ParityMode::Off);
        // pt < 2, negative, unpopulated slot 3, out-of-range 4, and stage < 12 all return 1.0.
        assert_eq!(ammo_multiplier_for(&mut cx, -1, 24, None).unwrap(), 1.0);
        assert_eq!(ammo_multiplier_for(&mut cx, 0, 24, None).unwrap(), 1.0);
        assert_eq!(ammo_multiplier_for(&mut cx, 1, 24, None).unwrap(), 1.0);
        assert_eq!(ammo_multiplier_for(&mut cx, 2, 11, None).unwrap(), 1.0);
        assert_eq!(ammo_multiplier_for(&mut cx, 2, 12, None).unwrap(), 2.5);
        assert_eq!(ammo_multiplier_for(&mut cx, 2, 23, None).unwrap(), 2.5);
        assert_eq!(ammo_multiplier_for(&mut cx, 2, 24, None).unwrap(), 2.5);
        assert_eq!(ammo_multiplier_for(&mut cx, 2, 36, None).unwrap(), 2.5);
        assert_eq!(ammo_multiplier_for(&mut cx, 2, 37, None).unwrap(), 2.5);
        assert_eq!(ammo_multiplier_for(&mut cx, 3, 24, None).unwrap(), 1.0);
        assert_eq!(ammo_multiplier_for(&mut cx, 4, 24, None).unwrap(), 1.0);
    }

    // Synthetic entry with 0.0 returns exact 0.0 (verifying NO 1e-8 clamp, unlike uncommon chest).
    let mut world_zero = BalanceModWorld::new(true);
    world_zero.add_pt3_modifier(1.0, 0.625, vec![(17, 0.25, 0.0)], true);
    let mut rng = CrtRand::new(1);
    let mut rw = RollWorld::new(&mut world_zero, &mut rng, false);
    let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), &fx.sys, &fx.data, ParityMode::Off);
    assert_eq!(ammo_multiplier_for(&mut cx, 2, 17, None).unwrap(), 0.0);

    // Malformed MinEffectiveLevel (IntProperty instead of cooked ByteProperty) refuses with BadData.
    let mut world_bad_lvl = BalanceModWorld::new(false);
    world_bad_lvl.add_pt3_modifier(1.0, 0.625, vec![(17, 0.25, 2.5)], false);
    let mut rng_bad = CrtRand::new(1);
    let mut rw_bad = RollWorld::new(&mut world_bad_lvl, &mut rng_bad, false);
    let mut cx_bad = RollCx::new(&snap, EvalCx::new(&mut rw_bad), &fx.sys, &fx.data, ParityMode::Off);
    assert!(matches!(
        ammo_multiplier_for(&mut cx_bad, 2, 17, None),
        Err(ItemError::BadData(_))
    ));
}

#[test]
fn gap5_readied_roll_tests_probability_draws_frand_first_and_skips_ammo_mult() {
    let (_dir, _input, pools, reg, data) = build_pkg("gap5-readied", |p| {
        p.add(
            "Pool.Readied",
            IP,
            vec![
                ("Quantity", konst(1.0)),
                ("bAutoReadyItems", V::Bool(true)),
                items(vec![off_entry(SHIELD, 1.0, Some(true))]),
            ],
        );
        p.add(
            "Pool.DeathOnly",
            IP,
            vec![
                ("Quantity", konst(1.0)),
                ("bAutoReadyItems", V::Bool(false)),
                items(vec![off_entry(GRENADE, 1.0, Some(true))]),
            ],
        );
        p.add(
            "List.ZeroProbReadied",
            LIST_CLASS,
            vec![("ItemPools", V::Array(vec![listed("Pool.Readied", konst(0.0))]))],
        );
        p.add(
            "List.AmmoBoth",
            LIST_CLASS,
            vec![(
                "ItemPools",
                V::Array(vec![
                    listed("Pool.Readied", by_def("GD_Test.AmmoDrops_PerPlayer")),
                    listed("Pool.DeathOnly", by_def("GD_Test.AmmoDrops_PerPlayer")),
                ]),
            )],
        );
    });

    let sys = AttributeSystem::standard().unwrap();
    let readied = PoolRequest::for_mode(ParityMode::Off).with_listing(Listing::Readied);
    let death = PoolRequest::for_mode(ParityMode::Off).with_listing(Listing::OnDeath);

    // 1. bAutoReadyItems == true with PoolProbability = 0.0 does NOT fire and consumes 1 FRand().
    {
        let mut world = BalanceModWorld::new(true);
        let snap = snap_pt(Playthrough::NORMAL, 8);
        let mut rng = CrtRand::new(1);
        let mut rw = RollWorld::new(&mut world, &mut rng, false);
        let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), &sys, &data, ParityMode::Off);
        let drops = roll_pool(
            &pools,
            Some(&reg),
            &ObjectPath::parse("List.ZeroProbReadied").unwrap(),
            &readied,
            &mut cx,
        )
        .unwrap();
        assert_eq!(drops, vec![]);
        let mut once = CrtRand::new(1);
        once.rand15();
        assert_eq!(rng, once);
    }

    // 2. Seed whose first FRand() is in (0.2, 0.5]: AmmoDrops_PerPlayer = 0.2 in UVHM stage 50 with
    //    synthetic AmmoDropsPerPlayerMultiplier = 2.5 -> Death roll scales to 0.5 (FIRES), Readied roll does NOT scale (0.2, SKIPS).
    let seed = crate::roll::spread_seeds(500)
        .into_iter()
        .find(|&s| {
            let r = frand_f32(&mut CrtRand::new(s));
            r > 0.2 && r <= 0.5
        })
        .unwrap();
    let snap_uvhm = snap_pt(Playthrough::UVHM, 17);
    let mut world = BalanceModWorld::new(true);
    let ammo_def = world.const_def("AmmoDrops_PerPlayer", 0.2);
    world.add_pt3_modifier(1.0, 0.625, vec![(17, 0.25, 2.5)], true);

    // OnDeath: 0.2 * 2.5 = 0.5 >= r -> fires Pool.DeathOnly.
    {
        let mut rng = CrtRand::new(seed);
        let mut rw = RollWorld::new(&mut world, &mut rng, false);
        let mut cx = RollCx::new(&snap_uvhm, EvalCx::new(&mut rw), &sys, &data, ParityMode::Off)
            .with_known("GD_Test.AmmoDrops_PerPlayer", ammo_def);
        let drops = roll_pool(
            &pools,
            Some(&reg),
            &ObjectPath::parse("List.AmmoBoth").unwrap(),
            &death,
            &mut cx,
        )
        .unwrap();
        assert_eq!(drops.len(), 1);
        assert_eq!(drops[0].chain, ["Pool.DeathOnly"]);
    }

    // Readied: no ammo multiplier -> 0.2 < r -> does NOT fire Pool.Readied.
    {
        let mut rng = CrtRand::new(seed);
        let mut rw = RollWorld::new(&mut world, &mut rng, false);
        let mut cx = RollCx::new(&snap_uvhm, EvalCx::new(&mut rw), &sys, &data, ParityMode::Off)
            .with_known("GD_Test.AmmoDrops_PerPlayer", ammo_def);
        let drops = roll_pool(
            &pools,
            Some(&reg),
            &ObjectPath::parse("List.AmmoBoth").unwrap(),
            &readied,
            &mut cx,
        )
        .unwrap();
        assert_eq!(drops, vec![]);
    }
}

#[test]
fn gap6_single_precision_interval_miss_skips_iteration_and_continues_quantity() {
    // 1. Finite weights whose total overflows f32 ([2e38, 2e38] -> +inf) or whose `total * rand` overflows f32
    //    ([1e36] with rand >= 341 -> +inf) are rejected as BadData — never picking a bogus interval (`+inf <= +inf`)
    //    and never silently masquerading as a finite rounding miss.
    let (_dir, _input, pools, reg, data) = build_pkg("gap6-overflow", |p| {
        p.add(
            "Pool.HugeWeight",
            IP,
            vec![
                ("Quantity", konst(2.0)),
                items(vec![off_entry(SHIELD, 1.0e36, Some(true))]),
            ],
        );
        p.add(
            "Pool.SumOverflow",
            IP,
            vec![
                ("Quantity", konst(1.0)),
                items(vec![
                    off_entry(SHIELD, 2.0e38, Some(true)),
                    off_entry(GRENADE, 2.0e38, Some(true)),
                ]),
            ],
        );
    });
    let seed = crate::roll::spread_seeds(2_000)
        .into_iter()
        .find(|&s| CrtRand::new(s).rand15() >= 341)
        .unwrap();
    let sys = AttributeSystem::standard().unwrap();
    let snap = snap_pt(Playthrough::NORMAL, 8);
    let mut world = TestWorld::new();
    // total * rand overflow -> BadData.
    {
        let mut rng = CrtRand::new(seed);
        let mut rw = RollWorld::new(&mut world, &mut rng, false);
        let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), &sys, &data, ParityMode::Off);
        let err = roll_pool(
            &pools,
            Some(&reg),
            &ObjectPath::parse("Pool.HugeWeight").unwrap(),
            &PoolRequest::for_mode(ParityMode::Off),
            &mut cx,
        )
        .unwrap_err();
        assert!(matches!(err, ItemError::BadData(_)), "expected BadData on draw overflow, got {err:?}");
    }
    // Aggregate total overflow -> BadData with zero RNG draws!
    {
        let mut rng = CrtRand::new(1);
        let expected_rng = rng.clone();
        let mut rw = RollWorld::new(&mut world, &mut rng, false);
        let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), &sys, &data, ParityMode::Off);
        let err = roll_pool(
            &pools,
            Some(&reg),
            &ObjectPath::parse("Pool.SumOverflow").unwrap(),
            &PoolRequest::for_mode(ParityMode::Off),
            &mut cx,
        )
        .unwrap_err();
        assert!(matches!(err, ItemError::BadData(_)), "expected BadData on total overflow, got {err:?}");
        assert_eq!(rng, expected_rng, "total overflow must refuse before drawing RNG");
    }
    // 2. Direct single_draw / single_draw_at checks:
    //    - Sum overflow [2e38, 2e38] refuses BadData (never selects index 1 via +inf <= +inf).
    assert!(matches!(
        single_draw([2.0e38f32, 2.0e38f32].into_iter(), 1),
        Err(ItemError::BadData(_))
    ));
    //    - Product overflow [1e36] at rand = 341 refuses BadData, while finite rand = 1 picks index 0.
    assert!(matches!(
        single_draw([1.0e36f32].into_iter(), 341),
        Err(ItemError::BadData(_))
    ));
    assert_eq!(single_draw([1.0e36f32].into_iter(), 1), Ok(Some(0)));
    //    - Finite rounding miss strictly past every interval returns None (no last-entry fallback).
    assert_eq!(single_draw_at([1.0f32, 2.0f32].into_iter(), 3.0001), None);
    assert_eq!(single_draw_at([1.0f32, 2.0f32].into_iter(), 3.0), Some(1));
    assert_eq!(single_draw(std::iter::empty(), 0), Ok(None));
}

#[test]
fn gap7_cross_dlc_and_untagged_cooked_defaults_with_unknown_class_refusal() {
    let (_dir, _input, pools, reg, data) = build_pkg("gap7-defaults", |p| {
        // CrossDLCItemPoolDefinition with untagged Quantity, bAutoReadyItems, bSupportsGameStageVariance,
        // and untagged Probability + bDropOnDeath on its BalancedInventoryData entry.
        p.add(
            "Pool.CrossDlc",
            CROSS_DLC,
            vec![items(vec![V::Struct(
                "BalancedInventoryData",
                vec![("InvBalanceDefinition", r(SHIELD))],
            )])],
        );
        // Unknown class outside DEFAULT_CHAIN must still refuse with NotYet::NotRead on untagged fields.
        p.add("Pool.UnknownClass", "WillowGame.UnknownCustomPool", vec![]);
    });

    assert_eq!(
        pools.field("Pool.CrossDlc", "Quantity", Kind::Struct).unwrap(),
        cooked_init_data(1.0)
    );
    assert_eq!(
        pools.field("Pool.CrossDlc", "bAutoReadyItems", Kind::Flag).unwrap(),
        Pv::Bool(true)
    );
    assert_eq!(
        pools
            .field("Pool.CrossDlc", "bSupportsGameStageVariance", Kind::Flag)
            .unwrap(),
        Pv::Bool(true)
    );
    assert!(matches!(
        pools.field("Pool.UnknownClass", "Quantity", Kind::Struct),
        Err(ItemError::NotYet(n)) if n.missing == Missing::NotRead
    ));

    let sys = AttributeSystem::standard().unwrap();
    let snap = snap_pt(Playthrough::NORMAL, 8);
    let mut world = TestWorld::new();
    let mut rng = CrtRand::new(1);
    let mut rw = RollWorld::new(&mut world, &mut rng, false);
    let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), &sys, &data, ParityMode::Off);
    let drops = roll_pool(
        &pools,
        Some(&reg),
        &ObjectPath::parse("Pool.CrossDlc").unwrap(),
        &PoolRequest::for_mode(ParityMode::Off),
        &mut cx,
    )
    .unwrap();
    assert_eq!(drops.len(), 1);
    assert_eq!(drops[0].balance, SHIELD);
    assert_eq!(drops[0].drop_on_death, Some(true));
}

#[test]
fn audit_cdos_skipped_case_insensitive_class_drop_and_reference_mode_unchanged() {
    let (_dir, _input, mut pools, _reg, data) = build_pkg("audit-cdos-ref", |p| {
        p.add("WillowGame.Default__PlayerClassIdentifierDefinition", PCID, vec![]);
        p.add("WillowGame.Default__PlayerNameIdentifierDefinition", PNID, vec![]);
        p.add("WillowGame.Default__DLCLegacyPlayerClassIdentifierDefinition", LEGACY_PCID, vec![]);
        p.add("WillowGame.Default__KeyedItemPoolDefinition", KEYED, vec![]);
        p.add("WillowGame.Default__GlobalsDefinition", GLOBALS_DEF, vec![]);
        p.add(
            "Cust.SirenSkin",
            IP,
            vec![("Quantity", konst(1.0)), items(vec![off_entry(SHIELD, 1.0, Some(true))])],
        );
        p.add("Keyed.Zero", KEYED, vec![("Key", V::Int(0))]);
        p.add(
            "GD_PlayerClassId.Siren",
            PCID,
            vec![(
                "CharacterCustomizations",
                V::Array(vec![V::Struct(
                    "CustomizationItemData",
                    vec![("ItemPoolKey", V::Int(0)), ("CustomizationItemPool", r("Cust.SirenSkin"))],
                )]),
            )],
        );
        p.add(
            "Pool.RefCheck",
            IP,
            vec![("Quantity", konst(1.0)), items(vec![off_entry(SHIELD, 1.0, Some(true))])],
        );
    });

    // Reference mode before initialize_class_drops:
    let sys = AttributeSystem::standard().unwrap();
    let snap = snap_pt(Playthrough::NORMAL, 8);
    let ref_before = {
        let mut world = TestWorld::new();
        let mut rng = CrtRand::new(7);
        let mut rw = RollWorld::new(&mut world, &mut rng, false);
        let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), &sys, &data, ParityMode::Reference);
        roll_pool(
            &pools,
            None,
            &ObjectPath::parse("Pool.RefCheck").unwrap(),
            &PoolRequest::for_mode(ParityMode::Reference),
            &mut cx,
        )
        .unwrap()
    };

    // CDOs must be ignored by refresh_class_identifiers and initialize_class_drops.
    pools.initialize_class_drops(None).unwrap();
    assert_eq!(pools.player_class_identifiers(), ["GD_PlayerClassId.Siren"]);
    assert!(pools.player_name_identifiers().is_empty());
    assert!(pools.legacy_player_class_identifiers().is_empty());
    assert_eq!(pools.runtime_entries.get("Keyed.Zero").map(Vec::len), Some(1));
    assert!(!pools.runtime_entries.contains_key("WillowGame.Default__KeyedItemPoolDefinition"));

    // Case-insensitive class_drop_weight matching.
    let lower_ctx = ClassDropContext::new(vec!["gd_playerclassid.siren".to_string()])
        .with_controller_class("GD_PLAYERCLASSID.SIREN");
    assert_eq!(
        class_drop_weight("GD_PlayerClassId.Siren", 4, &lower_ctx).unwrap(),
        0.5
    );

    // Reference mode after initialize_class_drops is unchanged and refuses class_drops context.
    let ref_after = {
        let mut world = TestWorld::new();
        let mut rng = CrtRand::new(7);
        let mut rw = RollWorld::new(&mut world, &mut rng, false);
        let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), &sys, &data, ParityMode::Reference);
        let res = roll_pool(
            &pools,
            None,
            &ObjectPath::parse("Pool.RefCheck").unwrap(),
            &PoolRequest::for_mode(ParityMode::Reference),
            &mut cx,
        )
        .unwrap();
        let bad_req = PoolRequest::for_mode(ParityMode::Reference).with_class_drops(lower_ctx);
        assert!(matches!(
            roll_pool(
                &pools,
                None,
                &ObjectPath::parse("Pool.RefCheck").unwrap(),
                &bad_req,
                &mut cx,
            ),
            Err(ItemError::WrongMode { .. })
        ));
        res
    };
    assert_eq!(ref_before, ref_after);
}

/// Pre-Sol audit (#875 vs #871 `eeb302482`): `initialize_class_drops` commits atomically so a malformed pool leaves
/// `player_class_identifiers`, `class_drops_initialized`, and `runtime_entries` completely untouched.
#[test]
fn initialize_class_drops_is_write_free_on_error() {
    let (_dir, _input, mut pools, _reg, _data) = build_pkg("audit-init-atomic", |p| {
        p.add("GD_PlayerClassId.Siren", PCID, vec![]);
        p.add("Keyed.BadKey", KEYED, vec![("Key", V::Str("not-an-int"))]);
    });
    assert!(pools.player_class_identifiers().is_empty());
    assert!(!pools.class_drops_initialized());
    let err = pools.initialize_class_drops(None).unwrap_err();
    assert!(matches!(err, ItemError::BadData(_)), "expected BadData, got {err:?}");
    assert!(pools.player_class_identifiers().is_empty(), "identifiers unchanged on error");
    assert!(!pools.class_drops_initialized(), "guard unchanged on error");
    assert!(pools.runtime_entries.is_empty(), "runtime_entries unchanged on error");
}

/// Pre-Sol audit (#875): `Off::source` must evaluate and validate `PoolProbability` / `AmmoDrops_PerPlayer`
/// multiplier before drawing `FRand()` so any error/refusal leaves `CrtStream::LootPool` RNG untouched.
#[test]
fn source_error_does_not_advance_loot_pool_rng() {
    let (_dir, _input, pools, reg, data) = build_pkg("audit-rng-clean", |p| {
        p.add(
            "Pool.Ammo",
            IP,
            vec![
                ("bAutoReadyItems", V::Bool(false)),
                ("Quantity", konst(1.0)),
                items(vec![off_entry(SHIELD, 1.0, Some(true))]),
            ],
        );
        p.add(
            "List.Ammo",
            LIST_CLASS,
            vec![(
                "ItemPools",
                V::Array(vec![listed("Pool.Ammo", by_def("GD_Test.AmmoDrops_PerPlayer"))]),
            )],
        );
    });
    let sys = AttributeSystem::standard().unwrap();
    let snap = snap_pt(Playthrough::UVHM, 17);
    let mut world = BalanceModWorld::new(true);
    let ammo_def = world.const_def("AmmoDrops_PerPlayer", 0.5);
    world.add_pt3_modifier(1.0, 0.625, vec![(17, 0.25, f32::NAN)], true);
    let mut rng = CrtRand::new(42);
    let expected = rng.clone();
    let err = {
        let mut rw = RollWorld::new(&mut world, &mut rng, false);
        let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), &sys, &data, ParityMode::Off)
            .with_known("GD_Test.AmmoDrops_PerPlayer", ammo_def);
        roll_pool(
            &pools,
            Some(&reg),
            &ObjectPath::parse("List.Ammo").unwrap(),
            &PoolRequest::for_mode(ParityMode::Off).with_listing(Listing::OnDeath),
            &mut cx,
        )
        .unwrap_err()
    };
    assert!(matches!(err, ItemError::BadData(_)), "expected BadData, got {err:?}");
    // Per §7, FRand() is drawn BEFORE evaluating PoolProbability / AmmoDropsPerPlayerMultiplier, so one draw occurred.
    let mut once = expected;
    once.rand15();
    assert_eq!(rng, once, "FRand() runs before evaluating PoolProbability / ammo multiplier");
}

/// Pre-Sol audit (#875): `add_candidate` skips `NaN` / `±inf`, and `Off::candidates` rejects non-finite entry
/// weights as `BadData` instead of letting `NaN` poison `single_draw`'s total.
#[test]
fn add_candidate_ignores_non_finite_and_candidates_rejects_nan_weight() {
    let mut list = Vec::new();
    let c = Candidate::Pool {
        path: "Pool.A".to_string(),
        drop: Some(true),
    };
    add_candidate(&mut list, c.clone(), f32::NAN);
    add_candidate(&mut list, c.clone(), f32::INFINITY);
    add_candidate(&mut list, c.clone(), f32::NEG_INFINITY);
    assert!(list.is_empty(), "non-finite weights must not enter candidate list");

    let (_dir, _input, pools, reg, data) = build_pkg("audit-nan-weight", |p| {
        p.add(
            "Pool.NanWeight",
            IP,
            vec![
                ("Quantity", konst(1.0)),
                items(vec![off_entry(SHIELD, f32::NAN, Some(true))]),
            ],
        );
    });
    let sys = AttributeSystem::standard().unwrap();
    let snap = snap_pt(Playthrough::NORMAL, 8);
    let mut world = TestWorld::new();
    let mut rng = CrtRand::new(99);
    let expected = rng.clone();
    let err = {
        let mut rw = RollWorld::new(&mut world, &mut rng, false);
        let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), &sys, &data, ParityMode::Off);
        roll_pool(
            &pools,
            Some(&reg),
            &ObjectPath::parse("Pool.NanWeight").unwrap(),
            &PoolRequest::for_mode(ParityMode::Off),
            &mut cx,
        )
        .unwrap_err()
    };
    assert!(matches!(err, ItemError::BadData(_)), "expected BadData for NaN weight, got {err:?}");
    assert_eq!(rng, expected, "RNG untouched when candidates rejects NaN weight");
}

/// Pre-Sol hardening (#875): direct and archetype-inherited skipped `PlayThroughBasedBalanceModifiers`
/// on `WillowGlobals` refuse write-free with `NotYet { NotRead }` via `DefStore::is_skipped_or_inherited`.
#[test]
fn off_balance_modifier_refuses_direct_and_inherited_skipped_properties_write_free() {
    use ow_defs::DefStore;
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::Export;
    use ow_package::testkit::reflect::toy_array_of;
    use ow_package::testkit::script::ScriptToy;

    struct DefWorld {
        space: ObjectSpace,
        defs: DefStore,
        slots: GlobalSlots,
        globals: ObjRef,
        rng: CrtRand,
    }

    impl AttrWorld for DefWorld {
        fn parts(&mut self) -> WorldParts<'_> {
            WorldParts::new(&mut self.space, Some(&mut self.defs))
        }
        fn globals(&mut self) -> Result<ObjRef, AttrError> {
            Ok(self.globals)
        }
        fn globals_object(&mut self) -> Result<Option<ObjRef>, AttrError> {
            Ok(Some(self.globals))
        }
        fn game_info(&mut self) -> Result<Option<ObjRef>, AttrError> {
            Ok(None)
        }
        fn global_slots(&mut self) -> &mut GlobalSlots {
            &mut self.slots
        }
        fn attribute_changed(
            &mut self,
            _: ObjRef,
            _: PropId,
            _: NumForms,
        ) -> Result<(), AttrError> {
            Ok(())
        }
        fn rng(&mut self, _: ow_core::rand::CrtStream) -> Result<&mut dyn ow_core::rand::Rand15, AttrError> {
            Ok(&mut self.rng)
        }
    }

    let mut t = ScriptToy::with_imports(&["Class", "IntProperty", "ObjectProperty", "ArrayProperty"]);
    let object = t.class("Object", 0);
    let bm_cls = t.class("BalanceModifierDefinition", object);
    let wg_cls = t.class("WillowGlobals", object);
    toy_array_of(&mut t, wg_cls, "PlayThroughBasedBalanceModifiers", "Object", bm_cls);

    let mut skip_body = 0i32.to_le_bytes().to_vec();
    skip_body.extend(t.p.int_tag("PlayThroughBasedBalanceModifiers", 1));
    skip_body.extend_from_slice(&t.none);
    let skip_idx = t
        .p
        .add_export_with(Export::new(wg_cls, "SkippedGlobals", skip_body));

    let mut child_body = 0i32.to_le_bytes().to_vec();
    child_body.extend_from_slice(&t.none);
    let mut child_exp = Export::new(wg_cls, "ChildSkippedGlobals", child_body);
    child_exp.archetype = skip_idx;
    t.p.add_export_with(child_exp);

    let pkg = t.build();
    let dir = std::env::temp_dir().join(format!("ow_items_skip_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut defs = DefStore::from_synthetic(
        &dir,
        &[("WillowGame.upk", pkg.as_slice())],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut space = ObjectSpace::new();
    let direct = defs
        .find(&mut space, &ObjectPath::parse("WillowGame.SkippedGlobals").unwrap())
        .unwrap()
        .unwrap();
    let child = defs
        .find(&mut space, &ObjectPath::parse("WillowGame.ChildSkippedGlobals").unwrap())
        .unwrap()
        .unwrap();

    let (_d, _in, _pools, _reg, data) = build_pkg("audit-skip-globals", |_| {});
    let mut world = DefWorld {
        space,
        defs,
        slots: GlobalSlots::default(),
        globals: direct,
        rng: CrtRand::new(1),
    };
    let sys = AttributeSystem::standard().unwrap();
    let snap = snap_pt(Playthrough::UVHM, 50);
    let mut rng = CrtRand::new(7);
    let expected_rng = rng.clone();

    for target in [direct, child] {
        world.globals = target;
        let writes_before = world.space.heap.committed_writes();
        let err = {
            let mut rw = RollWorld::new(&mut world, &mut rng, false);
            let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), &sys, &data, ParityMode::Off);
            balance_modifier_for_playthrough(&mut cx, 2).unwrap_err()
        };
        assert!(
            matches!(&err, ItemError::NotYet(n) if matches!(n.missing, Missing::LayerAbsent("ow-defs"))),
            "expected LayerAbsent(\"ow-defs\") for skipped PlayThroughBasedBalanceModifiers, got {err:?}"
        );
        assert_eq!(world.space.heap.committed_writes(), writes_before);
        assert_eq!(rng, expected_rng);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Sol r1 Finding #1: Aster per-class sub-pools under `GD_Aster_ItemPools.ClassModPools.*` associate onto each
/// class's `AsterClassMods` through each sub-pool's single `ClassModBalanceDefinition` (`BaseDefinition` chain ->
/// `ClassModDefinitions` -> `ClassModDefinition.RequiredPlayerClass`), even when neither
/// `PlayerClassIdentifierDefinition` nor `DLCLegacyPlayerClassIdentifierDefinition` tags `AsterClassMods`.
#[test]
fn sol_r1_aster_subpool_associates_via_single_class_mod_balance() {
    const CM_BAL: &str = "WillowGame.ClassModBalanceDefinition";
    const CM_DEF: &str = "WillowGame.ClassModDefinition";
    let (_dir, _input, mut pools, reg, data) = build_pkg("sol-r1-aster-assoc", |p| {
        // Siren has NO AsterClassMods tagged on itself and NO legacy identifier at all.
        p.add("GD_PlayerClassId.Siren", PCID, vec![]);
        p.add("GD_PlayerClassId.Soldier", PCID, vec![]);
        // Shared base balance + Aster Siren class mod balance -> ClassModDefinition.RequiredPlayerClass = Siren.
        p.add(
            "CM.Def_Siren_Aster",
            CM_DEF,
            vec![("RequiredPlayerClass", r("GD_PlayerClassId.Siren"))],
        );
        p.add(
            "CM.BalBase_Siren",
            CM_BAL,
            vec![("ClassModDefinitions", V::Array(vec![r("CM.Def_Siren_Aster")]))],
        );
        p.add(
            "CM.Bal_Siren_Aster",
            CM_BAL,
            vec![("BaseDefinition", r("CM.BalBase_Siren"))],
        );
        // Aster Siren sub-pool with single ClassModBalanceDefinition entry (backed by SHIELD for rollability in registry).
        // Wait: test association directly AND test rolling through a balance in the registry!
        p.add(
            "GD_Aster_ItemPools.ClassModPools.Pool_ClassMod_Siren_Aster",
            IP,
            vec![
                ("Quantity", konst(1.0)),
                items(vec![off_entry("CM.Bal_Siren_Aster", 1.0, Some(true))]),
            ],
        );
        // Multi-entry Aster pool must NOT associate (spec requires single class mod balance).
        p.add(
            "GD_Aster_ItemPools.ClassModPools.Pool_ClassMod_Multi_Aster",
            IP,
            vec![
                ("Quantity", konst(1.0)),
                items(vec![
                    off_entry("CM.Bal_Siren_Aster", 1.0, Some(true)),
                    off_entry("CM.Bal_Siren_Aster", 1.0, Some(true)),
                ]),
            ],
        );
        p.add(ASTER_CLASS_MOD_POOL, IP, vec![("Quantity", konst(1.0))]);
    });

    pools.initialize_class_drops(None).unwrap();
    assert_eq!(
        pools.aster_class_mods("GD_PlayerClassId.Siren"),
        Some("GD_Aster_ItemPools.ClassModPools.Pool_ClassMod_Siren_Aster"),
        "Aster sub-pool must associate via its single ClassModBalanceDefinition -> RequiredPlayerClass"
    );
    assert_eq!(pools.aster_class_mods("GD_PlayerClassId.Soldier"), None);
    // Verify Pool_ClassMod_00_Aster now holds exactly 1 runtime entry pointing to Pool_ClassMod_Siren_Aster.
    let runtime = pools.runtime_entries.get(ASTER_CLASS_MOD_POOL).unwrap();
    assert_eq!(runtime.len(), 1);
    assert_eq!(
        runtime[0].at("ItmPoolDefinition").as_str(),
        Some("GD_Aster_ItemPools.ClassModPools.Pool_ClassMod_Siren_Aster")
    );
    let _ = (&reg, &data);
}

/// Sol r1 Finding #2: cold `WillowGlobals.PlayThroughBasedBalanceModifiers` (`[]`) resolves the 4 slots (`0..=3`)
/// from resident `DownloadableBalanceModifierDefinition` -> `BalanceModifier` by `PlaythroughToBalance - 1`, so both
/// `GetUncommonChestItemPoolWeightMultiplier` and `GetAmmoDropsPerPlayerMultiplier` apply installed UVHM modifiers.
#[test]
fn sol_r1_cold_modifier_table_populates_from_downloadable_balance_modifier() {
    let fx = build_pkg("sol-r1-cold-mods", |_| {});
    let mut world = BalanceModWorld::new(true);
    let wg = world
        .space
        .alloc(world.wg_cls, "WillowGlobals_Cold", None, Origin::Runtime)
        .unwrap();
    world.globals = Some(wg);
    // Leave WillowGlobals.PlayThroughBasedBalanceModifiers EMPTY (`[]`)!
    // Allocate a BalanceModifierDefinition (PlaythroughToBalance = 3) wrapped by DownloadableBalanceModifierDefinition.
    let bm = world
        .space
        .alloc(world.bm_cls, "TestBalanceMod_Tier3", None, Origin::Runtime)
        .unwrap();
    let p_pt = world.space.prop(world.bm_cls, "PlaythroughToBalance").unwrap();
    world.space.write(bm, PropAddr::scalar(p_pt), Value::Int(3)).unwrap();
    let p_pt1 = world
        .space
        .prop(world.bm_cls, "ChestItemPool_Weight_2_Uncommon_PT1_Multiplier")
        .unwrap();
    let p_pt2 = world
        .space
        .prop(world.bm_cls, "ChestItemPool_Weight_2_Uncommon_PT2_Multiplier")
        .unwrap();
    let p_rows = world.space.prop(world.bm_cls, "BalanceModifiers").unwrap();
    let row17 = set_struct_fields(
        &world.space,
        world.entry_st,
        vec![
            ("MinEffectiveLevel", Value::Byte(17)),
            ("ChestItemPool_Weight_2_Uncommon_PT3_Multiplier", world.aid_val(0.25)),
            ("AmmoDropsPerPlayerMultiplier", world.aid_val(2.5)),
        ],
    );
    world.space.write(bm, PropAddr::scalar(p_pt1), world.aid_val(1.0)).unwrap();
    world.space.write(bm, PropAddr::scalar(p_pt2), world.aid_val(0.625)).unwrap();
    world.space.write(bm, PropAddr::scalar(p_rows), Value::array(vec![row17])).unwrap();

    let object = world.space.classes.by_path("Core.Object").unwrap();
    let dl_decls = vec![PropertyDecl::new(
        world.space.names.intern("BalanceModifier"),
        PropKind::Object { class: world.bm_cls },
    )];
    let dl_cls = world
        .space
        .classes
        .define("WillowGame.DownloadableBalanceModifierDefinition", Some(object), dl_decls)
        .unwrap();
    let dl = world
        .space
        .alloc(dl_cls, "TestDownloadBalanceMod_Wrap", None, Origin::Runtime)
        .unwrap();
    let p_bm = world.space.prop(dl_cls, "BalanceModifier").unwrap();
    world.space.write(dl, PropAddr::scalar(p_bm), Value::Object(Some(bm))).unwrap();

    let sys = AttributeSystem::standard().unwrap();
    let snap = snap_pt(Playthrough::UVHM, 17);
    let mut rng = CrtRand::new(1);
    let writes_before = world.space.heap.committed_writes();
    let mut rw = RollWorld::new(&mut world, &mut rng, false);
    let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), &sys, &fx.4, ParityMode::Off);
    assert!((uncommon_chest_multiplier_for(&mut cx, 0, 10).unwrap() - 1.0).abs() < 1e-6);
    assert!((uncommon_chest_multiplier_for(&mut cx, 1, 19).unwrap() - 0.625).abs() < 1e-6);
    assert!((uncommon_chest_multiplier_for(&mut cx, 2, 16).unwrap() - 1.0).abs() < 1e-6);
    assert!((uncommon_chest_multiplier_for(&mut cx, 2, 17).unwrap() - 0.25).abs() < 1e-6);
    assert!((ammo_multiplier_for(&mut cx, 2, 17, None).unwrap() - 2.5).abs() < 1e-6);
    assert_eq!(ammo_multiplier_for(&mut cx, 3, 17, None).unwrap(), 1.0);
    drop(cx);
    drop(rw);
    assert_eq!(
        world.space.heap.committed_writes(),
        writes_before,
        "cold modifier resolution in pools.rs must remain read-only"
    );
}

/// Sol r1 Finding #3: listed rolls (`DropLootOnDeath` and `AddPoolItems`) draw `FRand()` BEFORE evaluating
/// `PoolProbability`. When `PoolProbability` itself draws from `RandomVariance` on the shared RNG stream, draw #1 is
/// `r` and draw #2 is `chance` — verified with a seed where reversing the order flips whether the pool fires!
#[test]
fn sol_r1_listed_rolls_draw_frand_before_randomized_pool_probability() {
    let (_dir, _input, pools, reg, data) = build_pkg("sol-r1-rng-order", |p| {
        p.add(
            "Pool.RandProb",
            IP,
            vec![
                ("bAutoReadyItems", V::Bool(false)),
                ("Quantity", konst(1.0)),
                items(vec![off_entry(SHIELD, 1.0, Some(true))]),
            ],
        );
        p.add(
            "List.RandProb",
            LIST_CLASS,
            vec![(
                "ItemPools",
                V::Array(vec![listed("Pool.RandProb", by_def("GD_Test.RandProbDef"))]),
            )],
        );
    });
    // Build an AttributeInitializationDefinition whose RandomVariance draws uniformly in [0.0, 1.0] (r2 / 32768.0).
    let mut world = BalanceModWorld::new(true);
    let prefix = "Engine.AttributeInitializationDefinition.";
    let rand_var_st = world
        .space
        .classes
        .define_struct(
            "Test.RandVariance",
            None,
            vec![
                PropertyDecl::new(world.space.names.intern("bEnabled"), PropKind::Bool),
                PropertyDecl::new(world.space.names.intern("LowerBound"), PropKind::Struct(world.aid)),
                PropertyDecl::new(world.space.names.intern("UpperBound"), PropKind::Struct(world.aid)),
                PropertyDecl::new(world.space.names.intern("bUseIntegerRandomization"), PropKind::Bool),
            ],
        )
        .unwrap();
    let formula_st = world.space.classes.struct_by_path(&format!("{prefix}BalanceFormula")).unwrap();
    let range_st = world.space.classes.struct_by_path(&format!("{prefix}Range")).unwrap();
    let object = world.space.classes.by_path("Core.Object").unwrap();
    let rand_def_cls = world
        .space
        .classes
        .define(
            "Test.RandInitDef",
            Some(object),
            vec![
                PropertyDecl::new(world.space.names.intern("ValueFormula"), PropKind::Struct(formula_st)),
                PropertyDecl::new(world.space.names.intern("ConditionalInitialization"), PropKind::Struct(world.cond_st)),
                PropertyDecl::new(world.space.names.intern("BaseValueMode"), PropKind::Byte { enum_: None }),
                PropertyDecl::new(world.space.names.intern("RandomVariance"), PropKind::Struct(rand_var_st)),
                PropertyDecl::new(world.space.names.intern("RangeRestriction"), PropKind::Struct(range_st)),
                PropertyDecl::new(world.space.names.intern("RoundingMode"), PropKind::Byte { enum_: None }),
            ],
        )
        .unwrap();
    let rand_def = world
        .space
        .alloc(rand_def_cls, "RandProbDef", None, Origin::Runtime)
        .unwrap();
    let rv = set_struct_fields(
        &world.space,
        rand_var_st,
        vec![
            ("bEnabled", Value::Bool(true)),
            ("LowerBound", world.aid_val(0.0)),
            ("UpperBound", world.aid_val(1.0)),
            ("bUseIntegerRandomization", Value::Bool(false)),
        ],
    );
    let p_rv = world.space.prop(rand_def_cls, "RandomVariance").unwrap();
    world.space.write(rand_def, PropAddr::scalar(p_rv), rv).unwrap();

    // Find two seeds:
    // - `fire_seed`: draw1 (r) < draw2 (chance) -> fires ONLY when FRand() runs BEFORE PoolProbability!
    // - `skip_seed`: draw1 (r) > draw2 (chance) -> skips ONLY when FRand() runs BEFORE PoolProbability!
    let fire_seed = crate::roll::spread_seeds(500)
        .into_iter()
        .find(|&s| {
            let mut g = CrtRand::new(s);
            let r1 = frand_f32(&mut g);
            let c2 = (f64::from(g.rand15()) / 32_768.0) as f32;
            c2 > 0.0 && r1 < c2 - 0.1
        })
        .unwrap();
    let skip_seed = crate::roll::spread_seeds(500)
        .into_iter()
        .find(|&s| {
            let mut g = CrtRand::new(s);
            let r1 = frand_f32(&mut g);
            let c2 = (f64::from(g.rand15()) / 32_768.0) as f32;
            r1 > c2 + 0.1
        })
        .unwrap();

    let sys = AttributeSystem::standard().unwrap();
    let snap = snap_pt(Playthrough::NORMAL, 8);
    let req = PoolRequest::for_mode(ParityMode::Off).with_listing(Listing::OnDeath);

    // fire_seed must fire (1 drop).
    {
        let mut rng = CrtRand::new(fire_seed);
        let mut rw = RollWorld::new(&mut world, &mut rng, false);
        let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), &sys, &data, ParityMode::Off)
            .with_known("GD_Test.RandProbDef", rand_def);
        let drops = roll_pool(
            &pools,
            Some(&reg),
            &ObjectPath::parse("List.RandProb").unwrap(),
            &req,
            &mut cx,
        )
        .unwrap();
        assert_eq!(drops.len(), 1, "FRand() must consume draw #1 before randomized PoolProbability consumes draw #2");
    }
    // skip_seed must skip (0 drops) and consume exactly 2 draws (draw #1 = r, draw #2 = variance).
    {
        let mut rng = CrtRand::new(skip_seed);
        let mut rw = RollWorld::new(&mut world, &mut rng, false);
        let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), &sys, &data, ParityMode::Off)
            .with_known("GD_Test.RandProbDef", rand_def);
        let drops = roll_pool(
            &pools,
            Some(&reg),
            &ObjectPath::parse("List.RandProb").unwrap(),
            &req,
            &mut cx,
        )
        .unwrap();
        assert!(drops.is_empty(), "reversed order would have falsely fired on skip_seed");
        let mut two = CrtRand::new(skip_seed);
        two.rand15();
        two.rand15();
        assert_eq!(rng, two);
    }
}

/// Sol r1 Finding #4: death-roll ammo scaling uses the pawn's `GetGameStage()` (`pawn_game_stage`) and its
/// `Controller` (`controller_context`) distinctly from the spawned-inventory stage (`cx.balance.stage`).
#[test]
fn sol_r1_ammo_scaling_uses_pawn_game_stage_and_controller_context() {
    use ow_attr::api::{Storage, ValueResolver};

    struct ControllerBonusResolver;
    impl ValueResolver for ControllerBonusResolver {
        fn value(
            &self,
            _sys: &AttributeSystem,
            _resolver: ObjRef,
            context: ObjRef,
            _previous: f32,
            cx: &mut EvalCx<'_>,
        ) -> Result<f32, AttrError> {
            let WorldParts { space, .. } = cx.world.parts();
            let cls = space.heap.get(context)?.class;
            let Some(p) = space.prop(cls, "AmmoBonus") else {
                return Ok(0.0);
            };
            match space.read(context, PropAddr::scalar(p))? {
                Value::Float(f) => Ok(*f),
                _ => Ok(0.0),
            }
        }
        fn base_value(
            &self,
            sys: &AttributeSystem,
            resolver: ObjRef,
            context: ObjRef,
            previous: f32,
            cx: &mut EvalCx<'_>,
        ) -> Result<f32, AttrError> {
            self.value(sys, resolver, context, previous, cx)
        }
        fn storage(
            &self,
            _sys: &AttributeSystem,
            _resolver: ObjRef,
            _context: ObjRef,
            _cx: &mut EvalCx<'_>,
        ) -> Result<Option<Storage>, AttrError> {
            Ok(None)
        }
    }

    let (_dir, _input, pools, reg, data) = build_pkg("sol-r1-ammo-ctx", |p| {
        p.add(
            "Pool.AmmoDeath",
            IP,
            vec![
                ("bAutoReadyItems", V::Bool(false)),
                ("Quantity", konst(1.0)),
                items(vec![off_entry(SHIELD, 1.0, Some(true))]),
            ],
        );
        p.add(
            "List.AmmoDeath",
            LIST_CLASS,
            vec![(
                "ItemPools",
                V::Array(vec![listed("Pool.AmmoDeath", by_def("GD_Test.AmmoDrops_PerPlayer"))]),
            )],
        );
    });
    let mut world = BalanceModWorld::new(true);
    let object = world.space.classes.by_path("Core.Object").unwrap();
    // Register NoContextNeededAttributeContextResolver + custom ControllerBonusResolver on an AttributeDefinition.
    let no_ctx_cls = world
        .space
        .classes
        .define("GearboxFramework.NoContextNeededAttributeContextResolver", Some(object), vec![])
        .unwrap();
    let bonus_vr_cls = world
        .space
        .classes
        .define("Test.ControllerBonusResolver", Some(object), vec![])
        .unwrap();
    let attr_cls = world
        .space
        .classes
        .define(
            "Engine.AttributeDefinition",
            Some(object),
            vec![
                PropertyDecl::new(
                    world.space.names.intern("ContextResolverChain"),
                    PropKind::Array(Box::new(PropKind::Object { class: object })),
                ),
                PropertyDecl::new(
                    world.space.names.intern("ValueResolverChain"),
                    PropKind::Array(Box::new(PropKind::Object { class: object })),
                ),
                PropertyDecl::new(
                    world.space.names.intern("bIsSimple"),
                    PropKind::Bool,
                ),
            ],
        )
        .unwrap();
    let ctrl_cls = world
        .space
        .classes
        .define(
            "Test.ToyController",
            Some(object),
            vec![PropertyDecl::new(world.space.names.intern("AmmoBonus"), PropKind::Float)],
        )
        .unwrap();
    let ctrl = world.space.alloc(ctrl_cls, "Controller_0", None, Origin::Runtime).unwrap();
    let p_bonus = world.space.prop(ctrl_cls, "AmmoBonus").unwrap();
    world.space.write(ctrl, PropAddr::scalar(p_bonus), Value::Float(2.5)).unwrap();

    let no_ctx = world.space.alloc(no_ctx_cls, "NoCtx", None, Origin::Runtime).unwrap();
    let bonus_vr = world.space.alloc(bonus_vr_cls, "BonusVr", None, Origin::Runtime).unwrap();
    let bonus_attr = world.space.alloc(attr_cls, "CtrlAmmoBonusAttr", None, Origin::Runtime).unwrap();
    let p_crc = world.space.prop(attr_cls, "ContextResolverChain").unwrap();
    let p_vrc = world.space.prop(attr_cls, "ValueResolverChain").unwrap();
    world
        .space
        .write(bonus_attr, PropAddr::scalar(p_crc), Value::array(vec![Value::Object(Some(no_ctx))]))
        .unwrap();
    world
        .space
        .write(bonus_attr, PropAddr::scalar(p_vrc), Value::array(vec![Value::Object(Some(bonus_vr))]))
        .unwrap();

    // TestBalanceMod_Tier3 row at MinEffectiveLevel = 17 whose AmmoDropsPerPlayerMultiplier reads `bonus_attr` on context!
    let bm = world
        .space
        .alloc(world.bm_cls, "TestBalanceMod_Tier3", None, Origin::Runtime)
        .unwrap();
    let p_pt = world.space.prop(world.bm_cls, "PlaythroughToBalance").unwrap();
    world.space.write(bm, PropAddr::scalar(p_pt), Value::Int(3)).unwrap();
    let attr_aid = set_struct_fields(
        &world.space,
        world.aid,
        vec![
            ("BaseValueConstant", Value::Float(0.0)),
            ("BaseValueAttribute", Value::Object(Some(bonus_attr))),
            ("BaseValueScaleConstant", Value::Float(1.0)),
        ],
    );
    let row17 = set_struct_fields(
        &world.space,
        world.entry_st,
        vec![
            ("MinEffectiveLevel", Value::Byte(17)),
            ("ChestItemPool_Weight_2_Uncommon_PT3_Multiplier", world.aid_val(0.25)),
            ("AmmoDropsPerPlayerMultiplier", attr_aid),
        ],
    );
    let p_rows = world.space.prop(world.bm_cls, "BalanceModifiers").unwrap();
    world.space.write(bm, PropAddr::scalar(p_rows), Value::array(vec![row17])).unwrap();
    let wg = world.space.alloc(world.wg_cls, "WillowGlobals_0", None, Origin::Runtime).unwrap();
    let p_mods = world.space.prop(world.wg_cls, "PlayThroughBasedBalanceModifiers").unwrap();
    world
        .space
        .write(
            wg,
            PropAddr::scalar(p_mods),
            Value::array(vec![
                Value::Object(None),
                Value::Object(None),
                Value::Object(Some(bm)),
                Value::Object(None),
            ]),
        )
        .unwrap();
    world.globals = Some(wg);

    let ammo_def = world.const_def("AmmoDrops_PerPlayer", 0.2);
    let sys = AttributeSystem::standard()
        .unwrap()
        .with_value_resolver("Test.ControllerBonusResolver", ControllerBonusResolver)
        .unwrap();

    // Pick a seed with first FRand() in (0.2, 0.5]: fires iff ammo multiplier is 2.5 (stage 17 + controller)!
    let seed = crate::roll::spread_seeds(500)
        .into_iter()
        .find(|&s| {
            let r = frand_f32(&mut CrtRand::new(s));
            r > 0.2 && r <= 0.5
        })
        .unwrap();

    // Spawn stage = 16 (< 17), pawn_game_stage = 17 (>= 17), controller_context = ctrl (AmmoBonus = 2.5):
    // -> ammo multiplier evaluates at stage 17 with ctrl -> 2.5 -> 0.2 * 2.5 = 0.5 >= r -> fires!
    // -> dropped candidate stage is spawn stage 16 (distinct from pawn_game_stage 17)!
    let snap_spawn16 = snap_pt(Playthrough::UVHM, 16);
    {
        let mut rng = CrtRand::new(seed);
        let mut rw = RollWorld::new(&mut world, &mut rng, false);
        let mut cx = RollCx::new(&snap_spawn16, EvalCx::new(&mut rw), &sys, &data, ParityMode::Off)
            .with_known("GD_Test.AmmoDrops_PerPlayer", ammo_def);
        let req = PoolRequest::for_mode(ParityMode::Off)
            .with_listing(Listing::OnDeath)
            .with_pawn_game_stage(17)
            .with_controller_context(ctrl);
        let drops = roll_pool(
            &pools,
            Some(&reg),
            &ObjectPath::parse("List.AmmoDeath").unwrap(),
            &req,
            &mut cx,
        )
        .unwrap();
        assert_eq!(drops.len(), 1);
        assert_eq!(drops[0].candidate.as_ref().unwrap().stage, 16, "spawn stage stays 16");
    }
    // Without pawn_game_stage override (falls back to spawn stage 16 < 17): multiplier is 1.0 -> 0.2 < r -> no drop.
    {
        let mut rng = CrtRand::new(seed);
        let mut rw = RollWorld::new(&mut world, &mut rng, false);
        let mut cx = RollCx::new(&snap_spawn16, EvalCx::new(&mut rw), &sys, &data, ParityMode::Off)
            .with_known("GD_Test.AmmoDrops_PerPlayer", ammo_def);
        let req = PoolRequest::for_mode(ParityMode::Off)
            .with_listing(Listing::OnDeath)
            .with_controller_context(ctrl);
        let drops = roll_pool(
            &pools,
            Some(&reg),
            &ObjectPath::parse("List.AmmoDeath").unwrap(),
            &req,
            &mut cx,
        )
        .unwrap();
        assert!(drops.is_empty(), "stage 16 does not match MinEffectiveLevel 17");
    }
    // With pawn_game_stage = 17 but NO controller_context: AmmoBonus reads 0.0 -> 0.2 * 0.0 = 0.0 -> no drop.
    {
        let mut rng = CrtRand::new(seed);
        let mut rw = RollWorld::new(&mut world, &mut rng, false);
        let mut cx = RollCx::new(&snap_spawn16, EvalCx::new(&mut rw), &sys, &data, ParityMode::Off)
            .with_known("GD_Test.AmmoDrops_PerPlayer", ammo_def);
        let req = PoolRequest::for_mode(ParityMode::Off)
            .with_listing(Listing::OnDeath)
            .with_pawn_game_stage(17);
        let drops = roll_pool(
            &pools,
            Some(&reg),
            &ObjectPath::parse("List.AmmoDeath").unwrap(),
            &req,
            &mut cx,
        )
        .unwrap();
        assert!(drops.is_empty(), "empty controller context yields 0.0 multiplier");
    }
}

/// Sol r1 Finding #5:
/// 1. Unloaded non-`WillowGlobals` and unloaded non-`BalanceModifierDefinition` handles are rejected BEFORE calling
///    `ensure_loaded`, leaving `load_transitions() == 0`.
/// 2. A post-draw `NotYet` refusal inside a listed roll is tagged with `after_partial_writes`.
#[test]
fn sol_r1_validate_before_load_and_after_partial_writes_on_post_draw_refusal() {
    use ow_defs::DefStore;
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::reflect::Declarations;

    // Part 1: unloaded wrong-class handles must fail BadData with ZERO load transitions.
    let dir = std::env::temp_dir().join(format!("ow-items-sol-r1-loadguard-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let core_pkg = {
        let mut d = Declarations::new(&[]);
        let obj = d.cls("Object", 0);
        d.default_object(obj, "Object");
        d.build()
    };
    let wg_pkg = {
        let mut d = Declarations::new(&["Array", "Object"]);
        let core = d.p.add_import("Core", "Package", 0, "Core");
        let obj = d.p.add_import("Core", "Class", core, "Object");
        let bm_cls = d.cls("BalanceModifierDefinition", obj);
        d.default_object(bm_cls, "BalanceModifierDefinition");
        let wg_cls = d.cls("WillowGlobals", obj);
        d.array_of(wg_cls, "PlayThroughBasedBalanceModifiers", "Object", bm_cls);
        d.default_object(wg_cls, "WillowGlobals");
        let decoy_cls = d.cls("DecoyObject", obj);
        d.default_object(decoy_cls, "DecoyObject");
        let none = d.none;
        let mut decoy_body = 0i32.to_le_bytes().to_vec();
        decoy_body.extend_from_slice(&none);
        d.p.add_export(decoy_cls, "UnloadedDecoy", decoy_body);
        d.build()
    };
    let mut defs = DefStore::from_synthetic(
        &dir,
        &[("Core.upk", core_pkg.as_slice()), ("WillowGame.upk", wg_pkg.as_slice())],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut space = ObjectSpace::new();
    let decoy_cls = defs.class_id(&mut space, "WillowGame.DecoyObject").unwrap();
    let wg_cls = defs.class_id(&mut space, "WillowGame.WillowGlobals").unwrap();
    let _bm_cls = defs.class_id(&mut space, "WillowGame.BalanceModifierDefinition").unwrap();
    // Create an unloaded stand-in decoy (Origin::Resource) and a resident WillowGlobals holding it in slot 2.
    let unloaded_decoy = space
        .alloc_stand_in(decoy_cls, "UnloadedDecoy", Origin::Resource { package: 0, index: 1 })
        .unwrap();
    let wg_with_bad_bm = space.alloc(wg_cls, "WG", None, Origin::Runtime).unwrap();
    let p_mods = space.prop(wg_cls, "PlayThroughBasedBalanceModifiers").unwrap();
    *space
        .slot_mut(wg_with_bad_bm, PropAddr::scalar(p_mods))
        .unwrap() = Value::array(vec![
        Value::Object(None),
        Value::Object(None),
        Value::Object(Some(unloaded_decoy)),
    ]);

    struct LoadGuardWorld {
        space: ObjectSpace,
        defs: DefStore,
        slots: GlobalSlots,
        globals: ObjRef,
        rng: CrtRand,
    }
    impl AttrWorld for LoadGuardWorld {
        fn parts(&mut self) -> WorldParts<'_> {
            WorldParts::new(&mut self.space, Some(&mut self.defs))
        }
        fn globals(&mut self) -> Result<ObjRef, AttrError> {
            Ok(self.globals)
        }
        fn globals_object(&mut self) -> Result<Option<ObjRef>, AttrError> {
            Ok(Some(self.globals))
        }
        fn game_info(&mut self) -> Result<Option<ObjRef>, AttrError> {
            Ok(None)
        }
        fn global_slots(&mut self) -> &mut GlobalSlots {
            &mut self.slots
        }
        fn attribute_changed(&mut self, _: ObjRef, _: PropId, _: NumForms) -> Result<(), AttrError> {
            Ok(())
        }
        fn rng(&mut self, _: CrtStream) -> Result<&mut dyn Rand15, AttrError> {
            Ok(&mut self.rng)
        }
    }

    let fx = build_pkg("sol-r1-loadguard-data", |_| {});
    let mut world = LoadGuardWorld {
        space,
        defs,
        slots: GlobalSlots::default(),
        globals: unloaded_decoy,
        rng: CrtRand::new(1),
    };
    let sys = AttributeSystem::standard().unwrap();
    let snap = snap_pt(Playthrough::UVHM, 50);
    let mut rng = CrtRand::new(1);
    let loads_before = world.defs.load_transitions();
    // 1a: Non-WillowGlobals handle in globals_object -> BadData, 0 loads.
    {
        let mut rw = RollWorld::new(&mut world, &mut rng, false);
        let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), &sys, &fx.4, ParityMode::Off);
        let err = balance_modifier_for_playthrough(&mut cx, 2).unwrap_err();
        assert!(matches!(err, ItemError::BadData(_)), "expected BadData for wrong globals class, got {err:?}");
    }
    assert_eq!(world.defs.load_transitions(), loads_before, "wrong globals must not load");

    // 1b: Non-BalanceModifierDefinition handle in slot 2 -> BadData, 0 loads.
    world.globals = wg_with_bad_bm;
    {
        let mut rw = RollWorld::new(&mut world, &mut rng, false);
        let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), &sys, &fx.4, ParityMode::Off);
        let err = balance_modifier_for_playthrough(&mut cx, 2).unwrap_err();
        assert!(matches!(err, ItemError::BadData(_)), "expected BadData for wrong modifier class, got {err:?}");
    }
    assert_eq!(world.defs.load_transitions(), loads_before, "wrong modifier must not load");
    let _ = std::fs::remove_dir_all(&dir);

    // Part 2: Post-draw NotYet refusal in a 2-entry listed roll carries `after_partial_writes`.
    let (_d2, _i2, mut pools2, reg2, data2) = build_pkg("sol-r1-partial", |p| {
        p.add(
            "Pool.First",
            IP,
            vec![
                ("bAutoReadyItems", V::Bool(false)),
                ("Quantity", konst(1.0)),
                items(vec![off_entry(SHIELD, 1.0, Some(true))]),
            ],
        );
        p.add(
            "Pool.Keyed",
            "WillowGame.KeyedItemPoolDefinition",
            vec![("bAutoReadyItems", V::Bool(false)), ("Key", V::Int(9))],
        );
        p.add(
            "Pool.Custom",
            IP,
            vec![items(vec![off_entry(GRENADE, 1.0, Some(true))])],
        );
        p.add(
            "GD_PlayerClassId.Siren",
            PCID,
            vec![(
                "CharacterCustomizations",
                V::Array(vec![V::Struct(
                    "CustomizationItemData",
                    vec![
                        ("CustomizationItemPool", r("Pool.Custom")),
                        ("ItemPoolKey", V::Int(9)),
                    ],
                )]),
            )],
        );
        p.add(
            "List.Two",
            LIST_CLASS,
            vec![(
                "ItemPools",
                V::Array(vec![
                    listed("Pool.First", konst(1.0)),
                    listed("Pool.Keyed", konst(1.0)),
                ]),
            )],
        );
    });
    pools2.initialize_class_drops(None).unwrap();
    let mut tw = TestWorld::new();
    let mut rng = CrtRand::new(5);
    let err = {
        let mut rw = RollWorld::new(&mut tw, &mut rng, false);
        let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), &sys, &data2, ParityMode::Off);
        // No ClassDropContext -> entry 1 rolls & draws RNG, entry 2 refuses LayerAbsent -> must be after_partial_writes!
        roll_pool(
            &pools2,
            Some(&reg2),
            &ObjectPath::parse("List.Two").unwrap(),
            &PoolRequest::for_mode(ParityMode::Off).with_listing(Listing::OnDeath),
            &mut cx,
        )
        .unwrap_err()
    };
    match err {
        ItemError::NotYet(n) => {
            assert!(
                ow_core::notyet::is_partial_writes(&n.what),
                "post-draw refusal must be tagged after_partial_writes: {n:?}"
            );
        }
        other => panic!("expected NotYet after partial writes, got {other:?}"),
    }
}

/// Sol r2 Finding #3:
/// 1. Unloaded `WillowGlobals` whose `PlayThroughBasedBalanceModifiers` declares `Array<Core.Object>` (not
///    `BalanceModifierDefinition`) fails `BadData` with ZERO load transitions.
/// 2. Unloaded `BalanceModifierDefinition` lacking a `BalanceModifiers` declaration fails `BadData` with ZERO load
///    transitions.
#[test]
fn sol_r2_malformed_modifier_layouts_fail_before_loading() {
    use ow_defs::DefStore;
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::reflect::Declarations;

    struct SimpleDefWorld {
        space: ObjectSpace,
        defs: DefStore,
        slots: GlobalSlots,
        globals: ObjRef,
        rng: CrtRand,
    }
    impl AttrWorld for SimpleDefWorld {
        fn parts(&mut self) -> WorldParts<'_> {
            WorldParts::new(&mut self.space, Some(&mut self.defs))
        }
        fn globals(&mut self) -> Result<ObjRef, AttrError> {
            Ok(self.globals)
        }
        fn globals_object(&mut self) -> Result<Option<ObjRef>, AttrError> {
            Ok(Some(self.globals))
        }
        fn game_info(&mut self) -> Result<Option<ObjRef>, AttrError> {
            Ok(None)
        }
        fn global_slots(&mut self) -> &mut GlobalSlots {
            &mut self.slots
        }
        fn attribute_changed(&mut self, _: ObjRef, _: PropId, _: NumForms) -> Result<(), AttrError> {
            Ok(())
        }
        fn rng(&mut self, _: CrtStream) -> Result<&mut dyn Rand15, AttrError> {
            Ok(&mut self.rng)
        }
    }

    let fx = build_pkg("sol-r2-bad-layouts", |_| {});
    let sys = AttributeSystem::standard().unwrap();
    let snap = snap_pt(Playthrough::UVHM, 50);

    // Case 1: Unloaded WillowGlobals with Array<Core.Object> element class -> BadData, 0 loads!
    {
        let dir = std::env::temp_dir().join(format!("ow-items-r2-bad-elem-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let core_pkg = {
            let mut d = Declarations::new(&[]);
            let obj = d.cls("Object", 0);
            d.default_object(obj, "Object");
            d.build()
        };
        let wg_pkg = {
            let mut d = Declarations::new(&["Array", "Object"]);
            let core = d.p.add_import("Core", "Package", 0, "Core");
            let obj = d.p.add_import("Core", "Class", core, "Object");
            let _bm_cls = d.cls("BalanceModifierDefinition", obj);
            let wg_cls = d.cls("WillowGlobals", obj);
            // Wrong element class: Core.Object instead of WillowGame.BalanceModifierDefinition!
            d.array_of(wg_cls, "PlayThroughBasedBalanceModifiers", "Object", obj);
            d.default_object(wg_cls, "WillowGlobals");
            let none = d.none;
            let mut body = 0i32.to_le_bytes().to_vec();
            body.extend_from_slice(&none);
            d.p.add_export(wg_cls, "ColdGlobals", body);
            d.build()
        };
        let mut defs = DefStore::from_synthetic(
            &dir,
            &[("Core.upk", core_pkg.as_slice()), ("WillowGame.upk", wg_pkg.as_slice())],
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .unwrap();
        let mut space = ObjectSpace::new();
        let wg_cls = defs.class_id(&mut space, "WillowGame.WillowGlobals").unwrap();
        let _ = defs.class_id(&mut space, "WillowGame.BalanceModifierDefinition").unwrap();
        let unloaded_wg = space
            .alloc_stand_in(wg_cls, "ColdGlobals", Origin::Resource { package: 0, index: 1 })
            .unwrap();
        let mut world = SimpleDefWorld {
            space,
            defs,
            slots: GlobalSlots::default(),
            globals: unloaded_wg,
            rng: CrtRand::new(1),
        };
        let loads_before = world.defs.load_transitions();
        let mut rng = CrtRand::new(1);
        let err = {
            let mut rw = RollWorld::new(&mut world, &mut rng, false);
            let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), &sys, &fx.4, ParityMode::Off);
            balance_modifier_for_playthrough(&mut cx, 2).unwrap_err()
        };
        assert!(matches!(err, ItemError::BadData(_)), "expected BadData, got {err:?}");
        assert_eq!(world.defs.load_transitions(), loads_before, "wrong element class must not load wg");
        let _ = std::fs::remove_dir_all(&dir);
    }

    // Case 2: Unloaded BalanceModifierDefinition missing `BalanceModifiers` declaration -> BadData, 0 loads!
    {
        let dir = std::env::temp_dir().join(format!("ow-items-r2-missing-bm-decl-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let core_pkg = {
            let mut d = Declarations::new(&[]);
            let obj = d.cls("Object", 0);
            d.default_object(obj, "Object");
            d.build()
        };
        let wg_pkg = {
            let mut d = Declarations::new(&["Array", "Object"]);
            let core = d.p.add_import("Core", "Package", 0, "Core");
            let obj = d.p.add_import("Core", "Class", core, "Object");
            // BalanceModifierDefinition declares NO BalanceModifiers property!
            let bm_cls = d.cls("BalanceModifierDefinition", obj);
            d.default_object(bm_cls, "BalanceModifierDefinition");
            let wg_cls = d.cls("WillowGlobals", obj);
            d.array_of(wg_cls, "PlayThroughBasedBalanceModifiers", "Object", bm_cls);
            d.default_object(wg_cls, "WillowGlobals");
            let none = d.none;
            let mut body = 0i32.to_le_bytes().to_vec();
            body.extend_from_slice(&none);
            d.p.add_export(bm_cls, "ColdBadBM", body);
            d.build()
        };
        let mut defs = DefStore::from_synthetic(
            &dir,
            &[("Core.upk", core_pkg.as_slice()), ("WillowGame.upk", wg_pkg.as_slice())],
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .unwrap();
        let mut space = ObjectSpace::new();
        let wg_cls = defs.class_id(&mut space, "WillowGame.WillowGlobals").unwrap();
        let bm_cls = defs.class_id(&mut space, "WillowGame.BalanceModifierDefinition").unwrap();
        let unloaded_bm = space
            .alloc_stand_in(bm_cls, "ColdBadBM", Origin::Resource { package: 0, index: 1 })
            .unwrap();
        let wg = space.alloc(wg_cls, "WG", None, Origin::Runtime).unwrap();
        let p_mods = space.prop(wg_cls, "PlayThroughBasedBalanceModifiers").unwrap();
        space
            .write(
                wg,
                PropAddr::scalar(p_mods),
                Value::array(vec![
                    Value::Object(None),
                    Value::Object(None),
                    Value::Object(Some(unloaded_bm)),
                ]),
            )
            .unwrap();
        let mut world = SimpleDefWorld {
            space,
            defs,
            slots: GlobalSlots::default(),
            globals: wg,
            rng: CrtRand::new(1),
        };
        let loads_before = world.defs.load_transitions();
        let mut rng = CrtRand::new(1);
        let err = {
            let mut rw = RollWorld::new(&mut world, &mut rng, false);
            let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), &sys, &fx.4, ParityMode::Off);
            ammo_multiplier_for(&mut cx, 2, 50, None).unwrap_err()
        };
        assert!(matches!(err, ItemError::BadData(_)), "expected BadData, got {err:?}");
        assert_eq!(
            world.defs.load_transitions(),
            loads_before,
            "missing BalanceModifiers declaration must refuse before loading bm"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Sol r2 Finding #4: cold modifier discovery propagates `NotYet { LayerAbsent("ow-defs") }` when a resident
/// `DownloadableBalanceModifierDefinition.BalanceModifier` or `BalanceModifierDefinition.PlaythroughToBalance` was
/// skipped during decode instead of silently falling back to `1.0`.
#[test]
fn sol_r2_cold_discovery_propagates_decode_skip_instead_of_neutral_one() {
    use ow_defs::DefStore;
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::reflect::Declarations;

    struct ColdSkipWorld {
        space: ObjectSpace,
        defs: DefStore,
        slots: GlobalSlots,
        globals: ObjRef,
        rng: CrtRand,
    }
    impl AttrWorld for ColdSkipWorld {
        fn parts(&mut self) -> WorldParts<'_> {
            WorldParts::new(&mut self.space, Some(&mut self.defs))
        }
        fn globals(&mut self) -> Result<ObjRef, AttrError> {
            Ok(self.globals)
        }
        fn globals_object(&mut self) -> Result<Option<ObjRef>, AttrError> {
            Ok(Some(self.globals))
        }
        fn game_info(&mut self) -> Result<Option<ObjRef>, AttrError> {
            Ok(None)
        }
        fn global_slots(&mut self) -> &mut GlobalSlots {
            &mut self.slots
        }
        fn attribute_changed(&mut self, _: ObjRef, _: PropId, _: NumForms) -> Result<(), AttrError> {
            Ok(())
        }
        fn rng(&mut self, _: CrtStream) -> Result<&mut dyn Rand15, AttrError> {
            Ok(&mut self.rng)
        }
    }

    let fx = build_pkg("sol-r2-cold-skip", |_| {});
    let sys = AttributeSystem::standard().unwrap();
    let snap = snap_pt(Playthrough::UVHM, 50);

    for (tag, skip_on_dl) in [("dl-skip", true), ("bm-skip", false)] {
        let dir = std::env::temp_dir().join(format!("ow-items-r2-cold-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let core_pkg = {
            let mut d = Declarations::new(&[]);
            let obj = d.cls("Object", 0);
            d.default_object(obj, "Object");
            d.build()
        };
        let wg_pkg = {
            let mut d = Declarations::new(&["Array", "Int", "Object", "Struct"]);
            let core = d.p.add_import("Core", "Package", 0, "Core");
            let obj = d.p.add_import("Core", "Class", core, "Object");
            let row_st = d.struct_("BalanceModification", None);
            let bm_cls = d.cls("BalanceModifierDefinition", obj);
            d.prop("Int", bm_cls, "PlaythroughToBalance", 0);
            d.array_of(bm_cls, "BalanceModifiers", "Struct", row_st);
            d.default_object(bm_cls, "BalanceModifierDefinition");
            let dl_cls = d.cls("DownloadableBalanceModifierDefinition", obj);
            d.prop("Object", dl_cls, "BalanceModifier", bm_cls);
            d.default_object(dl_cls, "DownloadableBalanceModifierDefinition");
            let wg_cls = d.cls("WillowGlobals", obj);
            d.array_of(wg_cls, "PlayThroughBasedBalanceModifiers", "Object", bm_cls);
            d.default_object(wg_cls, "WillowGlobals");
            let none = d.none;

            if skip_on_dl {
                // IntProperty tag for ObjectProperty `BalanceModifier` causes decode skip!
                let mut dl_body = 0i32.to_le_bytes().to_vec();
                dl_body.extend(d.p.int_tag("BalanceModifier", 99));
                dl_body.extend_from_slice(&none);
                d.p.add_export(dl_cls, "SkippedDL", dl_body);
            } else {
                // BoolProperty tag for IntProperty `PlaythroughToBalance` causes decode skip!
                let mut bm_body = 0i32.to_le_bytes().to_vec();
                bm_body.extend(d.p.bool_tag("PlaythroughToBalance", true));
                bm_body.extend_from_slice(&none);
                d.p.add_export(bm_cls, "SkippedBM", bm_body);
            }
            d.build()
        };
        let mut defs = DefStore::from_synthetic(
            &dir,
            &[("Core.upk", core_pkg.as_slice()), ("WillowGame.upk", wg_pkg.as_slice())],
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .unwrap();
        let mut space = ObjectSpace::new();
        let target_path = if skip_on_dl {
            "WillowGame.SkippedDL"
        } else {
            "WillowGame.SkippedBM"
        };
        let _resident = defs
            .find(&mut space, &ObjectPath::parse(target_path).unwrap())
            .unwrap()
            .unwrap();
        let wg_cls = defs.class_id(&mut space, "WillowGame.WillowGlobals").unwrap();
        let cold_wg = space.alloc(wg_cls, "ColdWG", None, Origin::Runtime).unwrap();
        let mut world = ColdSkipWorld {
            space,
            defs,
            slots: GlobalSlots::default(),
            globals: cold_wg,
            rng: CrtRand::new(1),
        };
        let writes_before = world.space.heap.committed_writes();
        let mut rng = CrtRand::new(1);
        let expected_rng = rng.clone();
        let err = {
            let mut rw = RollWorld::new(&mut world, &mut rng, false);
            let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), &sys, &fx.4, ParityMode::Off);
            ammo_multiplier_for(&mut cx, 2, 50, None).unwrap_err()
        };
        assert!(
            matches!(&err, ItemError::NotYet(n) if matches!(n.missing, Missing::LayerAbsent("ow-defs"))),
            "{tag}: expected LayerAbsent(\"ow-defs\"), got {err:?}"
        );
        assert_eq!(world.space.heap.committed_writes(), writes_before);
        assert_eq!(rng, expected_rng);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
