//! Tests of the held weapon's steps and of `crate::hit::shot` on invented packages (AGENTS.md rule 9): two packages
//! beside the combat fixture, `ToyWeaponGame` (toy classes with the property names the shot reads) and `ToyWeapons`
//! (a toy weapon type, parts, firing modes and impacts). Every name and value is invented; the expected values are the
//! rules worked by hand. The combat fixture itself is not changed (its run output is pinned against the C++ in
//! `ow-cli`).

use ow_core::ParityMode;
use ow_core::notyet::Missing;
use ow_object::ids::ObjRef;
use ow_object::value::Value;
use ow_package::testkit::script::ScriptToy;
use ow_package::testkit::{PackageBuilder, ints};
use ow_vm::error::VmError;

use super::super::tests::{Dir, def, make, world_with};
use super::Run;
use crate::hit::access::{array, set};
use crate::hit::shot::{self, WeaponParts};

/// `ToyWeaponGame`: the toy classes.
fn toy_weapon_game() -> Vec<u8> {
    use ow_package::testkit::reflect::{toy_array_of, toy_struct};

    let mut t = ScriptToy::new(&[
        "Byte", "Object", "Int", "Float", "Bool", "Class", "Array", "Struct", "ScriptStruct",
    ]);
    let engine = t.p.add_import("Core", "Package", 0, "Engine");
    let root = t.p.add_import("Core", "Class", engine, "Object");
    let prop = |t: &mut ScriptToy, kind: &str, owner: i32, name: &str| -> i32 {
        let tail = match kind {
            "Object" => ints(&[root]),
            "Class" => ints(&[root, root]),
            _ => ints(&[0]),
        };
        t.prop_tail(kind, owner, name, 0, &tail)
    };
    let array = |t: &mut ScriptToy, owner: i32, name: &str, inner: &str| {
        let index = t.p.next_export();
        t.prop("Array", owner, name, 0, index + 1);
        prop(t, inner, index, name);
    };
    let weapon = t.class("ToyWeapon", root);
    prop(&mut t, "Float", weapon, "InstantHitDamage");
    prop(&mut t, "Float", weapon, "InstantHitDamageBaseValue");
    array(&mut t, weapon, "InstantHitDamageModifierStack", "Object");
    prop(&mut t, "Float", weapon, "Spread");
    prop(&mut t, "Int", weapon, "ProjectilesPerShot");
    prop(&mut t, "Byte", weapon, "CurrentFireMode");
    array(&mut t, weapon, "InstantHitDamageTypes", "Class");
    array(&mut t, weapon, "InstantHitDamageTypeDefinitions", "Object");
    array(&mut t, weapon, "InstantHitImpactDefinitions", "Object");
    let kind = t.class("ToyWeaponType", root);
    prop(&mut t, "Class", kind, "InstantHitDamageType");
    for n in ["DefaultDamageTypeDefinition", "WeaponImpact", "DefaultFiringModeDefinition"] {
        prop(&mut t, "Object", kind, n);
    }
    let part = t.class("ToyWeaponPart", root);
    for n in ["CustomDamageTypeDefinition", "WeaponImpact", "CustomFiringModeDefinition"] {
        prop(&mut t, "Object", part, n);
    }
    let mode = t.class("ToyFiringMode", root);
    prop(&mut t, "Byte", mode, "FireType");
    prop(&mut t, "Object", mode, "DamageTypeDefinition");
    prop(&mut t, "Bool", mode, "bSuppressImpactEffects");
    let resp_st = toy_struct(&mut t, mode, "BulletImpactEventData", None);
    prop(&mut t, "Byte", resp_st, "DamageSurfaceType");
    prop(&mut t, "Bool", resp_st, "bDisableRegularBulletDamage");
    toy_array_of(&mut t, resp_st, "Behaviors", "Object", root);
    toy_array_of(&mut t, mode, "ImpactResponses", "Struct", resp_st);
    array(&mut t, mode, "OnAnyImpact", "Object");
    t.class("ToyImpact", root);
    t.build()
}

fn payload(p: &mut PackageBuilder, tags: Vec<Vec<u8>>) -> Vec<u8> {
    let mut out = ints(&[0]);
    for t in tags {
        out.extend(t);
    }
    out.extend_from_slice(&p.none());
    out
}

/// `ToyWeapons`: the toy weapon type and its data (module documentation).
fn toy_weapons() -> Vec<u8> {
    let mut p = PackageBuilder::new_empty();
    let game = p.add_import("Core", "Package", 0, "ToyWeaponGame");
    let willow = p.add_import("Core", "Package", 0, "WillowGame");
    let pawns = p.add_import("Core", "Package", 0, "ToyPawns");
    let class = |p: &mut PackageBuilder, name: &str| p.add_import("Core", "Class", game, name);
    let (type_class, part_class, mode_class, impact_class) = (
        class(&mut p, "ToyWeaponType"),
        class(&mut p, "ToyWeaponPart"),
        class(&mut p, "ToyFiringMode"),
        class(&mut p, "ToyImpact"),
    );
    let bullet = p.add_import("Core", "Class", willow, "WillowDmgSource_Bullet");
    let damage_type = p.add_import("WillowGame", "DamageTypeDefinition", pawns, "DamageType_Toy");
    let type_definition = p.add_import("Core", "Class", willow, "DamageTypeDefinition");
    let none = payload(&mut p, Vec::new());
    let impact = p.add_export(impact_class, "Impact_Toy", none.clone());
    let impact_shock = p.add_export(impact_class, "Impact_Shock", none.clone());
    let shock = p.add_export(type_definition, "DamageType_Shock", none.clone());
    let mode = |p: &mut PackageBuilder, name: &str, fire_type: u8, extra: Vec<Vec<u8>>| {
        let mut tags = vec![p.byte_tag("FireType", fire_type)];
        tags.extend(extra);
        let body = payload(p, tags);
        p.add_export(mode_class, name, body)
    };
    let bullet_mode = mode(&mut p, "Mode_Bullet", 0, Vec::new());
    let beam = mode(&mut p, "Mode_Beam", 1, Vec::new());
    let responses = {
        let mut elem = Vec::new();
        elem.extend(p.byte_tag("DamageSurfaceType", 0));
        elem.extend(p.bool_tag("bDisableRegularBulletDamage", true));
        elem.extend_from_slice(&p.none());
        let tag = p.array_tag("ImpactResponses", 1, &elem);
        mode(&mut p, "Mode_Responses", 3, vec![tag])
    };
    let suppress = {
        let tag = p.bool_tag("bSuppressImpactEffects", true);
        mode(&mut p, "Mode_Suppress", 3, vec![tag])
    };
    let own_type = {
        let tag = p.object_tag("DamageTypeDefinition", shock);
        mode(&mut p, "Mode_OwnType", 0, vec![tag])
    };
    let rocket = mode(&mut p, "Mode_Rocket", 2, Vec::new());
    let any_impact = {
        let tag = p.array_tag("OnAnyImpact", 1, &ints(&[impact]));
        mode(&mut p, "Mode_AnyImpact", 0, vec![tag])
    };
    let tags = vec![
        p.tag("InstantHitDamageType", "ClassProperty", &ints(&[bullet])),
        p.object_tag("DefaultDamageTypeDefinition", damage_type),
        p.object_tag("WeaponImpact", impact),
        p.object_tag("DefaultFiringModeDefinition", bullet_mode),
    ];
    let body = payload(&mut p, tags);
    p.add_export(type_class, "Type_Toy", body);
    // A type with no default damage type: Off's damage-surface stage refuses a hit that carries one and names no
    // region, which the end-to-end test does not want to reach.
    let tags = vec![
        p.tag("InstantHitDamageType", "ClassProperty", &ints(&[bullet])),
        p.object_tag("WeaponImpact", impact),
        p.object_tag("DefaultFiringModeDefinition", bullet_mode),
    ];
    let body = payload(&mut p, tags);
    p.add_export(type_class, "Type_Plain", body);
    // A type with no firing mode at all (review r1 of #393: no shot is read for it).
    let tags = vec![
        p.tag("InstantHitDamageType", "ClassProperty", &ints(&[bullet])),
        p.object_tag("WeaponImpact", impact),
    ];
    let body = payload(&mut p, tags);
    p.add_export(type_class, "Type_NoMode", body);
    let tags = vec![
        p.object_tag("CustomDamageTypeDefinition", shock),
        p.object_tag("WeaponImpact", impact_shock),
    ];
    let body = payload(&mut p, tags);
    p.add_export(part_class, "Part_Shock", body);
    for (name, m) in [
        ("Barrel_Beam", beam),
        ("Barrel_Responses", responses),
        ("Barrel_Suppress", suppress),
        ("Barrel_OwnType", own_type),
        ("Barrel_Rocket", rocket),
        ("Barrel_AnyImpact", any_impact),
        // Not a firing mode: an impact object, whose class declares none of a mode's properties (bad data).
        ("Barrel_NotAMode", impact),
    ] {
        let tags = vec![p.object_tag("CustomFiringModeDefinition", m)];
        let body = payload(&mut p, tags);
        p.add_export(part_class, name, body);
    }
    // An elemental part with its own firing mode: the elemental step NATIVE_WEAPON_GET_FIRING_MODE.md settles.
    let tags = vec![p.object_tag("CustomFiringModeDefinition", beam)];
    let body = payload(&mut p, tags);
    p.add_export(part_class, "Part_ElementalMode", body);
    // A part with neither override: the type's damage type, impact and firing mode stay.
    let body = payload(&mut p, Vec::new());
    p.add_export(part_class, "Part_Plain", body);
    p.build()
}

/// A run over the combat fixture plus the two weapon packages, in `mode`.
fn armed_run(mode: ParityMode) -> (Run, Dir) {
    let (w, dir) = world_with(
        mode,
        vec![
            ("ToyWeaponGame.upk", toy_weapon_game()),
            ("ToyWeapons.upk", toy_weapons()),
        ],
    );
    (Run::new(w).unwrap(), dir)
}

/// A toy weapon instance with `damage` and one projectile, as W4-STATS leaves the bases (invented values).
fn toy_weapon(run: &mut Run, damage: f32) -> ObjRef {
    let vm = &mut run.world().vm;
    let weapon = make(vm, "ToyWeaponGame.ToyWeapon");
    set(vm, weapon, "InstantHitDamage", Value::Float(damage)).unwrap();
    set(vm, weapon, "ProjectilesPerShot", Value::Int(1)).unwrap();
    weapon
}

/// The weapon parts: the toy type and the given elemental and barrel parts of `ToyWeapons`.
fn parts(run: &mut Run, elemental: Option<&str>, barrel: Option<&str>) -> WeaponParts {
    parts_of(run, "Type_Toy", elemental, barrel)
}

/// [`parts`] with the weapon type `weapon_type` of `ToyWeapons`.
fn parts_of(run: &mut Run, weapon_type: &str, elemental: Option<&str>, barrel: Option<&str>) -> WeaponParts {
    let vm = &mut run.world().vm;
    let weapon_type = def(vm, &format!("ToyWeapons.{weapon_type}"));
    let elemental = elemental.map(|n| def(vm, &format!("ToyWeapons.{n}")));
    let barrel = barrel.map(|n| def(vm, &format!("ToyWeapons.{n}")));
    WeaponParts::new(weapon_type, elemental, barrel)
}

/// The object `v` holds, and the fixture object at `path`.
fn same(run: &mut Run, v: &Value, path: &str) -> bool {
    let vm = &mut run.world().vm;
    crate::hit::access::object_of(v) == Some(def(vm, path))
}

fn class_path(run: &mut Run, v: &Value) -> String {
    let Value::Class(Some(c)) = v else {
        return format!("{v:?}");
    };
    let vm = &run.world().vm;
    vm.space.classes.get_layout(*c).map(|l| l.path().to_string()).unwrap()
}

#[test]
fn the_fire_mode_setup_follows_the_script_and_the_damage_type_rule() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        // No elemental part: the type's source, default damage type and impact; an empty definitions array grows to one.
        let (mut run, _dir) = armed_run(mode);
        let weapon = toy_weapon(&mut run, 10.0);
        let p = parts(&mut run, None, None);
        run.hold_weapon(weapon, &p).unwrap();
        let vm = &mut run.world().vm;
        let sources = array(vm, weapon, "InstantHitDamageTypes").unwrap();
        let types = array(vm, weapon, "InstantHitDamageTypeDefinitions").unwrap();
        let impacts = array(vm, weapon, "InstantHitImpactDefinitions").unwrap();
        assert_eq!((sources.len(), types.len(), impacts.len()), (1, 1, 1));
        assert_eq!(class_path(&mut run, &sources[0]), "WillowGame.WillowDmgSource_Bullet");
        assert!(same(&mut run, &types[0], "ToyPawns.DamageType_Toy"));
        assert!(same(&mut run, &impacts[0], "ToyWeapons.Impact_Toy"));

        // An elemental part with a custom damage type and its own impact: both replace the type's.
        let (mut run, _dir) = armed_run(mode);
        let weapon = toy_weapon(&mut run, 10.0);
        let p = parts(&mut run, Some("Part_Shock"), None);
        run.hold_weapon(weapon, &p).unwrap();
        let vm = &mut run.world().vm;
        let types = array(vm, weapon, "InstantHitDamageTypeDefinitions").unwrap();
        let impacts = array(vm, weapon, "InstantHitImpactDefinitions").unwrap();
        assert!(same(&mut run, &types[0], "ToyWeapons.DamageType_Shock"));
        assert!(same(&mut run, &impacts[0], "ToyWeapons.Impact_Shock"));

        // An elemental part with neither: the type's stay (the native reads only the elemental part, then the type).
        let (mut run, _dir) = armed_run(mode);
        let weapon = toy_weapon(&mut run, 10.0);
        let p = parts(&mut run, Some("Part_Plain"), Some("Part_Plain"));
        run.hold_weapon(weapon, &p).unwrap();
        let vm = &mut run.world().vm;
        let types = array(vm, weapon, "InstantHitDamageTypeDefinitions").unwrap();
        let impacts = array(vm, weapon, "InstantHitImpactDefinitions").unwrap();
        assert!(same(&mut run, &types[0], "ToyPawns.DamageType_Toy"));
        assert!(same(&mut run, &impacts[0], "ToyWeapons.Impact_Toy"));
        let vm = &mut run.world().vm;
        let mode_of = shot::firing_mode(vm, &p).unwrap();
        assert_eq!(mode_of, Some(def(vm, "ToyWeapons.Mode_Bullet")));
    }
}

#[test]
fn a_shot_hands_the_chain_the_weapons_damage_source_type_impact_and_causer() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let (mut run, _dir) = armed_run(mode);
        let weapon = toy_weapon(&mut run, 12.5);
        let p = parts(&mut run, Some("Part_Shock"), None);
        run.hold_weapon(weapon, &p).unwrap();
        let held_mode = run.held.unwrap().1;
        let vm = &mut run.world().vm;
        let s = shot::shot(vm, weapon, held_mode).unwrap();
        assert_eq!(s.damage, 12.5);
        assert_eq!(s.fire_type, 0);
        assert_eq!(s.damage_type, Some(def(vm, "ToyWeapons.DamageType_Shock")));
        assert_eq!(s.parts.impact, Some(def(vm, "ToyWeapons.Impact_Shock")));
        assert_eq!(s.parts.causer, Some(weapon));
        assert_eq!(
            vm.space.classes.get_layout(s.source).unwrap().path().to_string(),
            "WillowGame.WillowDmgSource_Bullet"
        );
    }
}

/// The `NotYet` a shot from `weapon` with barrel `barrel` answers, with its missing kind.
fn refusal(mode: ParityMode, barrel: Option<&str>, edit: impl FnOnce(&mut Run, ObjRef)) -> (String, Missing) {
    let (mut run, _dir) = armed_run(mode);
    let weapon = toy_weapon(&mut run, 10.0);
    let p = parts(&mut run, None, barrel);
    run.hold_weapon(weapon, &p).unwrap();
    edit(&mut run, weapon);
    let held_mode = run.held.unwrap().1;
    match shot::shot(&mut run.world().vm, weapon, held_mode) {
        Err(VmError::NotYet(n)) => (n.to_string(), n.missing.clone()),
        other => panic!("expected a NotYet, got {other:?}"),
    }
}

#[test]
fn a_shot_refuses_what_the_notes_do_not_read_in_both_modes() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let (text, missing) = refusal(mode, Some("Barrel_Beam"), |_, _| {});
        assert!(text.contains("a Beam shot"), "{text}");
        assert!(matches!(missing, Missing::NotPorted), "{missing:?}");
        let (text, missing) = refusal(mode, Some("Barrel_Responses"), |_, _| {});
        assert!(text.contains("ImpactResponses"), "{text}");
        assert!(matches!(missing, Missing::NotRead), "{missing:?}");
        match mode {
            ParityMode::Off => {
                // NATIVE_GUN_SHOTS_AND_DIALOG_GROUP.md §3.3: pure override in Off.
                let (mut run, _dir) = armed_run(mode);
                let weapon = toy_weapon(&mut run, 10.0);
                let p = parts(&mut run, None, Some("Barrel_OwnType"));
                run.hold_weapon(weapon, &p).unwrap();
                let held_mode = run.held.unwrap().1;
                let s = shot::shot(&mut run.world().vm, weapon, held_mode).unwrap();
                assert_eq!(s.damage_type, Some(def(&mut run.world().vm, "ToyWeapons.DamageType_Shock")));
            }
            ParityMode::Reference => {
                let (text, _) = refusal(mode, Some("Barrel_OwnType"), |_, _| {});
                assert!(text.contains("its own DamageTypeDefinition"), "{text}");
            }
        }
        let (text, missing) = refusal(mode, Some("Barrel_Rocket"), |_, _| {});
        assert!(text.contains("a Rocket shot"), "{text}");
        assert!(matches!(missing, Missing::NotPorted), "{missing:?}");
        let (text, missing) = refusal(mode, Some("Barrel_AnyImpact"), |_, _| {});
        assert!(text.contains("OnAnyImpact"), "{text}");
        assert!(matches!(missing, Missing::NotRead), "{missing:?}");
        let (text, _) = refusal(mode, None, |run, w| {
            set(&mut run.world().vm, w, "ProjectilesPerShot", Value::Int(3)).unwrap();
        });
        assert!(text.contains("each of 3 projectiles"), "{text}");
        let (text, _) = refusal(mode, None, |run, w| {
            set(&mut run.world().vm, w, "CurrentFireMode", Value::Byte(1)).unwrap();
        });
        assert!(text.contains("fire mode 1"), "{text}");
    }
}

#[test]
fn a_suppressed_impact_leaves_the_pipeline_without_one() {
    let (mut run, _dir) = armed_run(ParityMode::Off);
    let weapon = toy_weapon(&mut run, 10.0);
    let p = parts(&mut run, None, Some("Barrel_Suppress"));
    run.hold_weapon(weapon, &p).unwrap();
    let held_mode = run.held.unwrap().1;
    let s = shot::shot(&mut run.world().vm, weapon, held_mode).unwrap();
    assert_eq!(s.parts.impact, None);
    assert_eq!(s.fire_type, 3);
}

/// The text of the step result whose step is `step`, in a report.
fn result_of<'a>(report: &'a str, step: &str) -> &'a str {
    let at = report.find(&format!("\"step\":\"{step}\"")).unwrap_or_else(|| panic!("no {step} in {report}"));
    let rest = &report[at..];
    &rest[..rest.find("},{\"step\"").unwrap_or(rest.len())]
}

/// A run that spawns the toy pawn `pawn` of `ToyPawns`, makes the player, holds a 10-damage toy weapon of
/// `weapon_type` and applies `steps`. In Off the pawn's mind gets no AI component first: the fixture's component is a
/// `WillowAIComponent`, whose hold overrides are unread (`NotYet`, NATIVE_AI_HOLDS.md), and that question is the hit
/// chain's, not the shot's. Invented state.
fn fired(mode: ParityMode, pawn: &str, weapon_type: &str, steps: &[&str]) -> (String, bool) {
    let (mut run, _dir) = armed_run(mode);
    run.apply(&format!("spawn:ToyPawns/{pawn}:4"));
    run.apply("player:8");
    if mode == ParityMode::Off {
        let enemy = run.enemy(0).unwrap();
        set(&mut run.world().vm, enemy.mind, "AIComponent", Value::Object(None)).unwrap();
    }
    let weapon = toy_weapon(&mut run, 10.0);
    let p = parts_of(&mut run, weapon_type, None, None);
    run.hold_weapon(weapon, &p).unwrap();
    for s in steps {
        run.apply(s);
    }
    let failed = run.failed();
    (run.report(0.0), failed)
}

/// The `rows` of a report, one `"id":value` text each, sorted, with the shot's prefix read as the hit's.
fn rows_of(report: &str) -> Vec<String> {
    let rows = &report["{\"rows\":{".len()..report.find("},\"pawns\"").unwrap()];
    let mut out: Vec<String> = rows.split(',').map(|r| r.replace("\"fire.", "\"hit.")).collect();
    out.sort();
    out
}

#[test]
fn a_fired_shot_lands_as_the_hit_with_the_same_inputs_in_both_modes() {
    // The toy pawn in both modes; the armored one (its TakeDamage runs AdjustDamage) in Reference, where the toy
    // mind's undeclared Received* attributes read as 1 (Off refuses them, NotYet { NotRead }, for the hit as well).
    let cases = [
        (ParityMode::Off, "Pawn_Toy", "Type_Toy", "hit:0:10:ToyPawns.DamageType_Toy:Bullet"),
        (ParityMode::Reference, "Pawn_Toy", "Type_Toy", "hit:0:10:ToyPawns.DamageType_Toy:Bullet"),
        (ParityMode::Reference, "Pawn_Armored", "Type_Plain", "hit:0:10::Bullet"),
    ];
    for (mode, pawn, weapon_type, hit_step) in cases {
        let (shot_text, shot_failed) = fired(mode, pawn, weapon_type, &["fire:0"]);
        let (hit_text, hit_failed) = fired(mode, pawn, weapon_type, &[hit_step]);
        assert!(!shot_failed, "{mode:?} {pawn}: {shot_text}");
        assert!(!hit_failed, "{mode:?} {pawn}: {hit_text}");
        // The same rows under their own prefix, and the same result once the shot's own event line is taken out.
        assert_eq!(rows_of(&shot_text), rows_of(&hit_text), "{mode:?} {pawn}");
        let shot = result_of(&shot_text, "fire:0");
        let line = shot[shot.find("\"TakeDamage shot impact=").unwrap()..].split_inclusive("\",").next().unwrap();
        assert!(line.contains("impact=Impact_Toy causer=ToyWeapon_"), "{line}");
        let hit = result_of(&hit_text, hit_step);
        assert_eq!(
            shot.replace(line, "").replace("\"step\":\"fire:0\"", ""),
            hit.replace(&format!("\"step\":\"{hit_step}\""), ""),
            "{mode:?} {pawn}"
        );
        if pawn == "Pawn_Toy" {
            // It landed: the toy's TakeDamage told the victim of a 10-damage hit and set its health.
            assert!(shot.contains("NotifyTakeHit damage=10"), "{mode:?}: {shot}");
            assert!(shot.contains("Engine.Pawn.SetHealth"), "{mode:?}: {shot}");
        } else {
            // The armored toy's TakeDamage runs the damage pipeline on the shot's 10 (its toy arithmetic is not the
            // game's; the equality above is the point).
            assert!(shot.contains("AdjustDamage initial=10 "), "{shot}");
        }
    }
}

#[test]
fn fire_needs_a_player_and_a_held_weapon() {
    let (mut run, _dir) = armed_run(ParityMode::Off);
    run.apply("spawn:ToyPawns/Pawn_Toy:4");
    run.apply("fire:0");
    run.apply("player:8");
    run.apply("fire:0");
    run.apply("fire");
    run.apply("weapon:");
    run.apply("weapon:no/such/file.txt");
    let text = run.report(0.0);
    assert!(text.contains("a shot needs a player"), "{text}");
    assert!(text.contains("a shot needs a held weapon"), "{text}");
    assert!(text.contains("combat-run: fire:<pawn>"), "{text}");
    assert!(text.contains("combat-run: weapon:<weapon file>"), "{text}");
    assert!(text.contains("the weapon file no/such/file.txt"), "{text}");
    // The weapon step names no pawn: no state is added after it.
    assert!(!result_of(&text, "weapon:no/such/file.txt").contains("\"state\""), "{text}");
}

/// Review r1 of #393: no firing mode is no shot read (`NotYet { NotRead }`, the records disagree); a mode of the
/// wrong class is bad data. Lane IMPL-GETFIRINGMODEDEFINITION: in Off, an elemental part with its own mode and no
/// barrel mode answers the elemental part's mode (NATIVE_WEAPON_GET_FIRING_MODE.md section 2, the shared rule); in
/// Reference it is still refused, as before (review of #735).
#[test]
fn no_firing_mode_and_a_wrong_class_are_refused_and_the_elemental_mode_answers() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let (mut run, _dir) = armed_run(mode);
        let weapon = toy_weapon(&mut run, 10.0);
        let p = parts_of(&mut run, "Type_NoMode", None, None);
        run.hold_weapon(weapon, &p).unwrap();
        assert_eq!(run.held.unwrap().1, None);
        match shot::shot(&mut run.world().vm, weapon, None) {
            Err(VmError::NotYet(n)) => {
                assert!(matches!(n.missing, Missing::NotRead), "{n}");
                assert!(n.to_string().contains("no firing mode"), "{n}");
            }
            other => panic!("{mode:?}: expected a NotYet, got {other:?}"),
        }

        let (mut run, _dir) = armed_run(mode);
        let p = parts(&mut run, Some("Part_ElementalMode"), None);
        let vm = &mut run.world().vm;
        match mode {
            ParityMode::Off => assert_eq!(shot::firing_mode(vm, &p).unwrap(), Some(def(vm, "ToyWeapons.Mode_Beam"))),
            _ => match shot::firing_mode(vm, &p) {
                Err(VmError::NotYet(n)) => assert!(n.to_string().contains("elemental part"), "{n}"),
                other => panic!("{mode:?}: expected the old NotYet, got {other:?}"),
            },
        }
        // A barrel mode settles it whatever the elemental part holds: both records take the barrel's first.
        let p = parts(&mut run, Some("Part_ElementalMode"), Some("Barrel_Suppress"));
        let vm = &mut run.world().vm;
        assert_eq!(shot::firing_mode(vm, &p).unwrap(), Some(def(vm, "ToyWeapons.Mode_Suppress")));

        let (mut run, _dir) = armed_run(mode);
        let weapon = toy_weapon(&mut run, 10.0);
        let p = parts(&mut run, None, Some("Barrel_NotAMode"));
        run.hold_weapon(weapon, &p).unwrap();
        let held_mode = run.held.unwrap().1;
        let e = shot::shot(&mut run.world().vm, weapon, held_mode).unwrap_err();
        assert!(!matches!(e, VmError::NotYet(_)), "{e:?}");
        assert!(crate::hit::access::error_text(&e).contains("has no property FireType"), "{e:?}");
    }
}

/// Review r1 of #393: the causer takes the declared `DamageCauser` kind (the installed `WillowPawn` declares an
/// interface, the combat fixture's toy pawns an object); another kind gets its zero value.
#[test]
fn the_causer_follows_the_declared_parameter_kind() {
    use ow_object::layout::PropKind;
    let (mut run, _dir) = armed_run(ParityMode::Off);
    let weapon = toy_weapon(&mut run, 10.0);
    let vm = &mut run.world().vm;
    let class = vm.find_class("ToyWeaponGame.ToyWeapon").unwrap();
    let arg = |vm: &ow_vm::api::Vm, k: PropKind| crate::hit::causer_arg(vm, &k, Some(weapon));
    assert_eq!(arg(vm, PropKind::Interface { class }), Value::Interface(Some(weapon)));
    assert_eq!(arg(vm, PropKind::Object { class }), Value::Object(Some(weapon)));
    assert_eq!(arg(vm, PropKind::Int), Value::Int(0));
}

/// Lane IMPL-GETFIRINGMODEDEFINITION (NATIVE_WEAPON_GET_FIRING_MODE.md section 3, the shot helper): the shot helper and
/// the Off native's load-free rule give the same answer on the same parts once they are resident, for each of the
/// rule's steps (barrel, elemental part, type default).
#[test]
fn the_shot_helper_and_the_native_s_rule_agree_on_resident_parts() {
    use ow_inventory::equip::firing_mode::{resident, rule};
    let (mut run, _dir) = armed_run(ParityMode::Off);
    for (elemental, barrel) in [
        (None, Some("Barrel_Suppress")),
        (Some("Part_ElementalMode"), None),
        (Some("Part_Plain"), None),
        (None, None),
    ] {
        let p = parts(&mut run, elemental, barrel);
        let vm = &mut run.world().vm;
        let shot_answer = shot::firing_mode(vm, &p).unwrap();
        let native_answer = rule(vm, p.barrel, p.elemental, Some(p.weapon_type), &mut resident).unwrap();
        assert_eq!(shot_answer, native_answer, "{elemental:?} {barrel:?}");
    }
}

/// Sol r1 Finding 1: end-to-end `fire:<pawn>` in `ParityMode::Off` executes multi-pellet `Bullet` shots (with spread
/// draws and pellet loop), zero-pellet absent firing mode (`Type_NoMode`), `HitScan` (`Barrel_Suppress`), and
/// `ImpactResponses` (`bDisableRegularBulletDamage = true` on `Barrel_Responses`), while `ParityMode::Reference` stays
/// unchanged.
#[test]
fn sol_r1_finding1_fire_step_runs_multi_pellet_no_mode_hitscan_and_impact_responses_in_off() {
    // 1. Multi-pellet Bullet shot (3 pellets, Spread = 0.05 -> 6 RNG draws, 3 hits landed).
    let (mut run, _dir) = armed_run(ParityMode::Off);
    run.apply("spawn:ToyPawns/Pawn_Toy:4");
    run.apply("player:8");
    let enemy = run.enemy(0).unwrap();
    set(&mut run.world().vm, enemy.mind, "AIComponent", Value::Object(None)).unwrap();
    let weapon = toy_weapon(&mut run, 25.0);
    {
        let vm = &mut run.world().vm;
        set(vm, weapon, "ProjectilesPerShot", Value::Int(3)).unwrap();
        set(vm, weapon, "InstantHitDamageBaseValue", Value::Float(10.0)).unwrap();
        set(vm, weapon, "Spread", Value::Float(0.05)).unwrap();
    }
    let p = parts(&mut run, None, None);
    run.hold_weapon(weapon, &p).unwrap();
    let rng_before = run.world().vm.rng.draws();
    run.apply("fire:0");
    assert!(!run.failed(), "multi-pellet fire:0 must succeed: {}", run.report(0.0));
    let rng_after = run.world().vm.rng.draws();
    assert!(rng_after >= rng_before + 6, "3 pellets with Spread > 0 draw at least 6 RNG values");
    let rep = run.report(0.0);
    // 3 pellets -> 3 fire hit groups (fire.Toy.L4.1.*, .2.*, .3.*)
    assert!(rep.contains("fire.Toy.L4.1.arriving"), "expected first pellet row in {rep}");
    assert!(rep.contains("fire.Toy.L4.2.arriving"), "expected second pellet row in {rep}");
    assert!(rep.contains("fire.Toy.L4.3.arriving"), "expected third pellet row in {rep}");

    // 2. Absent firing mode (`Type_NoMode`): Off returns {"pellets":0} cleanly; Reference still refuses NotRead.
    let (mut run_off, _dir_off) = armed_run(ParityMode::Off);
    run_off.apply("spawn:ToyPawns/Pawn_Toy:4");
    run_off.apply("player:8");
    let enemy = run_off.enemy(0).unwrap();
    set(&mut run_off.world().vm, enemy.mind, "AIComponent", Value::Object(None)).unwrap();
    let w_off = toy_weapon(&mut run_off, 10.0);
    let p_no_mode = parts_of(&mut run_off, "Type_NoMode", None, None);
    run_off.hold_weapon(w_off, &p_no_mode).unwrap();
    run_off.apply("fire:0");
    assert!(!run_off.failed(), "no-mode fire:0 must succeed in Off: {}", run_off.report(0.0));
    assert!(run_off.report(0.0).contains(r#""pellets":0"#));

    let (mut run_ref, _dir_ref) = armed_run(ParityMode::Reference);
    run_ref.apply("spawn:ToyPawns/Pawn_Toy:4");
    run_ref.apply("player:8");
    let w_ref = toy_weapon(&mut run_ref, 10.0);
    let p_no_mode_ref = parts_of(&mut run_ref, "Type_NoMode", None, None);
    run_ref.hold_weapon(w_ref, &p_no_mode_ref).unwrap();
    run_ref.apply("fire:0");
    assert!(run_ref.failed(), "Reference keeps refusing absent firing mode");

    // 3. HitScan (`Barrel_Suppress`, FireType = 3, bSuppressImpactEffects = true) runs through fire:0 in Off.
    let (mut run_hs, _dir_hs) = armed_run(ParityMode::Off);
    run_hs.apply("spawn:ToyPawns/Pawn_Toy:4");
    run_hs.apply("player:8");
    let enemy = run_hs.enemy(0).unwrap();
    set(&mut run_hs.world().vm, enemy.mind, "AIComponent", Value::Object(None)).unwrap();
    let w_hs = toy_weapon(&mut run_hs, 10.0);
    let p_hs = parts(&mut run_hs, None, Some("Barrel_Suppress"));
    run_hs.hold_weapon(w_hs, &p_hs).unwrap();
    run_hs.apply("fire:0");
    assert!(!run_hs.failed(), "HitScan fire:0 must succeed in Off: {}", run_hs.report(0.0));
    assert!(run_hs.report(0.0).contains("NotifyTakeHit damage=10"));

    // 4. ImpactResponses (`Barrel_Responses`, surface 0 sets bDisableRegularBulletDamage = true): skips TakeDamage!
    let (mut run_ir, _dir_ir) = armed_run(ParityMode::Off);
    run_ir.apply("spawn:ToyPawns/Pawn_Toy:4");
    run_ir.apply("player:8");
    let enemy = run_ir.enemy(0).unwrap();
    set(&mut run_ir.world().vm, enemy.mind, "AIComponent", Value::Object(None)).unwrap();
    let w_ir = toy_weapon(&mut run_ir, 10.0);
    let p_ir = parts(&mut run_ir, None, Some("Barrel_Responses"));
    run_ir.hold_weapon(w_ir, &p_ir).unwrap();
    run_ir.apply("fire:0");
    let rep_ir = run_ir.report(0.0);
    assert!(!run_ir.failed(), "ImpactResponses fire:0 must succeed in Off: {rep_ir}");
    assert!(rep_ir.contains(r#""regular_damage_applied":false"#), "{rep_ir}");
    assert!(!rep_ir.contains("NotifyTakeHit"), "bDisableRegularBulletDamage must skip TakeDamage: {rep_ir}");
}

/// Sol r2 finding 2: `fire:<pawn>` supplies typed `HitInfo` (for `IDamageSurface.GetDamageSurfaceTypeFromHit`) and
/// typed `ImpactInfo` (with `HitActor` and `HitInfo`, packed into `"ImpactData"` for `RunBehaviorsForImpact`).
#[test]
fn sol_r2_finding2_fire_step_supplies_typed_hit_info_and_impact_payload() {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use ow_object::layout::{PropKind, PropertyDecl};
    use ow_vm::api::{FunctionDecl, NativePack};

    let (mut run, _dir) = armed_run(ParityMode::Off);
    run.apply("spawn:ToyPawns/Pawn_Toy:4");
    run.apply("player:8");
    let enemy = run.enemy(0).unwrap();
    set(&mut run.world().vm, enemy.mind, "AIComponent", Value::Object(None)).unwrap();

    let surface_calls = Rc::new(Cell::new(0u32));
    let beh_calls = Rc::new(Cell::new(0u32));
    let seen_hit_actor: Rc<RefCell<Option<ObjRef>>> = Rc::new(RefCell::new(None));
    let seen_hit_info_ty = Rc::new(Cell::new(false));

    let (surf_pawn, beh_obj, resp_sid) = {
        let vm = &mut run.world().vm;
        let obj_c = vm.find_class("Engine.Object").unwrap();
        let decl = |vm: &mut ow_vm::api::Vm, name: &str, kind: PropKind| {
            PropertyDecl::new(vm.space.names.intern(name), kind)
        };

        let hi_props = vec![decl(vm, "BoneName", PropKind::Name)];
        let hi_ty = vm.space.classes.define_struct("Engine.Actor.TraceHitInfo", None, hi_props).unwrap();
        let imp_props = vec![
            decl(vm, "HitActor", PropKind::Object { class: obj_c }),
            decl(vm, "HitInfo", PropKind::Struct(hi_ty)),
        ];
        let imp_ty = vm.space.classes.define_struct("Engine.Weapon.ImpactInfo", None, imp_props).unwrap();
        let union_props = vec![
            decl(vm, "ParameterName", PropKind::Name),
            decl(vm, "ImpactInfoData", PropKind::Struct(imp_ty)),
        ];
        let union_ty = vm
            .space
            .classes
            .define_struct("Engine.BehaviorBase.BehaviorParameterUnion", None, union_props)
            .unwrap();
        let bp_props = vec![decl(vm, "Parameters", PropKind::Array(Box::new(PropKind::Struct(union_ty))))];
        let bp_ty = vm
            .space
            .classes
            .define_struct("Engine.BehaviorBase.BehaviorParameters", None, bp_props)
            .unwrap();
        let ki_props = vec![
            decl(vm, "bIsInitialRunOfThisBehavior", PropKind::Bool),
            decl(vm, "bShouldReapplyBehavior", PropKind::Bool),
            decl(vm, "bPauseExecution", PropKind::Bool),
            decl(vm, "BehaviorFlags", PropKind::Int),
            decl(vm, "NextExecutionDelayTime", PropKind::Float),
        ];
        let ki_ty = vm
            .space
            .classes
            .define_struct("Engine.BehaviorBase.BehaviorKernelInfo", None, ki_props)
            .unwrap();

        let bbase_c = vm
            .space
            .classes
            .define("Engine.BehaviorBase", Some(obj_c), vec![])
            .unwrap();
        let run_beh_decl = FunctionDecl::native(
            ow_core::ObjectPath::parse("Engine.BehaviorBase.RunBehaviors").unwrap(),
            "BehaviorBase.RunBehaviors(array,object,object,object,behaviorparameters)",
        )
        .with_owner(bbase_c)
        .with_params(vec![
            decl(vm, "Behaviors", PropKind::Array(Box::new(PropKind::Object { class: bbase_c }))),
            decl(vm, "SelfObject", PropKind::Object { class: obj_c }),
            decl(vm, "MyInstigatorObject", PropKind::Object { class: obj_c }),
            decl(vm, "OtherEventParticipantObject", PropKind::Object { class: obj_c }),
            decl(vm, "EventData", PropKind::Struct(bp_ty)),
        ]);
        let run_beh_f = vm.declare_function(run_beh_decl).unwrap();
        vm.declare_method(bbase_c, "RunBehaviors", None, run_beh_f).unwrap();
        ow_behavior::kernel::natives::Pack.register(vm).unwrap();

        let beh_c = vm
            .space
            .classes
            .define("Engine.ToyFireImpactBehavior", Some(bbase_c), vec![])
            .unwrap();
        let apply_decl = FunctionDecl::native(
            ow_core::ObjectPath::parse("Engine.ToyFireImpactBehavior.ApplyBehavior").unwrap(),
            "ToyFireImpactBehavior.ApplyBehavior",
        )
        .with_owner(beh_c)
        .with_params(vec![
            decl(vm, "SelfObject", PropKind::Object { class: obj_c }),
            decl(vm, "KernelInfo", PropKind::Struct(ki_ty)).with_flags(0x100),
            decl(vm, "MyInstigatorObject", PropKind::Object { class: obj_c }),
            decl(vm, "OtherEventParticipantObject", PropKind::Object { class: obj_c }),
            decl(vm, "EventData", PropKind::Struct(bp_ty)),
        ]);
        let apply_f = vm.declare_function(apply_decl).unwrap();
        vm.declare_method(beh_c, "ApplyBehavior", None, apply_f).unwrap();
        let bc = beh_calls.clone();
        let sha = seen_hit_actor.clone();
        let shity = seen_hit_info_ty.clone();
        vm.register_native_for(
            apply_f,
            Rc::new(move |c: &mut ow_vm::api::NativeCall<'_>| {
                bc.set(bc.get() + 1);
                let ev = c.arg(4)?;
                if let Some(Value::Array(params)) = crate::hit::access::field(c.vm, ev, "Parameters") {
                    for entry in params.iter() {
                        if let Some(Value::Name(n)) = crate::hit::access::field(c.vm, entry, "ParameterName")
                            && c.vm.space.names.get(n).is_some_and(|s| s.eq_ignore_ascii_case("ImpactData"))
                            && let Some(imp) = crate::hit::access::field(c.vm, entry, "ImpactInfoData")
                        {
                            if let Some(Value::Object(a)) = crate::hit::access::field(c.vm, &imp, "HitActor") {
                                *sha.borrow_mut() = a;
                            }
                            if let Some(hi) = crate::hit::access::field(c.vm, &imp, "HitInfo")
                                && hi.as_struct().is_some_and(|s| s.ty == hi_ty)
                            {
                                shity.set(true);
                            }
                        }
                    }
                }
                Ok(Value::None)
            }),
        )
        .unwrap();
        let beh_obj = vm.instantiate(beh_c, "FireImpactBeh").unwrap();

        let idamage_c = vm
            .space
            .classes
            .define("WillowGame.IDamageSurface", Some(obj_c), vec![])
            .unwrap();
        let surf_pawn_c = vm
            .space
            .classes
            .define("ToyWeaponGame.ToySurfacePawn", Some(idamage_c), vec![])
            .unwrap();
        let surf_fn_decl = FunctionDecl::native(
            ow_core::ObjectPath::parse("ToyWeaponGame.ToySurfacePawn.GetDamageSurfaceTypeFromHit").unwrap(),
            "ToySurfacePawn.GetDamageSurfaceTypeFromHit",
        )
        .with_owner(surf_pawn_c)
        .with_params(vec![decl(vm, "HitInfo", PropKind::Struct(hi_ty))])
        .with_result(decl(vm, "ReturnValue", PropKind::Byte { enum_: None }));
        let surf_fn = vm.declare_function(surf_fn_decl).unwrap();
        vm.declare_method(surf_pawn_c, "GetDamageSurfaceTypeFromHit", None, surf_fn).unwrap();
        let sc = surface_calls.clone();
        vm.register_native_for(
            surf_fn,
            Rc::new(move |c: &mut ow_vm::api::NativeCall<'_>| {
                sc.set(sc.get() + 1);
                let arg = c.arg(0)?;
                assert!(
                    arg.as_struct().is_some_and(|s| s.ty == hi_ty),
                    "expected typed TraceHitInfo struct, got {arg:?}"
                );
                Ok(Value::Byte(4))
            }),
        )
        .unwrap();
        let surf_pawn = vm.instantiate(surf_pawn_c, "SurfaceTarget").unwrap();
        let gh_decl = FunctionDecl::native(
            ow_core::ObjectPath::parse("ToyWeaponGame.ToySurfacePawn.GetHealth").unwrap(),
            "ToySurfacePawn.GetHealth",
        )
        .with_owner(surf_pawn_c)
        .with_result(decl(vm, "ReturnValue", PropKind::Float));
        let gh_f = vm.declare_function(gh_decl).unwrap();
        vm.declare_method(surf_pawn_c, "GetHealth", None, gh_f).unwrap();
        vm.register_native_for(gh_f, Rc::new(|_| Ok(Value::Float(40.5)))).unwrap();
        let gm_decl = FunctionDecl::native(
            ow_core::ObjectPath::parse("ToyWeaponGame.ToySurfacePawn.GetMaxHealth").unwrap(),
            "ToySurfacePawn.GetMaxHealth",
        )
        .with_owner(surf_pawn_c)
        .with_result(decl(vm, "ReturnValue", PropKind::Float));
        let gm_f = vm.declare_function(gm_decl).unwrap();
        vm.declare_method(surf_pawn_c, "GetMaxHealth", None, gm_f).unwrap();
        vm.register_native_for(gm_f, Rc::new(|_| Ok(Value::Float(40.5)))).unwrap();

        let _ = vm.find_class("ToyWeaponGame.ToyFiringMode").unwrap();
        let resp_sid = vm
            .space
            .classes
            .struct_by_path("ToyWeaponGame.ToyFiringMode.BulletImpactEventData")
            .unwrap();
        (surf_pawn, beh_obj, resp_sid)
    };

    let orig_pawn = run.pawns[0].enemy.pawn;
    run.pawns[0].enemy.pawn = surf_pawn;
    let weapon = toy_weapon(&mut run, 10.0);
    let p = parts(&mut run, None, None);
    run.hold_weapon(weapon, &p).unwrap();
    let mode = run.held.unwrap().1.unwrap();
    {
        let vm = &mut run.world().vm;
        let mode = crate::hit::access::loaded(vm, mode).unwrap();
        let mut row = vm.space.classes.struct_defaults(resp_sid).unwrap();
        assert!(crate::hit::access::set_field(vm, &mut row, "DamageSurfaceType", Value::Byte(4)));
        assert!(crate::hit::access::set_field(vm, &mut row, "bDisableRegularBulletDamage", Value::Bool(true)));
        assert!(crate::hit::access::set_field(
            vm,
            &mut row,
            "Behaviors",
            Value::array(vec![Value::Object(Some(beh_obj))]),
        ));
        set(vm, mode, "ImpactResponses", Value::array(vec![row])).unwrap();
    }

    run.apply("fire:0");
    run.pawns[0].enemy.pawn = orig_pawn;
    let rep = run.report(0.0);
    assert!(!run.failed(), "fire:0 with parameterized IDamageSurface must succeed: {rep}");
    assert_eq!(surface_calls.get(), 1, "GetDamageSurfaceTypeFromHit must run once");
    assert_eq!(beh_calls.get(), 1, "surface-4 ImpactResponses behavior must run once");
    assert_eq!(*seen_hit_actor.borrow(), Some(surf_pawn), "ImpactData.HitActor must name target pawn");
    assert!(seen_hit_info_ty.get(), "ImpactData.HitInfo must carry typed TraceHitInfo");
    assert!(rep.contains(r#""regular_damage_applied":false"#), "{rep}");
    assert!(rep.contains(r#""behavior_batches_run":1"#), "{rep}");
}

/// Sol r2 finding 3: in a bridged multi-pellet `fire:<pawn>`, a latched terminal combat stop (`StepLimit`) during
/// pellet 0's `TakeDamage` stops IMMEDIATELY — neither pellet 0's impact behaviors nor subsequent pellets execute.
#[test]
fn sol_r2_finding3_bridged_fire_stops_immediately_on_latched_step_limit() {
    use std::cell::Cell;
    use std::rc::Rc;

    use ow_object::layout::{PropKind, PropertyDecl};
    use ow_vm::api::{FunctionDecl, NativePack, Vm};

    use super::super::{BridgeGain, PlayerBridge};

    struct MiniBridge {
        controller: ObjRef,
        pawn: ObjRef,
    }
    impl PlayerBridge for MiniBridge {
        fn player_controller(&self) -> ObjRef {
            self.controller
        }
        fn player_pawn(&self, _vm: &mut Vm) -> Result<ObjRef, VmError> {
            Ok(self.pawn)
        }
        fn set_player_experience(&self, _vm: &mut Vm, _l: i32, _e: i64) -> Result<(), VmError> {
            Ok(())
        }
        fn update_experience_pool(&self, _vm: &mut Vm) -> Result<(), VmError> {
            Ok(())
        }
        fn take_gains(&self) -> Vec<BridgeGain> {
            Vec::new()
        }
        fn player_level(&self, _vm: &Vm) -> Result<i32, VmError> {
            Ok(8)
        }
        fn experience_pool(&self) -> f32 {
            0.0
        }
        fn errors(&self) -> Vec<String> {
            Vec::new()
        }
        fn player_class(&self, _vm: &mut Vm) -> Result<Option<ObjRef>, VmError> {
            Ok(None)
        }
    }

    let (mut world, _dir) = world_with(
        ParityMode::Off,
        vec![
            ("ToyWeaponGame.upk", toy_weapon_game()),
            ("ToyWeapons.upk", toy_weapons()),
        ],
    );
    let wi = make(&mut world.vm, "Engine.WorldInfo");
    world.actors().borrow_mut().place_world_info(wi).unwrap();
    let controller = make(&mut world.vm, "WillowGame.WillowPlayerController");
    let player_pawn = make(&mut world.vm, "WillowGame.WillowPlayerPawn");
    let bridge: Rc<dyn PlayerBridge> = Rc::new(MiniBridge {
        controller,
        pawn: player_pawn,
    });
    let mut run = Run::with_bridge(world, Some(bridge)).unwrap();
    run.apply("spawn:ToyPawns/Pawn_Toy:4");
    let enemy = run.enemy(0).unwrap();
    set(&mut run.world().vm, enemy.mind, "AIComponent", Value::Object(None)).unwrap();

    let td_calls = Rc::new(Cell::new(0u32));
    let beh_calls = Rc::new(Cell::new(0u32));
    let beh_obj = {
        let vm = &mut run.world().vm;
        let obj_c = vm.find_class("Engine.Object").unwrap();
        let decl = |vm: &mut Vm, name: &str, kind: PropKind| {
            PropertyDecl::new(vm.space.names.intern(name), kind)
        };
        let imp_ty = vm.space.classes.define_struct("Engine.Weapon.ImpactInfo", None, vec![]).unwrap();
        let union_props = vec![
            decl(vm, "ParameterName", PropKind::Name),
            decl(vm, "ImpactInfoData", PropKind::Struct(imp_ty)),
        ];
        let union_ty = vm
            .space
            .classes
            .define_struct("Engine.BehaviorBase.BehaviorParameterUnion", None, union_props)
            .unwrap();
        let bp_props = vec![decl(vm, "Parameters", PropKind::Array(Box::new(PropKind::Struct(union_ty))))];
        let bp_ty = vm
            .space
            .classes
            .define_struct("Engine.BehaviorBase.BehaviorParameters", None, bp_props)
            .unwrap();
        let ki_props = vec![
            decl(vm, "bIsInitialRunOfThisBehavior", PropKind::Bool),
            decl(vm, "bShouldReapplyBehavior", PropKind::Bool),
            decl(vm, "bPauseExecution", PropKind::Bool),
            decl(vm, "BehaviorFlags", PropKind::Int),
            decl(vm, "NextExecutionDelayTime", PropKind::Float),
        ];
        let ki_ty = vm
            .space
            .classes
            .define_struct("Engine.BehaviorBase.BehaviorKernelInfo", None, ki_props)
            .unwrap();
        let bbase_c = vm.space.classes.define("Engine.BehaviorBase", Some(obj_c), vec![]).unwrap();
        let run_beh_decl = FunctionDecl::native(
            ow_core::ObjectPath::parse("Engine.BehaviorBase.RunBehaviors").unwrap(),
            "BehaviorBase.RunBehaviors(array,object,object,object,behaviorparameters)",
        )
        .with_owner(bbase_c)
        .with_params(vec![
            decl(vm, "Behaviors", PropKind::Array(Box::new(PropKind::Object { class: bbase_c }))),
            decl(vm, "SelfObject", PropKind::Object { class: obj_c }),
            decl(vm, "MyInstigatorObject", PropKind::Object { class: obj_c }),
            decl(vm, "OtherEventParticipantObject", PropKind::Object { class: obj_c }),
            decl(vm, "EventData", PropKind::Struct(bp_ty)),
        ]);
        let run_beh_f = vm.declare_function(run_beh_decl).unwrap();
        vm.declare_method(bbase_c, "RunBehaviors", None, run_beh_f).unwrap();
        ow_behavior::kernel::natives::Pack.register(vm).unwrap();

        let beh_c = vm
            .space
            .classes
            .define("Engine.ToyStopImpactBehavior", Some(bbase_c), vec![])
            .unwrap();
        let apply_decl = FunctionDecl::native(
            ow_core::ObjectPath::parse("Engine.ToyStopImpactBehavior.ApplyBehavior").unwrap(),
            "ToyStopImpactBehavior.ApplyBehavior",
        )
        .with_owner(beh_c)
        .with_params(vec![
            decl(vm, "SelfObject", PropKind::Object { class: obj_c }),
            decl(vm, "KernelInfo", PropKind::Struct(ki_ty)).with_flags(0x100),
            decl(vm, "MyInstigatorObject", PropKind::Object { class: obj_c }),
            decl(vm, "OtherEventParticipantObject", PropKind::Object { class: obj_c }),
            decl(vm, "EventData", PropKind::Struct(bp_ty)),
        ]);
        let apply_f = vm.declare_function(apply_decl).unwrap();
        vm.declare_method(beh_c, "ApplyBehavior", None, apply_f).unwrap();
        let bc = beh_calls.clone();
        vm.register_native_for(
            apply_f,
            Rc::new(move |_| {
                bc.set(bc.get() + 1);
                Ok(Value::None)
            }),
        )
        .unwrap();
        let beh_obj = vm.instantiate(beh_c, "StopBeh").unwrap();

        // Hook Pawn_Toy's TakeDamage to latch a terminal StepLimit on pellet 0.
        let tdc = td_calls.clone();
        vm.override_script(
            "WillowGame.WillowAIPawn.TakeDamage",
            Rc::new(move |c: &mut ow_vm::api::NativeCall<'_>| {
                tdc.set(tdc.get() + 1);
                let _ = crate::hit::with_state(c.vm, |st| {
                    st.partial_commit_stop = Some(VmError::StepLimit);
                });
                Err(VmError::StepLimit)
            }),
        )
        .unwrap();
        beh_obj
    };

    let weapon = toy_weapon(&mut run, 10.0);
    {
        let vm = &mut run.world().vm;
        set(vm, weapon, "ProjectilesPerShot", Value::Int(3)).unwrap();
        set(vm, weapon, "InstantHitDamageBaseValue", Value::Float(10.0)).unwrap();
    }
    let p = parts(&mut run, None, None);
    run.hold_weapon(weapon, &p).unwrap();
    let mode = run.held.unwrap().1.unwrap();
    {
        let vm = &mut run.world().vm;
        let mode = crate::hit::access::loaded(vm, mode).unwrap();
        set(vm, mode, "OnAnyImpact", Value::array(vec![Value::Object(Some(beh_obj))])).unwrap();
    }

    run.apply("fire:0");
    assert!(run.failed(), "bridged fire with latched StepLimit must fail");
    assert_eq!(td_calls.get(), 1, "subsequent pellets must NOT run after StepLimit");
    assert_eq!(beh_calls.get(), 0, "pellet 0's OnAnyImpact behaviors must NOT run after StepLimit");
    assert!(
        matches!(run.sticky_stop(), Some(VmError::StepLimit)),
        "expected latched StepLimit sticky stop, got {:?}",
        run.sticky_stop()
    );
}

/// Sol r2 finding 5: in a multi-pellet `fire:<pawn>`, loot dropped during pellet 1 (row `.2.`) is attributed strictly
/// under `.2.` (NOT `.1.` or `.3.`) and retained in the `fire:0` result JSON even when pellet 2 drops no loot.
#[test]
fn sol_r2_finding5_multi_pellet_loot_attributed_to_killing_pellet_and_retained() {
    use std::cell::Cell;
    use std::rc::Rc;

    let (mut run, _dir) = armed_run(ParityMode::Off);
    run.apply("spawn:ToyPawns/Pawn_Toy:4");
    run.apply("player:8");
    let enemy = run.enemy(0).unwrap();
    let target_pawn = enemy.pawn;
    set(&mut run.world().vm, enemy.mind, "AIComponent", Value::Object(None)).unwrap();

    let pellet_hits = Rc::new(Cell::new(0u32));
    {
        let ph = pellet_hits.clone();
        run.world()
            .vm
            .override_script(
                "WillowGame.WillowAIPawn.TakeDamage",
                Rc::new(move |c: &mut ow_vm::api::NativeCall<'_>| {
                    let n = ph.get() + 1;
                    ph.set(n);
                    if n == 2 {
                        let ls = c.vm.service::<crate::loot::LootState>().unwrap();
                        let mut pool = crate::loot::LootPool::default();
                        pool.pool = "Pool_Toy".to_string();
                        pool.tried = true;
                        pool.returned = true;
                        pool.items = vec![
                            crate::loot::LootItem {
                                balance: String::new(),
                                manufacturer: String::new(),
                                pool: "Pool_Toy".to_string(),
                                class_name: "ToyItem".to_string(),
                                class: None,
                                level: 4,
                                drop_on_death: true,
                                dropped: true,
                            },
                            crate::loot::LootItem {
                                balance: String::new(),
                                manufacturer: String::new(),
                                pool: "Pool_Toy".to_string(),
                                class_name: "ToyItem".to_string(),
                                class: None,
                                level: 4,
                                drop_on_death: true,
                                dropped: true,
                            },
                        ];
                        ls.borrow_mut().drops.push(crate::loot::LootDrop {
                            pawn: target_pawn,
                            stage: 4,
                            awesome: 0,
                            below_kill_z: false,
                            pools: vec![pool],
                        });
                    }
                    Ok(Value::None)
                }),
            )
            .unwrap();
    }

    let weapon = toy_weapon(&mut run, 10.0);
    {
        let vm = &mut run.world().vm;
        set(vm, weapon, "ProjectilesPerShot", Value::Int(3)).unwrap();
        set(vm, weapon, "InstantHitDamageBaseValue", Value::Float(10.0)).unwrap();
    }
    let p = parts(&mut run, None, None);
    run.hold_weapon(weapon, &p).unwrap();

    run.apply("fire:0");
    let rep = run.report(0.0);
    assert!(!run.failed(), "multi-pellet loot fire:0 must succeed: {rep}");
    assert_eq!(pellet_hits.get(), 3);
    assert!(!rep.contains("loot.fire.Toy.L4.1."), "pellet 0 must NOT claim pellet 1's loot: {rep}");
    assert!(
        rep.contains(r#""loot.fire.Toy.L4.2.items_dropped":2"#)
            && rep.contains(r#""loot.fire.Toy.L4.2.Pool_Toy.items":2"#),
        "pellet 1's loot must be attributed to row .2.: {rep}"
    );
    assert!(!rep.contains("loot.fire.Toy.L4.3."), "pellet 2 must NOT claim pellet 1's loot: {rep}");
    let fire_step = result_of(&rep, "fire:0");
    assert!(
        fire_step.contains(r#""loot":{"#),
        "fire:0 result JSON must retain the dropped loot: {fire_step}"
    );
}

/// Sol r3 finding 2: if a later pellet hits `VmError::StepLimit` after earlier pellets already committed damage,
/// `Run::fire` latches `StepLimit` at the shot boundary so `Run::apply` latches its sticky stop, skips the scripted
/// snapshot on that step, and blocks subsequent steps from running on partially committed state.
#[test]
fn sol_r3_finding2_later_pellet_step_limit_latches_sticky_stop_skips_snapshot_and_blocks_later_steps() {
    use std::cell::Cell;
    use std::rc::Rc;

    let (mut run, _dir) = armed_run(ParityMode::Off);
    run.apply("spawn:ToyPawns/Pawn_Toy:4");
    run.apply("player:8");
    let enemy = run.enemy(0).unwrap();
    set(&mut run.world().vm, enemy.mind, "AIComponent", Value::Object(None)).unwrap();

    let td_calls = Rc::new(Cell::new(0u32));
    {
        let tdc = td_calls.clone();
        run.world()
            .vm
            .override_script(
                "WillowGame.WillowAIPawn.TakeDamage",
                Rc::new(move |c: &mut ow_vm::api::NativeCall<'_>| {
                    let n = tdc.get() + 1;
                    tdc.set(n);
                    if n == 1 {
                        // Pellet 0 commits state change cleanly.
                        let pawn = c.this.unwrap();
                        let _ = set(c.vm, pawn, "Health", Value::Int(5));
                        Ok(Value::None)
                    } else {
                        // Pellet 1 hits StepLimit directly WITHOUT pre-latching CombatState.partial_commit_stop!
                        Err(VmError::StepLimit)
                    }
                }),
            )
            .unwrap();
    }

    let weapon = toy_weapon(&mut run, 10.0);
    {
        let vm = &mut run.world().vm;
        set(vm, weapon, "ProjectilesPerShot", Value::Int(2)).unwrap();
        set(vm, weapon, "InstantHitDamageBaseValue", Value::Float(10.0)).unwrap();
    }
    let p = parts(&mut run, None, None);
    run.hold_weapon(weapon, &p).unwrap();

    run.apply("fire:0");
    assert!(run.failed(), "later-pellet StepLimit must fail fire:0");
    assert_eq!(td_calls.get(), 2, "pellet 0 succeeded and pellet 1 hit StepLimit");
    assert!(
        matches!(run.sticky_stop(), Some(VmError::StepLimit)),
        "expected latched sticky StepLimit stop, got {:?}",
        run.sticky_stop()
    );
    let rep = run.report(0.0);
    let fire_step = result_of(&rep, "fire:0");
    assert!(
        !fire_step.contains(r#""state":"#),
        "Run::apply must skip scripted snapshot after latched shot-boundary StepLimit: {fire_step}"
    );

    // A subsequent step must be blocked immediately by the sticky stop without running TakeDamage again.
    run.apply("fire:0");
    assert_eq!(td_calls.get(), 2, "later steps must NOT run on partially committed state");
}

/// Sol r3 finding 3: when an impact response sets `bDisableRegularBulletDamage = true` and its impact behavior kills
/// the target and drops loot, both the kill row and the loot rows/JSON are captured and reported.
#[test]
fn sol_r3_finding3_impact_only_pellet_behavior_kill_and_loot_are_recorded() {
    use std::cell::Cell;
    use std::rc::Rc;

    use ow_object::layout::{PropKind, PropertyDecl};
    use ow_vm::api::{FunctionDecl, NativePack, Vm};

    let (mut run, _dir) = armed_run(ParityMode::Off);
    run.apply("spawn:ToyPawns/Pawn_Toy:4");
    run.apply("player:8");
    let enemy = run.enemy(0).unwrap();
    let target_pawn = enemy.pawn;
    let player_ctrl = run.player(0).unwrap().controller;
    set(&mut run.world().vm, enemy.mind, "AIComponent", Value::Object(None)).unwrap();

    let beh_calls = Rc::new(Cell::new(0u32));
    let (beh_obj, resp_sid) = {
        let vm = &mut run.world().vm;
        let obj_c = vm.find_class("Engine.Object").unwrap();
        let decl = |vm: &mut Vm, name: &str, kind: PropKind| {
            PropertyDecl::new(vm.space.names.intern(name), kind)
        };
        let imp_ty = vm.space.classes.define_struct("Engine.Weapon.ImpactInfo", None, vec![]).unwrap();
        let union_props = vec![
            decl(vm, "ParameterName", PropKind::Name),
            decl(vm, "ImpactInfoData", PropKind::Struct(imp_ty)),
        ];
        let union_ty = vm
            .space
            .classes
            .define_struct("Engine.BehaviorBase.BehaviorParameterUnion", None, union_props)
            .unwrap();
        let bp_props = vec![decl(vm, "Parameters", PropKind::Array(Box::new(PropKind::Struct(union_ty))))];
        let bp_ty = vm
            .space
            .classes
            .define_struct("Engine.BehaviorBase.BehaviorParameters", None, bp_props)
            .unwrap();
        let ki_props = vec![
            decl(vm, "bIsInitialRunOfThisBehavior", PropKind::Bool),
            decl(vm, "bShouldReapplyBehavior", PropKind::Bool),
            decl(vm, "bPauseExecution", PropKind::Bool),
            decl(vm, "BehaviorFlags", PropKind::Int),
            decl(vm, "NextExecutionDelayTime", PropKind::Float),
        ];
        let ki_ty = vm
            .space
            .classes
            .define_struct("Engine.BehaviorBase.BehaviorKernelInfo", None, ki_props)
            .unwrap();
        let bbase_c = vm.space.classes.define("Engine.BehaviorBase", Some(obj_c), vec![]).unwrap();
        let run_beh_decl = FunctionDecl::native(
            ow_core::ObjectPath::parse("Engine.BehaviorBase.RunBehaviors").unwrap(),
            "BehaviorBase.RunBehaviors(array,object,object,object,behaviorparameters)",
        )
        .with_owner(bbase_c)
        .with_params(vec![
            decl(vm, "Behaviors", PropKind::Array(Box::new(PropKind::Object { class: bbase_c }))),
            decl(vm, "SelfObject", PropKind::Object { class: obj_c }),
            decl(vm, "MyInstigatorObject", PropKind::Object { class: obj_c }),
            decl(vm, "OtherEventParticipantObject", PropKind::Object { class: obj_c }),
            decl(vm, "EventData", PropKind::Struct(bp_ty)),
        ]);
        let run_beh_f = vm.declare_function(run_beh_decl).unwrap();
        vm.declare_method(bbase_c, "RunBehaviors", None, run_beh_f).unwrap();
        ow_behavior::kernel::natives::Pack.register(vm).unwrap();

        let beh_c = vm
            .space
            .classes
            .define("Engine.ToyImpactKillBehavior", Some(bbase_c), vec![])
            .unwrap();
        let apply_decl = FunctionDecl::native(
            ow_core::ObjectPath::parse("Engine.ToyImpactKillBehavior.ApplyBehavior").unwrap(),
            "ToyImpactKillBehavior.ApplyBehavior",
        )
        .with_owner(beh_c)
        .with_params(vec![
            decl(vm, "SelfObject", PropKind::Object { class: obj_c }),
            decl(vm, "KernelInfo", PropKind::Struct(ki_ty)).with_flags(0x100),
            decl(vm, "MyInstigatorObject", PropKind::Object { class: obj_c }),
            decl(vm, "OtherEventParticipantObject", PropKind::Object { class: obj_c }),
            decl(vm, "EventData", PropKind::Struct(bp_ty)),
        ]);
        let apply_f = vm.declare_function(apply_decl).unwrap();
        vm.declare_method(beh_c, "ApplyBehavior", None, apply_f).unwrap();
        let bc = beh_calls.clone();
        vm.register_native_for(
            apply_f,
            Rc::new(move |c: &mut ow_vm::api::NativeCall<'_>| {
                bc.set(bc.get() + 1);
                let _ = crate::hit::with_state(c.vm, |st| {
                    st.kills.push(crate::xp::Kill {
                        killed: Some(target_pawn),
                        killed_level: 4,
                        award: 125.0,
                        credits: vec![crate::xp::Credit {
                            controller: player_ctrl,
                            player_level: 8,
                            amount: 125,
                        }],
                    });
                });
                let ls = c.vm.service::<crate::loot::LootState>().unwrap();
                let mut pool = crate::loot::LootPool::default();
                pool.pool = "Pool_Impact".to_string();
                pool.tried = true;
                pool.returned = true;
                pool.items = vec![crate::loot::LootItem {
                    balance: String::new(),
                    manufacturer: String::new(),
                    pool: "Pool_Impact".to_string(),
                    class_name: "ToyImpactLoot".to_string(),
                    class: None,
                    level: 4,
                    drop_on_death: true,
                    dropped: true,
                }];
                ls.borrow_mut().drops.push(crate::loot::LootDrop {
                    pawn: target_pawn,
                    stage: 4,
                    awesome: 0,
                    below_kill_z: false,
                    pools: vec![pool],
                });
                Ok(Value::None)
            }),
        )
        .unwrap();
        let beh_obj = vm.instantiate(beh_c, "ImpactKillBeh").unwrap();
        let _ = vm.find_class("ToyWeaponGame.ToyFiringMode").unwrap();
        let resp_sid = vm
            .space
            .classes
            .struct_by_path("ToyWeaponGame.ToyFiringMode.BulletImpactEventData")
            .unwrap();
        (beh_obj, resp_sid)
    };

    let weapon = toy_weapon(&mut run, 10.0);
    let p = parts(&mut run, None, None);
    run.hold_weapon(weapon, &p).unwrap();
    let mode = run.held.unwrap().1.unwrap();
    {
        let vm = &mut run.world().vm;
        let mode = crate::hit::access::loaded(vm, mode).unwrap();
        let mut row = vm.space.classes.struct_defaults(resp_sid).unwrap();
        assert!(crate::hit::access::set_field(vm, &mut row, "DamageSurfaceType", Value::Byte(0)));
        assert!(crate::hit::access::set_field(vm, &mut row, "bDisableRegularBulletDamage", Value::Bool(true)));
        assert!(crate::hit::access::set_field(
            vm,
            &mut row,
            "Behaviors",
            Value::array(vec![Value::Object(Some(beh_obj))]),
        ));
        set(vm, mode, "ImpactResponses", Value::array(vec![row])).unwrap();
    }

    run.apply("fire:0");
    let rep = run.report(0.0);
    assert!(!run.failed(), "impact-only kill+loot fire:0 must succeed: {rep}");
    assert_eq!(beh_calls.get(), 1);
    assert!(
        rep.contains(r#""kill.Toy.L4.p8":{"award":125}"#),
        "impact-only kill must be reported: {rep}"
    );
    assert!(
        rep.contains(r#""loot.fire.Toy.L4.1.items_dropped":1"#)
            && rep.contains(r#""loot.fire.Toy.L4.1.Pool_Impact.items":1"#),
        "impact-only loot rows must be attributed and reported: {rep}"
    );
    let fire_step = result_of(&rep, "fire:0");
    assert!(
        fire_step.contains(r#""regular_damage_applied":false"#) && fire_step.contains(r#""loot":{"#),
        "impact-only fire result JSON must include loot: {fire_step}"
    );
}
