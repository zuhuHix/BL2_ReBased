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
            .alloc(self.bm_cls, "BalanceMod_PT3", None, Origin::Runtime)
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
    let snap = snap_pt(Playthrough::UVHM, 61);
    let mut world = BalanceModWorld::new(true);
    let unc_def = world.const_def("Weight_2_Uncommon", 10.0);
    // Without BalanceMod_PT3 loaded: all playthroughs return 1.0.
    {
        let mut rng = CrtRand::new(1);
        let mut rw = RollWorld::new(&mut world, &mut rng, false);
        let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), &fx.sys, &fx.data, ParityMode::Off);
        for pt in [-1, 0, 1, 2, 3, 4] {
            assert_eq!(uncommon_chest_multiplier_for(&mut cx, pt, 61).unwrap(), 1.0);
        }
    }

    // With stock BalanceMod_PT3 values loaded at index 2 (PlaythroughToBalance = 3).
    world.add_pt3_modifier(
        1.0,
        0.45,
        vec![(50, 0.18, 3.0), (61, 0.075, 3.0), (73, 0.0375, 3.0)],
        true,
    );
    {
        let mut rng = CrtRand::new(1);
        let mut rw = RollWorld::new(&mut world, &mut rng, false);
        let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), &fx.sys, &fx.data, ParityMode::Off)
            .with_known("GD_PoolTest.Weight_2_Uncommon", unc_def);
        assert_eq!(uncommon_chest_multiplier_for(&mut cx, 0, 8).unwrap(), 1.0);
        assert_eq!(uncommon_chest_multiplier_for(&mut cx, 1, 35).unwrap(), 0.45);
        assert_eq!(uncommon_chest_multiplier_for(&mut cx, 2, 49).unwrap(), 1.0);
        assert_eq!(uncommon_chest_multiplier_for(&mut cx, 2, 50).unwrap(), 0.18);
        assert_eq!(uncommon_chest_multiplier_for(&mut cx, 2, 60).unwrap(), 0.18);
        assert_eq!(uncommon_chest_multiplier_for(&mut cx, 2, 61).unwrap(), 0.075);
        assert_eq!(uncommon_chest_multiplier_for(&mut cx, 2, 72).unwrap(), 0.075);
        assert_eq!(uncommon_chest_multiplier_for(&mut cx, 2, 73).unwrap(), 0.0375);
        assert_eq!(uncommon_chest_multiplier_for(&mut cx, 2, 80).unwrap(), 0.0375);
        // Negative and out-of-range playthrough indices return 1.0 (no clamp, no wrap).
        assert_eq!(uncommon_chest_multiplier_for(&mut cx, -1, 61).unwrap(), 1.0);
        assert_eq!(uncommon_chest_multiplier_for(&mut cx, 3, 61).unwrap(), 1.0);
        assert_eq!(uncommon_chest_multiplier_for(&mut cx, 4, 61).unwrap(), 1.0);

        // End-to-end Off::candidates multiplies Off.Uncommon's Weight_2_Uncommon (10.0) by 0.075 at UVHM stage 61.
        let mut off = Off {
            pools: &fx.fx.pools,
            reg: &fx.reg,
            cx: &mut cx,
            cap: 80,
            class_drops: None,
        };
        let list = off
            .candidates("Off.Uncommon", 61, None, &mut vec!["Off.Uncommon".to_string()])
            .unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].1, 10.0f32 * 0.075f32);
    }

    // Near-zero (< 1e-8) clamps to 1.0 (section 5 step 5).
    let mut world_zero = BalanceModWorld::new(true);
    world_zero.add_pt3_modifier(0.0, 1e-9, vec![(50, -1e-9, 0.0)], true);
    let mut rng = CrtRand::new(1);
    let mut rw = RollWorld::new(&mut world_zero, &mut rng, false);
    let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), &fx.sys, &fx.data, ParityMode::Off);
    assert_eq!(uncommon_chest_multiplier_for(&mut cx, 0, 8).unwrap(), 1.0);
    assert_eq!(uncommon_chest_multiplier_for(&mut cx, 1, 35).unwrap(), 1.0);
    assert_eq!(uncommon_chest_multiplier_for(&mut cx, 2, 50).unwrap(), 1.0);

    // Non-finite multiplier values and malformed PlayThroughBasedBalanceModifiers layout refuse with BadData.
    let mut world_nan = BalanceModWorld::new(true);
    world_nan.add_pt3_modifier(f32::NAN, 0.45, vec![(50, f32::INFINITY, f32::NAN)], true);
    let mut rng_nan = CrtRand::new(1);
    let mut rw_nan = RollWorld::new(&mut world_nan, &mut rng_nan, false);
    let mut cx_nan = RollCx::new(&snap, EvalCx::new(&mut rw_nan), &fx.sys, &fx.data, ParityMode::Off);
    assert!(matches!(
        uncommon_chest_multiplier_for(&mut cx_nan, 0, 8),
        Err(ItemError::BadData(_))
    ));
    assert!(matches!(
        uncommon_chest_multiplier_for(&mut cx_nan, 2, 50),
        Err(ItemError::BadData(_))
    ));
    assert!(matches!(
        ammo_multiplier_for(&mut cx_nan, 2, 50, None),
        Err(ItemError::BadData(_))
    ));
}

#[test]
fn gap4_per_player_ammo_multiplier_pt1_pt2_pt3_bounds_and_no_zero_clamp() {
    let fx = OffFx::new("gap4-ammo");
    let snap = snap_pt(Playthrough::UVHM, 61);
    let mut world = BalanceModWorld::new(true);
    world.add_pt3_modifier(
        1.0,
        0.45,
        vec![(50, 0.18, 3.0), (61, 0.075, 3.0), (73, 0.0375, 3.0)],
        true,
    );
    {
        let mut rng = CrtRand::new(1);
        let mut rw = RollWorld::new(&mut world, &mut rng, false);
        let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), &fx.sys, &fx.data, ParityMode::Off);
        // pt < 2, negative, unpopulated slot 3, out-of-range 4, and stage < 50 all return 1.0.
        assert_eq!(ammo_multiplier_for(&mut cx, -1, 61, None).unwrap(), 1.0);
        assert_eq!(ammo_multiplier_for(&mut cx, 0, 61, None).unwrap(), 1.0);
        assert_eq!(ammo_multiplier_for(&mut cx, 1, 61, None).unwrap(), 1.0);
        assert_eq!(ammo_multiplier_for(&mut cx, 2, 49, None).unwrap(), 1.0);
        assert_eq!(ammo_multiplier_for(&mut cx, 2, 50, None).unwrap(), 3.0);
        assert_eq!(ammo_multiplier_for(&mut cx, 2, 61, None).unwrap(), 3.0);
        assert_eq!(ammo_multiplier_for(&mut cx, 2, 73, None).unwrap(), 3.0);
        assert_eq!(ammo_multiplier_for(&mut cx, 3, 61, None).unwrap(), 1.0);
        assert_eq!(ammo_multiplier_for(&mut cx, 4, 61, None).unwrap(), 1.0);
    }

    // Synthetic entry with 0.0 returns exact 0.0 (verifying NO 1e-8 clamp, unlike uncommon chest).
    let mut world_zero = BalanceModWorld::new(true);
    world_zero.add_pt3_modifier(1.0, 0.45, vec![(50, 0.18, 0.0)], true);
    let mut rng = CrtRand::new(1);
    let mut rw = RollWorld::new(&mut world_zero, &mut rng, false);
    let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), &fx.sys, &fx.data, ParityMode::Off);
    assert_eq!(ammo_multiplier_for(&mut cx, 2, 50, None).unwrap(), 0.0);

    // Malformed MinEffectiveLevel (IntProperty instead of cooked ByteProperty) refuses with BadData.
    let mut world_bad_lvl = BalanceModWorld::new(false);
    world_bad_lvl.add_pt3_modifier(1.0, 0.45, vec![(50, 0.18, 3.0)], false);
    let mut rng_bad = CrtRand::new(1);
    let mut rw_bad = RollWorld::new(&mut world_bad_lvl, &mut rng_bad, false);
    let mut cx_bad = RollCx::new(&snap, EvalCx::new(&mut rw_bad), &fx.sys, &fx.data, ParityMode::Off);
    assert!(matches!(
        ammo_multiplier_for(&mut cx_bad, 2, 50, None),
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

    // 2. Seed whose first FRand() is in (0.2, 0.6]: AmmoDrops_PerPlayer = 0.2 in UVHM stage 50 with
    //    AmmoDropsPerPlayerMultiplier = 3.0 -> Death roll scales to 0.6 (FIRES), Readied roll does NOT scale (0.2, SKIPS).
    let seed = crate::roll::spread_seeds(500)
        .into_iter()
        .find(|&s| {
            let r = frand_f32(&mut CrtRand::new(s));
            r > 0.2 && r <= 0.6
        })
        .unwrap();
    let snap_uvhm50 = snap_pt(Playthrough::UVHM, 50);
    let mut world = BalanceModWorld::new(true);
    let ammo_def = world.const_def("AmmoDrops_PerPlayer", 0.2);
    world.add_pt3_modifier(1.0, 0.45, vec![(50, 0.18, 3.0)], true);

    // OnDeath: 0.2 * 3.0 = 0.6 >= r -> fires Pool.DeathOnly.
    {
        let mut rng = CrtRand::new(seed);
        let mut rw = RollWorld::new(&mut world, &mut rng, false);
        let mut cx = RollCx::new(&snap_uvhm50, EvalCx::new(&mut rw), &sys, &data, ParityMode::Off)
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
        let mut cx = RollCx::new(&snap_uvhm50, EvalCx::new(&mut rw), &sys, &data, ParityMode::Off)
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
    // Pool with Quantity = 2 and a 1e36-weighted SHIELD entry: total = 1e36, so rand >= 341 overflows
    // total * (rand as f32) to +inf (strictly past every interval -> single_draw returns None), while
    // rand <= 340 hits cleanly.
    let (_dir, _input, pools, reg, data) = build_pkg("gap6-miss", |p| {
        p.add(
            "Pool.HugeWeight",
            IP,
            vec![
                ("Quantity", konst(2.0)),
                items(vec![off_entry(SHIELD, 1.0e36, Some(true))]),
            ],
        );
    });
    // Find a seed where iteration 1 misses (rand >= 341) and iteration 2 hits (rand <= 340).
    let seed = crate::roll::spread_seeds(2_000)
        .into_iter()
        .find(|&s| {
            let mut r = CrtRand::new(s);
            let a = r.rand15();
            let b = r.rand15();
            a >= 341 && b <= 340
        })
        .unwrap();
    let sys = AttributeSystem::standard().unwrap();
    let snap = snap_pt(Playthrough::NORMAL, 8);
    let mut world = TestWorld::new();
    let mut rng = CrtRand::new(seed);
    let drops = {
        let mut rw = RollWorld::new(&mut world, &mut rng, false);
        let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), &sys, &data, ParityMode::Off);
        roll_pool(
            &pools,
            Some(&reg),
            &ObjectPath::parse("Pool.HugeWeight").unwrap(),
            &PoolRequest::for_mode(ParityMode::Off),
            &mut cx,
        )
        .unwrap()
    };
    // Iteration 1 missed (no drop, no error, no fallback); iteration 2 still ran and dropped 1 item.
    assert_eq!(drops.len(), 1);
    assert_eq!(drops[0].balance, SHIELD);
    let mut expected_rng = CrtRand::new(seed);
    expected_rng.rand15();
    expected_rng.rand15();
    assert_eq!(rng, expected_rng);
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
    let snap = snap_pt(Playthrough::UVHM, 50);
    let mut world = BalanceModWorld::new(true);
    let ammo_def = world.const_def("AmmoDrops_PerPlayer", 0.5);
    world.add_pt3_modifier(1.0, 0.45, vec![(50, 0.18, f32::NAN)], true);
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
    assert_eq!(rng, expected, "LootPool RNG must not advance on error/refusal");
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
    let wg_cls = t.class("WillowGlobals", object);
    toy_array_of(&mut t, wg_cls, "PlayThroughBasedBalanceModifiers", "Object", object);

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
            matches!(&err, ItemError::NotYet(n) if n.missing == Missing::NotRead),
            "expected NotRead for skipped PlayThroughBasedBalanceModifiers, got {err:?}"
        );
        assert_eq!(world.space.heap.committed_writes(), writes_before);
        assert_eq!(rng, expected_rng);
    }
    let _ = std::fs::remove_dir_all(&dir);
}
