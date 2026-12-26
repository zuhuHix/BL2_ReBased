//! Owner: lane SLICE-GATE-HOST. Maintainer-approved Off port-fixture world setups for `ow-host --slice-gate`
//! (reusing the exact library-crate preloads and labelled stand-ins that pass 14/14 in `ow-package --slice-gate`,
//! without adding any external crate or depending on `ow-cli`).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Every stand-in and preload below is logged as `harness input:` and
//! remains **UNVERIFIED** in the running game (AGENTS.md rule 7).

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use ow_assets::movement::{CollisionWorld, MoveInput, MovementParams, Mover, Physics, Shape};
use ow_attr::AttributeSystem;
use ow_balance::types::{
    AwesomeLevel, BalanceSnapshot, ExpLevel, GameStage, LevelCapUpgrades, OpLevel, PlayerCount, Playthrough,
};
use ow_behavior::handlers::Pack as BehaviorPack;
use ow_behavior::provider::BehaviorError;
use ow_combat::run::{BridgeGain, PlayerBridge, Run};
use ow_core::fmt::fmt_f;
use ow_core::num::sqrt_f64;
use ow_core::{DetMap, DetSet, NotYet, ObjectPath, PackageName, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::{IdentityPolicy, LoadSet};
use ow_mission::bridge::{self, Gain, MissionScript, PLAYER_CLASS_PATH};
use ow_mission::slice::{DUMMY_PAWN, DUMMY_PROVIDER, FireMissionSlice, MISSION_PACKAGE};
use ow_mission::tracker::MissionSystem;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, ObjRef, PropAddr};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_package::package::Package;
use ow_package::props::{self, NoArrayTypes, PropValue};
use ow_vm::api::{NativePack, StubPolicy, Vm};
use ow_vm::error::VmError;
use ow_vm::interp::instantiate_from_defaults;
use ow_world::actors::SpawnRequest;
use ow_world::world::anim_node_init::{OWNER_RECORD, SPECIAL_MOVE_INTERFACE};
use ow_world::world::skeletal::{BoneBind, MeshBounds, ReferenceSkeleton, SkeletonBone, SkeletonSource};
use ow_world::world::{BalanceState, World};

use super::{Outcome, Stop, typed_stop};

// ------------------------------------------------------------------------------------------------ constants

pub const FIRE_MISSION: &str = "GD_Z1_RockPaperGenocide.M_RockPaperGenocide_Fire";
pub const FIRE_SOURCE: &str = "Sanctuary_Dynamic.upk";
pub const COPY_REFUSAL: &str = "another file holds this path under the identity policy";

pub const GLOBALS_DEFINITION: &str = "GD_Globals.General.Globals";
pub const ACCURACY_POOL: &str = "D_Resourcepools.PlayerPools.AccuracyPool";
pub const MAYA_MESH_PATH: &str = "Char_Siren.Mesh.Skel_SirenBody";
pub const PLAYER_TREE_PATH: &str = "GD_PlayerShared.Character.AnimTree_Player";
pub const MAYA_MESH_CLASS: &str = "Engine.SkeletalMeshComponent";
pub const PHASELOCK_SKILL: &str = "GD_Siren_Skills.Phaselock.ActionSkill_Phaselock";
pub const PHASELOCK_CAST: &str = "WillowGame.LiftActionSkill.OnActionSkillStarted";
pub const PHASELOCK_LIFTED_STATE: &str = "EPLS_Intro";
pub const PHASELOCK_ACTORS: [&str; 3] = [
    "WillowGame.WillowPlayerPawn",
    "WillowGame.WillowPlayerController",
    "WillowGame.WillowAIPawn",
];
pub const TARGET_MIND_FALLBACK: &str = "WillowGame.WillowMind";
pub const TARGET_FLAG_PROVIDER: &str = "GearboxFramework.IFlagProvider";
pub const TARGET_RULE_ENGINE_OWNER: &str = "GearboxFramework.IRuleEngineOwner";
pub const PHASELOCK_SETUP_OBJECTS: [&str; 1] =
    ["GD_Siren_Skills.Attributes.IsPhaselocked.PawnAttributeContextResolver_0"];

pub const EQUIP_WEAPON: &str = "GD_Weap_AssaultRifle.A_Weapons.WT_Bandit_AssaultRifle 1 \
    GD_Weap_AssaultRifle.A_Weapons.AR_Bandit Barrel=GD_Weap_AssaultRifle.Barrel.AR_Barrel_Bandit \
    Body=GD_Weap_AssaultRifle.Body.AR_Body_Bandit Grip=GD_Weap_AssaultRifle.Grip.AR_Grip_Jakobs \
    Material=GD_Weap_AssaultRifle.ManufacturerMaterials.Mat_BanditMade_1 \
    Sight=GD_Weap_AssaultRifle.Sight.AR_Sight_None Stock=GD_Weap_AssaultRifle.Stock.AR_Stock_Jakobs \
    Prefix=GD_Weap_Shared_Names.Name.Prefix_Bandit.Prefix_Grip_Jakobs \
    Title=GD_Weap_AssaultRifle.Name.Title_Bandit.Title__MashineGun";

pub const SETUP_MARK: &str = "world set-up: ";
pub const PSK_ROOTS_VAR: &str = "OPENWILLOW_PSK_EXPORTS";
pub const PSK_ROOTS_DEFAULT: &str = "local/external/psk";
pub const EXPORT_PROPERTY_OFFSET: usize = 4;

const WEAPON_CLASS: &str = "WillowGame.WillowWeapon";
const PAWN_CLASS: &str = "WillowGame.WillowPlayerPawn";
const CONTROLLER_CLASS: &str = "WillowGame.WillowPlayerController";
const MANAGER_CLASS: &str = "WillowGame.WillowInventoryManager";
const GAME_INFO_CLASS: &str = "WillowGame.WillowGameInfo";
const INITIALIZE_FN: &str = "WillowGame.WillowWeapon.InitializeInternal";
const EQUIP_FN: &str = "WillowGame.WillowWeapon.ApplyAllExternalAttributeEffects";
const UNEQUIP_FN: &str = "WillowGame.WillowWeapon.RemoveAllExternalAttributeEffects";
const CREATE_POOL_FN: &str = "Engine.ResourcePoolManager.CreatePool";
const GET_INVENTORY_DEFINITION: &str = "Engine.WillowInventory.GetInventoryDefinition";
const STARTUP_PACKAGE: &str = "Startup";
const SCALAR_EXPRESSION_CLASS: &str = "Engine.MaterialExpressionScalarParameter";

const BODY_WALK_CAP: usize = 64;
const MATERIAL_WALK_CAP: usize = 64;
const OBJECT_PATH_WALK_CAP: usize = 256;
const PLAYER_TREE_WALK_CAP: usize = 4096;
const INJURED_MAX_DEPTH: usize = 8;
const INJURED_MAX_OBJECTS: usize = 256;

/// Fixture drop coordinates for links 6 and 7 (Maya at origin facing +X).
pub const AIMED_AT: [f32; 3] = [150.0, 0.0, 0.0];
pub const DECOY_AT: [f32; 3] = [0.0, 45.0, 0.0];

pub const FIGHT_AREA_RECORD: &str =
    "docs/decisions/2026-11/2026-11-19-76-rust-slice-gate-link-2-fight-area-as-a-port-fixture.md";

/// Labelled PORT FIXTURE fight area cylinder around an offset from Sanctuary's first player start (UNVERIFIED).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FightArea {
    pub offset: [f64; 3],
    pub radius: f64,
    pub floor_above: f64,
    pub floor_below: f64,
}

pub const FIGHT_AREA: FightArea = FightArea {
    offset: [950.0, -50.0, 0.0],
    radius: 200.0,
    floor_above: ow_assets::movement::mover::SPAWN_LIFT,
    floor_below: ow_assets::movement::walk::MAX_DROP,
};

pub const ARRIVE_DIST: f64 = 16.0;
pub const OWN_COMPONENTS: [&str; 2] = ["SMComponent", "CylinderComponent"];

pub const TRACE_MISS_SETUP: &str = "harness input: the combat world answers Actor.TraceComponent on an attached \
     component with a miss (the hub's ruling on #799; UNVERIFIED)";
pub const COMBAT_COLLISION_SETUP: &str = "harness input: the combat world's collision service is link 9's NoLevel (an \
     UNVERIFIED stand-in, the hub's ruling for lane IMPL-COMBAT-WORLD-COLLISION: this world loads no level, so no \
     level geometry answers a trace or a box test)";
pub const AWARENESS_EXPOSURE_NO_LEVEL_LINE: &str = "harness input: CombatAwarenessHost answered AI line-of-sight \
     exposure = 1.0 (mapless NoLevel holds no occluding level geometry; hub ruling L3-R1, UNVERIFIED)";
pub const TARGET_SCENE_INPUT: &str = "harness input: the scene layer: the pickup worlds' empty scene \
     (ow_inventory::attach_mesh::SceneLayer; UNVERIFIED stand-in for the game's render, collision and physics registration)";
pub const GAME_INFO_INPUT: &str = "harness input: the pickup world's WorldInfo.Game is a class-default \
     WillowGame.WillowGameInfo with authority (an UNVERIFIED stand-in, as the combat run's deaths install one: this \
     world spawns no game info)";
pub const AT_REST_INPUT: &str = "harness input: the pickup world turns on GetSaveRotation's at-rest answer (the \
     hub's ruling on NATIVE_PICKUP_SAVE_ROTATION.md section 5; UNVERIFIED)";
pub const WORLD_INFO_INPUT: &str = "harness input: the pickup world's controller and pawn take the level's WorldInfo \
     (the pickup's; an UNVERIFIED stand-in: in the game every spawned actor has its level's WorldInfo)";

// ------------------------------------------------------------------------------------------------ helpers

pub fn script_err(where_: &str, msg: impl Into<String>) -> VmError {
    VmError::Script {
        function: where_.to_string(),
        message: msg.into(),
    }
}

pub fn setup_harness_lines(log: &[String]) -> Vec<String> {
    log.iter()
        .filter(|l| l.starts_with("harness input:"))
        .map(|l| format!("{SETUP_MARK}{l}"))
        .collect()
}

pub fn repo_root() -> PathBuf {
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    crate_dir.parent().and_then(Path::parent).unwrap_or(crate_dir).to_path_buf()
}

pub fn psk_roots() -> Vec<PathBuf> {
    let raw = std::env::var(PSK_ROOTS_VAR).ok();
    let named: Vec<PathBuf> = raw
        .as_deref()
        .unwrap_or("")
        .split(';')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .collect();
    if named.is_empty() {
        vec![repo_root().join(PSK_ROOTS_DEFAULT)]
    } else {
        named
    }
}

fn read_prop(vm: &Vm, o: ObjRef, name: &str) -> Result<Value, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm
        .space
        .prop(class, name)
        .ok_or_else(|| script_err("slice-gate-host", format!("{} declares no {name}", ow_attr::eval::class_path(&vm.space, o))))?;
    Ok(vm.space.read(o, PropAddr::scalar(p))?.clone())
}

pub fn write_prop(vm: &mut Vm, o: ObjRef, name: &str, v: Value) -> Result<(), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm
        .space
        .prop(class, name)
        .ok_or_else(|| script_err("slice-gate-host", format!("{} declares no {name}", ow_attr::eval::class_path(&vm.space, o))))?;
    Ok(vm.space.write(o, PropAddr::scalar(p), v)?)
}

fn object_val(v: &Value) -> Option<ObjRef> {
    match v {
        Value::Object(o) | Value::Interface(o) => *o,
        _ => None,
    }
}

fn make_from_defaults(vm: &mut Vm, class: &str) -> Result<ObjRef, VmError> {
    let c = vm.find_class(class)?;
    instantiate_from_defaults(vm, c)
}

fn find_object(vm: &mut Vm, path: &str) -> Result<ObjRef, VmError> {
    let p = ObjectPath::parse(path).map_err(|e| script_err("slice-gate-host", format!("{path}: {e}")))?;
    let found = vm.defs.find(&mut vm.space, &p);
    vm.log.extend(vm.defs.take_log());
    found
        .map_err(VmError::from)?
        .ok_or_else(|| script_err("slice-gate-host", format!("{path}: no package holds it")))
}

fn file_package(vm: &Vm, o: ObjRef) -> Option<ow_package::PackageId> {
    match vm.space.heap.get(o).map(|x| x.origin) {
        Ok(Origin::Export { package, .. } | Origin::Resource { package, .. }) => Some(package),
        _ => None,
    }
}

fn object_path(vm: &Vm, o: ObjRef) -> String {
    match vm.space.heap.get(o).map(|x| x.origin) {
        Ok(Origin::Export { package, index } | Origin::Resource { package, index }) => {
            ow_defs::identity::full_path(vm.defs.packages().get(package), index).unwrap_or_else(|_| format!("{o:?}"))
        }
        _ => {
            let mut parts = Vec::new();
            let mut cursor = Some(o);
            let mut visited = 0usize;
            while let Some(x) = cursor {
                if visited >= OBJECT_PATH_WALK_CAP {
                    break;
                }
                visited += 1;
                let Ok(obj) = vm.space.heap.get(x) else { break };
                parts.push(vm.space.names.text(obj.name).to_string());
                cursor = obj.outer;
            }
            parts.reverse();
            if parts.is_empty() { format!("{o:?}") } else { parts.join(".") }
        }
    }
}

fn object_slot(vm: &Vm, o: ObjRef, name: &str) -> Result<Option<ObjRef>, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let Some(p) = vm.space.prop(class, name) else {
        return Ok(None);
    };
    Ok(match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Object(r) => *r,
        _ => None,
    })
}

fn objects_of(vm: &Vm, o: ObjRef, name: &str) -> Result<Vec<ObjRef>, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let Some(p) = vm.space.prop(class, name) else {
        return Ok(Vec::new());
    };
    let v = vm.space.read(o, PropAddr::scalar(p))?;
    Ok(v.elements()
        .unwrap_or(&[])
        .iter()
        .filter_map(|e| match e {
            Value::Object(Some(x)) => Some(*x),
            _ => None,
        })
        .collect())
}

fn struct_field(vm: &Vm, v: &Value, name: &str) -> Option<Value> {
    let s = v.as_struct()?;
    let id = vm.space.names.find(name)?;
    let (index, _) = vm.space.classes.struct_layout(s.ty)?.field(id)?;
    s.fields.get(usize::try_from(index).ok()?).cloned()
}

fn set_struct_field(vm: &Vm, data: &mut Value, name: &str, v: Value) -> Result<(), VmError> {
    let Value::Struct(s) = data else {
        return Err(script_err("slice-gate-host", "DefinitionData is not a struct"));
    };
    let layout = vm
        .space
        .classes
        .struct_layout(s.ty)
        .ok_or_else(|| script_err("slice-gate-host", "struct has no layout"))?;
    let id = vm
        .space
        .names
        .find(name)
        .ok_or_else(|| script_err("slice-gate-host", format!("no field {name}")))?;
    let (at, _) = layout
        .field(id)
        .ok_or_else(|| script_err("slice-gate-host", format!("no field {name}")))?;
    let at = usize::try_from(at).map_err(|_| script_err("slice-gate-host", "field index out of range"))?;
    let fields = &mut Rc::make_mut(s).fields;
    *fields
        .get_mut(at)
        .ok_or_else(|| script_err("slice-gate-host", "field index past struct"))? = v;
    Ok(())
}

fn present(vm: &Vm, o: ObjRef) -> Result<bool, VmError> {
    let x = vm.space.heap.get(o)?;
    let slotless = vm
        .space
        .classes
        .get_layout(x.class)
        .is_some_and(|l| x.slots.len() < l.slot_count() as usize);
    Ok(!(vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || slotless))
}

fn class_ready(vm: &Vm, c: ClassId) -> bool {
    vm.space.classes.get_layout(c).is_some_and(|l| l.is_defined()) && vm.class_code_loaded(c)
}

pub fn preload_class(vm: &mut Vm, path: &str) -> (String, Result<(), VmError>) {
    let before = vm.space.classes.by_path(path);
    let layout_before = before.is_some_and(|c| vm.space.classes.get_layout(c).is_some_and(|l| l.is_defined()));
    let code_before = before.is_some_and(|c| vm.class_code_loaded(c));
    let state = |ready: bool| if ready { "ready" } else { "loaded at set-up" };
    match vm.find_class_if_present(path) {
        Ok(Some(c)) => {
            let code_after = vm.class_code_loaded(c);
            let code = match (code_before, code_after) {
                (true, _) => "ready",
                (false, true) => "loaded at set-up",
                (false, false) => "none to load",
            };
            let wrote = !layout_before || code == "loaded at set-up";
            let note = if wrote {
                " (a write; UNVERIFIED stand-in for the game having it loaded)"
            } else {
                ", nothing loaded"
            };
            (
                format!("harness input: set-up class {path}: layout {}, code {code}{note}", state(layout_before)),
                Ok(()),
            )
        }
        Ok(None) => (format!("harness input: set-up class {path}: not in the packages, nothing loaded"), Ok(())),
        Err(e) => (
            format!(
                "harness input: set-up class {path}: load failed: {}",
                ow_combat::hit::access::error_text(&e)
            ),
            Err(e),
        ),
    }
}

pub fn preload_object(vm: &mut Vm, path: &str) -> (String, Result<(), VmError>) {
    let parsed = match ObjectPath::parse(path) {
        Ok(p) => p,
        Err(e) => return (format!("harness input: set-up object {path}: not a path ({e})"), Err(script_err("slice-gate-host", e.to_string()))),
    };
    let loads = vm.defs.load_transitions();
    let found = vm.defs.find(&mut vm.space, &parsed);
    vm.log.extend(vm.defs.take_log());
    let object = match found {
        Ok(Some(o)) => o,
        Ok(None) => return (format!("harness input: set-up object {path}: not in the packages, nothing loaded"), Ok(())),
        Err(e) => return (format!("harness input: set-up object {path}: failed ({e})"), Err(VmError::Def(e))),
    };
    let loaded = vm.defs.ensure_loaded(&mut vm.space, object);
    vm.log.extend(vm.defs.take_log());
    match loaded {
        Err(e) => (format!("harness input: set-up object {path}: failed ({e})"), Err(VmError::Def(e))),
        Ok(()) if vm.defs.load_transitions() != loads => (
            format!("harness input: set-up object {path}: loaded at set-up (UNVERIFIED stand-in)"),
            Ok(()),
        ),
        Ok(()) => (format!("harness input: set-up object {path}: ready, nothing loaded"), Ok(())),
    }
}

pub fn resolve_interface(vm: &mut Vm, class: &str, iface: &str) -> (String, Result<(), VmError>) {
    let lookup = (vm.find_class_if_present(class), vm.find_class_if_present(iface));
    let (c, i) = match lookup {
        (Ok(Some(c)), Ok(Some(i))) => (c, i),
        (Err(e), _) | (_, Err(e)) => {
            return (
                format!(
                    "harness input: set-up interface check {class} implements {iface}: failed: {}",
                    ow_combat::hit::access::error_text(&e)
                ),
                Err(e),
            );
        }
        _ => {
            return (
                format!("harness input: set-up interface check {class} implements {iface}: not in packages"),
                Ok(()),
            );
        }
    };
    let (ck, ik, decoded) = {
        let code = vm.defs.code();
        match (code.key_of(c), code.key_of(i)) {
            (Some(ck), Some(ik)) => (
                ck,
                ik,
                code.class(ik).body_decoded() && code.super_chain(ck).all(|k| code.class(k).body_decoded()),
            ),
            _ => {
                return (
                    format!("harness input: set-up interface check {class} implements {iface}: no code key"),
                    Ok(()),
                );
            }
        }
    };
    let answer = vm.implements(c, i);
    if decoded {
        let strict = {
            let (code, store) = vm.defs.code_mut();
            code.implements_declared(store, ck, ik)
        };
        if !matches!(strict, Ok(Some(b)) if b == answer) {
            return (
                format!("harness input: set-up interface check {class} implements {iface}: unresolved"),
                Err(NotYet::not_read(
                    format!("set-up interface check {class} implements {iface}"),
                    "NATIVE_BODYCOMP_RENDER_HOOKS.md",
                )
                .into()),
            );
        }
    }
    (
        format!(
            "harness input: set-up interface check {class} implements {iface}: {} (UNVERIFIED stand-in)",
            if answer { "yes" } else { "no" }
        ),
        Ok(()),
    )
}

// ------------------------------------------------------------------------------------------------ skeleton & aim profiles

pub struct PskExports {
    roots: Vec<PathBuf>,
}

impl PskExports {
    pub fn new(roots: Vec<PathBuf>) -> Self {
        Self { roots }
    }

    fn file(&self, package: &str, leaf: &str) -> Result<Option<PathBuf>, String> {
        let bad = |name: &str| {
            name.is_empty()
                || name == "."
                || name == ".."
                || name.chars().any(|c| matches!(c, '/' | '\\' | ':' | '\0'))
        };
        if bad(package) || bad(leaf) {
            return Err(format!("invalid export component ({package:?}, {leaf:?})"));
        }
        for root in &self.roots {
            for ext in ["psk", "pskx"] {
                let candidate = root.join(package).join("SkeletalMesh3").join(format!("{leaf}.{ext}"));
                let is_file = match std::fs::metadata(&candidate) {
                    Ok(m) => m.is_file(),
                    Err(e) if matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory) => {
                        false
                    }
                    Err(e) => return Err(format!("{}: {e}", candidate.display())),
                };
                if !is_file {
                    continue;
                }
                let base = root.canonicalize().map_err(|e| format!("{}: {e}", root.display()))?;
                let real = candidate.canonicalize().map_err(|e| format!("{}: {e}", candidate.display()))?;
                if !real.starts_with(&base) {
                    return Err(format!("{} resolves outside export root", candidate.display()));
                }
                return Ok(Some(real));
            }
        }
        Ok(None)
    }
}

fn package_skeleton(bones: &[ow_assets::skeletal_lods::RefBone]) -> ReferenceSkeleton {
    ReferenceSkeleton {
        bones: bones
            .iter()
            .map(|b| SkeletonBone {
                name: b.name.clone(),
                parent: b.parent,
                bind: Some(BoneBind {
                    rotation: b.rotation,
                    translation: b.position,
                }),
            })
            .collect(),
    }
}

impl SkeletonSource for PskExports {
    fn skeleton(&self, package: &str, _path: &str, leaf: &str) -> Result<Option<ReferenceSkeleton>, String> {
        match self.file(package, leaf)? {
            Some(f) => {
                let mesh = ow_assets::skeletal::read_psk_file(&f).map_err(|e| e.to_string())?;
                Ok(Some(ReferenceSkeleton {
                    bones: mesh
                        .bones
                        .iter()
                        .map(|b| SkeletonBone {
                            name: b.name.clone(),
                            parent: b.parent,
                            bind: Some(BoneBind {
                                rotation: b.bind.rotation,
                                translation: b.bind.translation,
                            }),
                        })
                        .collect(),
                }))
            }
            None => Ok(None),
        }
    }

    fn skeleton_in(&self, package: &Package, index: i32) -> Result<Option<ReferenceSkeleton>, String> {
        let typer = ow_package::schema::SchemaTyper::new_empty();
        let read = ow_assets::skeletal_lods::read_lod_models(package, index, EXPORT_PROPERTY_OFFSET, &typer)
            .map_err(|e| e.to_string())?;
        Ok(Some(package_skeleton(&read.skeleton)))
    }

    fn lod_count_in(&self, package: &Package, index: i32) -> Result<Option<usize>, String> {
        let typer = ow_package::schema::SchemaTyper::new_empty();
        ow_assets::skeletal_lods::read_lod_models(package, index, EXPORT_PROPERTY_OFFSET, &typer)
            .map(|l| Some(l.prefix.lod_count))
            .map_err(|e| e.to_string())
    }

    fn lod_trailing_in(&self, package: &Package, index: i32) -> Result<Option<Vec<usize>>, String> {
        let typer = ow_package::schema::SchemaTyper::new_empty();
        ow_assets::skeletal_lods::read_lod_models(package, index, EXPORT_PROPERTY_OFFSET, &typer)
            .map(|l| Some(l.models.iter().map(|m| m.trailing).collect()))
            .map_err(|e| e.to_string())
    }

    fn mesh_bounds_in(&self, package: &Package, index: i32) -> Result<Option<MeshBounds>, String> {
        let typer = ow_package::schema::SchemaTyper::new_empty();
        let read = ow_assets::skeletal_lods::read_lod_models(package, index, EXPORT_PROPERTY_OFFSET, &typer)
            .map_err(|e| e.to_string())?;
        let p = &read.prefix;
        Ok(Some(MeshBounds {
            origin: p.bounds_origin,
            extent: p.bounds_extent,
            bones: p.bones,
        }))
    }
}

fn install_skeleton_source(vm: &mut Vm, roots: &[PathBuf]) -> Result<(), VmError> {
    vm.log.push(
        "harness input: skeleton source over UModel .psk exports / ow_assets::skeletal_lods (fitted layout, UNVERIFIED)"
            .to_string(),
    );
    ow_world::world::skeletal::SkeletalMeshes::install(vm, Box::new(PskExports::new(roots.to_vec())))
}

struct AssetProfiles;

impl ow_world::world::aim_profiles::ProfileSource for AssetProfiles {
    fn profiles_in(
        &self,
        package: &Package,
        index: i32,
        property_offset: usize,
    ) -> Result<ow_world::world::aim_profiles::SourceProfiles, String> {
        let read = ow_assets::aim_profiles::read_export(package, index, property_offset).map_err(|e| e.to_string())?;
        let profiles = read.profiles.map(|p| {
            p.into_iter()
                .map(|x| ow_world::world::aim_profiles::SourceProfile {
                    name: x.profile_name,
                    bones: x.components.into_iter().map(|c| c.bone_name).collect(),
                })
                .collect()
        });
        Ok((profiles, read.tags_end))
    }
}

fn install_profiles_reader(vm: &mut Vm) -> Result<(), VmError> {
    vm.log.push(
        "harness input: aim-offset profiles reader over ow_assets::aim_profiles (fitted layout, UNVERIFIED)".to_string(),
    );
    ow_world::world::aim_profiles::AimProfiles::install(vm, Box::new(AssetProfiles))
}

// ------------------------------------------------------------------------------------------------ combat world

#[derive(Debug, Clone, Copy, Default)]
pub struct CombatAwarenessHost;

impl ow_ai::awareness::vm::Host for CombatAwarenessHost {
    fn exposure(&mut self, vm: &mut Vm, _viewer: ObjRef, _target: ObjRef) -> Result<f32, VmError> {
        if vm.parity == ParityMode::Off
            && ow_world::placement::collision_model(vm)?.is_some_and(|m| m.holds_no_geometry())
        {
            vm.log.push(AWARENESS_EXPOSURE_NO_LEVEL_LINE.to_string());
            return Ok(1.0);
        }
        Err(NotYet::layer_absent("AI line-of-sight exposure", "level visibility raycast", "NATIVE_AI_AWARENESS.md").into())
    }

    fn targetables(&mut self, vm: &mut Vm) -> Result<Vec<ObjRef>, VmError> {
        ow_combat::reset_ai::targetables(vm)
    }

    fn can_be_targeted(&mut self, vm: &mut Vm, actor: ObjRef) -> Result<bool, VmError> {
        let entry = vm.space.heap.get(actor)?;
        let slotless = vm
            .space
            .classes
            .get_layout(entry.class)
            .is_some_and(|l| entry.slots.len() < l.slot_count() as usize);
        if vm.defs.is_unloaded(&vm.space, actor) || vm.defs.is_failed(&vm.space, actor) || slotless {
            return Err(NotYet::not_read(
                "CombatAwarenessHost.can_be_targeted: unloaded actor",
                "NATIVE_AI_AWARENESS.md",
            )
            .into());
        }
        let class = entry.class;
        let Some(prop) = vm.space.prop(class, "bCanTarget") else {
            return Ok(false);
        };
        let decl = vm.space.classes.decl(prop).ok_or_else(|| {
            script_err("CombatAwarenessHost.can_be_targeted", "bCanTarget has no declaration")
        })?;
        if !matches!(decl.kind, PropKind::Bool) || decl.array_dim != 1 {
            return Err(script_err(
                "CombatAwarenessHost.can_be_targeted",
                "bCanTarget is not declared as a scalar bool",
            ));
        }
        match vm.space.read(actor, PropAddr::scalar(prop))? {
            Value::Bool(b) => Ok(*b),
            other => Err(script_err(
                "CombatAwarenessHost.can_be_targeted",
                format!("bCanTarget holds {}, not a bool", other.kind_name()),
            )),
        }
    }
}

fn mission_error(e: BehaviorError) -> VmError {
    match e {
        BehaviorError::Vm(v) => v,
        other => script_err("mission script bridge", other.to_string()),
    }
}

fn preload_globals_def_into(vm: &mut Vm, globals: ObjRef, what: &str) -> Result<ObjRef, VmError> {
    let definition = find_object(vm, GLOBALS_DEFINITION)?;
    let loaded = vm.defs.ensure_loaded(&mut vm.space, definition);
    vm.log.extend(vm.defs.take_log());
    loaded.map_err(VmError::from)?;
    ow_inventory::globals::globals_schemas(vm, globals, what)?;
    write_prop(vm, globals, "TheGlobalsDefinition", Value::Object(Some(definition)))?;
    Ok(definition)
}

fn preload_globals_definition_if_unset(world: &mut World) -> Result<(), VmError> {
    let globals = world
        .query()
        .try_borrow()
        .map_err(|_| VmError::ServiceBorrowed("WorldQuery"))?
        .globals();
    if let Some(globals) = globals
        && matches!(
            ow_inventory::equip::read_prop(&world.vm, globals, "TheGlobalsDefinition"),
            Some(Value::Object(None))
        )
    {
        preload_globals_def_into(&mut world.vm, globals, "host slice-gate combat set-up")?;
        world.vm.log.push(format!(
            "harness input: preload {GLOBALS_DEFINITION} into TheGlobalsDefinition (UNVERIFIED stand-in)"
        ));
    }
    Ok(())
}

/// Bridge for `ow_combat::run::Run` carrying Maya's Off class-select harness preloads.
pub struct HostMissionBridge {
    script: MissionScript,
}

impl HostMissionBridge {
    pub fn new(world: &mut World) -> Result<Self, VmError> {
        let (package, path) = ow_combat::run::BRIDGE_MISSION;
        let package = PackageName::parse(package).map_err(|e| script_err("host-slice-gate", e.to_string()))?;
        let mission = MissionSystem::new(&mut world.vm, &package, path).map_err(mission_error)?;
        let script = MissionScript::new(world, &mission).map_err(mission_error)?;
        let globals = world
            .query()
            .try_borrow()
            .map_err(|_| VmError::ServiceBorrowed("WorldQuery"))?
            .globals();
        if let Some(globals) = globals {
            ow_world::world::pawn_data::set_up(&mut world.vm, globals)?;
        }
        preload_globals_definition_if_unset(world)?;
        Ok(Self { script })
    }
}

impl PlayerBridge for HostMissionBridge {
    fn player_controller(&self) -> ObjRef {
        self.script.player_controller()
    }

    fn player_pawn(&self, vm: &mut Vm) -> Result<ObjRef, VmError> {
        self.script.player_pawn(vm).map_err(mission_error)
    }

    fn set_player_experience(&self, vm: &mut Vm, level: i32, experience: i64) -> Result<(), VmError> {
        self.script.set_player_experience(vm, level, experience).map_err(mission_error)
    }

    fn update_experience_pool(&self, vm: &mut Vm) -> Result<(), VmError> {
        self.script.update_experience_pool(vm).map_err(mission_error)
    }

    fn take_gains(&self) -> Vec<BridgeGain> {
        self.script
            .take_gains()
            .into_iter()
            .map(|g| match g {
                Gain::Experience(n) => BridgeGain::new("experience", n, 0.0, 0.0),
                Gain::Level(n) => BridgeGain::new("level", n, 0.0, 0.0),
                Gain::SkillPoints(n) => BridgeGain::new("skill_points", n, 0.0, 0.0),
                _ => BridgeGain::new("unknown", 0, 0.0, 0.0),
            })
            .collect()
    }

    fn player_level(&self, vm: &Vm) -> Result<i32, VmError> {
        self.script.player_level(vm).map_err(mission_error)
    }

    fn experience_pool(&self) -> f32 {
        self.script.experience_pool()
    }

    fn errors(&self) -> Vec<String> {
        self.script.errors()
    }

    fn player_class(&self, vm: &mut Vm) -> Result<Option<ObjRef>, VmError> {
        let path = ObjectPath::parse(PLAYER_CLASS_PATH).map_err(|e| script_err("host-slice-gate", e.to_string()))?;
        let found = vm.defs.find(&mut vm.space, &path);
        vm.log.extend(vm.defs.take_log());
        found.map_err(VmError::Def)
    }

    fn select_player_class(&self, vm: &mut Vm) -> Result<(), VmError> {
        let controller = self.player_controller();
        if vm.parity != ParityMode::Off || has_player_class(vm, controller)? {
            return Ok(());
        }
        vm.log.push(format!(
            "harness input: load {PLAYER_CLASS_PATH} (to read PawnArchetypePath; UNVERIFIED harness load)"
        ));
        let class = self.player_class(vm)?;
        let before = ow_world::pools::Counters::read(vm);
        apply_maya_class_inputs(vm, controller, class)
            .map_err(|e| ow_world::pools::after_counted_writes(vm, before, e))
    }
}

fn has_player_class(vm: &Vm, controller: ObjRef) -> Result<bool, VmError> {
    let class = vm.space.heap.get(controller)?.class;
    Ok(vm
        .space
        .prop(class, "PlayerClass")
        .map(|p| vm.space.read(controller, PropAddr::scalar(p)).map(|v| !matches!(v, Value::Object(None))))
        .transpose()?
        .unwrap_or(false))
}

fn apply_maya_class_inputs(vm: &mut Vm, controller: ObjRef, class: Option<ObjRef>) -> Result<(), VmError> {
    let mut pawn_class = None;
    if let Some(definition) = class {
        let dclass = vm.space.heap.get(definition)?.class;
        let path_val = vm
            .space
            .prop(dclass, "PawnArchetypePath")
            .map(|p| vm.space.read(definition, PropAddr::scalar(p)).cloned())
            .transpose()?;
        if let Some(Value::Str(text)) = path_val
            && let Ok(parsed) = ObjectPath::parse(&text)
        {
            vm.log.push(format!(
                "harness input: preload {text} (UNVERIFIED stand-in for streaming load)"
            ));
            let found = vm.defs.find(&mut vm.space, &parsed);
            vm.log.extend(vm.defs.take_log());
            if let Some(archetype) = found.map_err(VmError::from)? {
                pawn_class = Some(vm.space.heap.get(archetype)?.class);
                load_same_package_references(vm, archetype)?;
                preload_body_composition(vm, archetype)?;
                preload_mesh_anim_sets(vm, archetype)?;
                preload_body_class_definitions(vm, archetype)?;
            }
        }
        preload_injured_attributes(vm, definition)?;
    }
    special_move_owner_setup(vm, pawn_class)?;
    preload_player_tree(vm)?;
    if vm.service::<ow_world::world::skeletal::SkeletalMeshes>().is_none() {
        install_skeleton_source(vm, &psk_roots())?;
    }
    if vm.service::<ow_world::world::aim_profiles::AimProfiles>().is_none() {
        install_profiles_reader(vm)?;
    }
    preload_mesh(vm, MAYA_MESH_PATH)?;
    preload_mesh_sockets(vm, MAYA_MESH_PATH)?;
    let (line, outcome) = preload_class(vm, ow_world::world::render_hooks::GEAR_LIKENESS);
    vm.log.push(line);
    outcome?;
    let (line, outcome) = resolve_interface(vm, MAYA_MESH_CLASS, ow_world::world::render_hooks::GEAR_LIKENESS);
    vm.log.push(line);
    outcome?;
    let own = vm.space.heap.get(controller)?.class;
    let state = vm.space.heap.get(controller)?.state;
    let Some(f) = vm.find_method(own, "ServerPlayerSelectClass", state)? else {
        return Err(script_err("host-slice-gate", "controller has no ServerPlayerSelectClass"));
    };
    vm.log.push(format!("harness input: ServerPlayerSelectClass({PLAYER_CLASS_PATH})"));
    vm.call(f, Some(controller), vec![Value::Str(PLAYER_CLASS_PATH.into())])?;
    Ok(())
}

fn load_same_package_references(vm: &mut Vm, archetype: ObjRef) -> Result<(), VmError> {
    let Some(home) = file_package(vm, archetype) else { return Ok(()) };
    let mut refs: Vec<ObjRef> = Vec::new();
    for v in &vm.space.heap.get(archetype)?.slots {
        if let Value::Object(Some(r)) = v
            && !refs.contains(r)
        {
            refs.push(*r);
        }
    }
    for r in refs {
        if file_package(vm, r) != Some(home) || !vm.defs.is_unloaded(&vm.space, r) {
            continue;
        }
        let path = object_path(vm, r);
        vm.log.push(format!("harness input: preload {path} (same package as archetype; UNVERIFIED)"));
        let res = vm.defs.ensure_loaded(&mut vm.space, r);
        vm.log.extend(vm.defs.take_log());
        res.map_err(VmError::from)?;
    }
    Ok(())
}

struct BodyWalk {
    home: ow_package::PackageId,
    package: String,
    visited: Vec<ObjRef>,
}

impl BodyWalk {
    fn visit(&mut self, vm: &mut Vm, o: ObjRef) -> Result<bool, VmError> {
        if self.visited.contains(&o) {
            return Ok(!vm.defs.is_unloaded(&vm.space, o));
        }
        if self.visited.len() >= BODY_WALK_CAP {
            return Ok(false);
        }
        self.visited.push(o);
        if file_package(vm, o) != Some(self.home) {
            let copy = vm.defs.load_export_of_file(&mut vm.space, o, self.home);
            vm.log.extend(vm.defs.take_log());
            return match copy {
                Ok(ow_defs::store::FileCopy::Loaded) => Ok(true),
                Ok(ow_defs::store::FileCopy::NotInFile) => Ok(false),
                Err(e) => Err(VmError::from(e)),
            };
        }
        if !vm.defs.is_unloaded(&vm.space, o) {
            return Ok(true);
        }
        let path = object_path(vm, o);
        vm.log.push(format!("harness input: preload {path} (export of {}; UNVERIFIED)", self.package));
        let res = vm.defs.ensure_loaded(&mut vm.space, o);
        vm.log.extend(vm.defs.take_log());
        res.map_err(VmError::from)?;
        Ok(true)
    }
}

fn preload_body_composition(vm: &mut Vm, archetype: ObjRef) -> Result<(), VmError> {
    let Some(home) = file_package(vm, archetype) else { return Ok(()) };
    let Some(body) = object_slot(vm, archetype, "BodyClass")? else { return Ok(()) };
    let package = vm.defs.packages().get(home).name.clone();
    let mut walk = BodyWalk { home, package, visited: Vec::new() };
    if walk.visit(vm, body)? {
        let class = vm.space.heap.get(body)?.class;
        if let Some(p) = vm.space.prop(class, "BodyComposition") {
            let comp = vm.space.read(body, PropAddr::scalar(p))?.clone();
            if let Some(list) = struct_field(vm, &comp, "Attachments") {
                let mut templates = Vec::new();
                for item in list.elements().unwrap_or(&[]) {
                    if let Some(Value::Object(Some(t))) = struct_field(vm, item, "Data")
                        .and_then(|d| struct_field(vm, &d, "ComponentData"))
                        .and_then(|c| struct_field(vm, &c, "Component"))
                        && !templates.contains(&t)
                    {
                        templates.push(t);
                    }
                }
                for t in templates {
                    if walk.visit(vm, t)?
                        && let Some(mesh) = object_slot(vm, t, "SkeletalMesh")?
                    {
                        walk.visit(vm, mesh)?;
                    }
                }
            }
        }
    }
    let mut bodies = vec![body];
    let mut next = 0;
    while let Some(&b) = bodies.get(next) {
        next += 1;
        if walk.visited.len() >= BODY_WALK_CAP {
            break;
        }
        if !walk.visit(vm, b)? {
            continue;
        }
        for h in objects_of(vm, b, "WeaponHoldDefs")?.into_iter().chain(object_slot(vm, b, "DefaultWeaponHoldDef")?) {
            walk.visit(vm, h)?;
        }
        if let Some(parent) = object_slot(vm, b, "WeaponActionParentClass")?
            && !bodies.contains(&parent)
        {
            bodies.push(parent);
        }
    }
    Ok(())
}

fn preload_one_unloaded(vm: &mut Vm, o: ObjRef, tag: &str) -> Result<bool, VmError> {
    if !vm.defs.is_unloaded(&vm.space, o) {
        return Ok(false);
    }
    let path = vm.defs.handle_path(o).unwrap_or_else(|| object_path(vm, o));
    vm.log.push(format!("harness input: set-up preload: {path} ({tag}; UNVERIFIED)"));
    let res = vm.defs.ensure_loaded(&mut vm.space, o);
    vm.log.extend(vm.defs.take_log());
    res.map_err(VmError::from)?;
    Ok(true)
}

fn preload_mesh_anim_sets(vm: &mut Vm, archetype: ObjRef) -> Result<(), VmError> {
    let mut sets: Vec<ObjRef> = Vec::new();
    if let Some(mesh) = object_slot(vm, archetype, "Mesh")?
        && present(vm, mesh)?
    {
        sets.extend(objects_of(vm, mesh, "AnimSets")?);
    }
    if let Some(body) = object_slot(vm, archetype, "BodyClass")? {
        let mut classes = Vec::new();
        let mut cursor = Some(body);
        while let Some(c) = cursor {
            if classes.contains(&c) || !present(vm, c)? {
                break;
            }
            classes.push(c);
            let mut holds = objects_of(vm, c, "WeaponHoldDefs")?;
            if let Some(d) = object_slot(vm, c, "DefaultWeaponHoldDef")?
                && !holds.contains(&d)
            {
                holds.push(d);
            }
            for hold in holds {
                let mut chain = Vec::new();
                let mut h = Some(hold);
                while let Some(x) = h {
                    if chain.contains(&x) || !present(vm, x)? {
                        break;
                    }
                    chain.push(x);
                    h = object_slot(vm, x, "ParentDefinition")?;
                }
                for x in chain.into_iter().rev() {
                    for s in objects_of(vm, x, "AnimSetList")? {
                        if !sets.contains(&s) {
                            sets.push(s);
                        }
                    }
                }
            }
            cursor = object_slot(vm, c, "WeaponActionParentClass")?;
        }
    }
    for set in sets {
        preload_one_unloaded(vm, set, "character anim set")?;
        if present(vm, set)? {
            for seq in objects_of(vm, set, "Sequences")? {
                preload_one_unloaded(vm, seq, "character anim sequence")?;
            }
        }
    }
    Ok(())
}

fn preload_body_class_definitions(vm: &mut Vm, archetype: ObjRef) -> Result<(), VmError> {
    let Some(body) = object_slot(vm, archetype, "BodyClass")? else { return Ok(()) };
    preload_one_unloaded(vm, body, "body class")?;
    if !present(vm, body)? {
        return Ok(());
    }
    let regions = objects_of(vm, body, "HitRegionList")?;
    let mut holders: Vec<ObjRef> = Vec::new();
    if let Some(d) = object_slot(vm, body, "DefaultHitRegion")?
        && regions.contains(&d)
    {
        holders.push(d);
    }
    let mut seen: Vec<ObjRef> = Vec::new();
    let mut visit = |vm: &mut Vm, o: ObjRef| -> Result<bool, VmError> {
        if seen.contains(&o) {
            return present(vm, o);
        }
        seen.push(o);
        preload_one_unloaded(vm, o, "body-class definition")?;
        if !present(vm, o)? {
            return Ok(false);
        }
        if let Some(def) = object_slot(vm, o, "BehaviorProviderDefinition")?
            && !seen.contains(&def)
        {
            seen.push(def);
            preload_one_unloaded(vm, def, "behavior provider definition")?;
            if present(vm, def)? {
                let class = vm.space.heap.get(def)?.class;
                if let Some(p) = vm.space.prop(class, "BehaviorSequences") {
                    let seqs = vm.space.read(def, PropAddr::scalar(p))?.clone();
                    let mut conds = Vec::new();
                    for item in seqs.elements().unwrap_or(&[]) {
                        if let Some(Value::Object(Some(c))) = struct_field(vm, item, "CustomEnableCondition") {
                            conds.push(c);
                        }
                    }
                    for c in conds {
                        if !seen.contains(&c) {
                            seen.push(c);
                            preload_one_unloaded(vm, c, "pass-2 condition")?;
                            if present(vm, c)?
                                && let Some(obj) = object_slot(vm, c, "LinkedObjective")?
                                && !seen.contains(&obj)
                            {
                                seen.push(obj);
                                preload_one_unloaded(vm, obj, "linked objective")?;
                            }
                        }
                    }
                }
            }
        }
        Ok(true)
    };
    for d in holders {
        visit(vm, d)?;
    }
    for region in regions {
        if visit(vm, region)?
            && let Some(death) = object_slot(vm, region, "OverrideDeathDef")?
        {
            visit(vm, death)?;
        }
    }
    for stance in objects_of(vm, body, "ScrapedStances")? {
        visit(vm, stance)?;
    }
    for name in ["DeathDef", "PlayerEventDef"] {
        if let Some(o) = object_slot(vm, body, name)? {
            visit(vm, o)?;
        }
    }
    Ok(())
}

struct InjuredWalk {
    seen: DetMap<ObjRef, usize>,
}

impl InjuredWalk {
    fn visit_obj(&mut self, vm: &mut Vm, o: ObjRef, depth: usize) -> Result<bool, VmError> {
        if depth >= INJURED_MAX_DEPTH {
            return Ok(false);
        }
        if let Some(&prev) = self.seen.get(&o) {
            if depth >= prev {
                return Ok(false);
            }
            self.seen.insert(o, depth);
            return present(vm, o);
        }
        if self.seen.len() >= INJURED_MAX_OBJECTS {
            return Ok(false);
        }
        self.seen.insert(o, depth);
        preload_one_unloaded(vm, o, "injured attribute handle")?;
        present(vm, o)
    }

    fn prop_val(vm: &Vm, o: ObjRef, name: &str) -> Result<Option<Value>, VmError> {
        let class = vm.space.heap.get(o)?.class;
        let Some(p) = vm.space.prop(class, name) else { return Ok(None) };
        Ok(Some(vm.space.read(o, PropAddr::scalar(p))?.clone()))
    }

    fn visit_resource(&mut self, vm: &mut Vm, r: ObjRef, d: usize) -> Result<(), VmError> {
        if !self.visit_obj(vm, r, d)? {
            return Ok(());
        }
        if let Some(res) = object_slot(vm, r, "ResourceContextResolver")? {
            self.visit_resolver(vm, res, d + 1)?;
        }
        Ok(())
    }

    fn visit_resolver(&mut self, vm: &mut Vm, r: ObjRef, d: usize) -> Result<(), VmError> {
        if !self.visit_obj(vm, r, d)? {
            return Ok(());
        }
        for f in ["Resource", "PrimaryHandResource", "OffHandResource"] {
            if let Some(res) = object_slot(vm, r, f)? {
                self.visit_resource(vm, res, d + 1)?;
            }
        }
        if let Some(exprs) = Self::prop_val(vm, r, "ValueExpressions")? {
            self.visit_cond_exprs(vm, &exprs, d + 1)?;
        }
        for f in ["DefaultValue", "BaseValue"] {
            if let Some(init) = Self::prop_val(vm, r, f)? {
                self.visit_init_data(vm, &init, d + 1)?;
            }
        }
        Ok(())
    }

    fn visit_attr(&mut self, vm: &mut Vm, a: ObjRef, d: usize) -> Result<(), VmError> {
        if !self.visit_obj(vm, a, d)? {
            return Ok(());
        }
        for chain in ["ContextResolverChain", "ValueResolverChain"] {
            for res in objects_of(vm, a, chain)? {
                self.visit_resolver(vm, res, d + 1)?;
            }
        }
        if let Some(res) = object_slot(vm, a, "Resource")? {
            self.visit_resource(vm, res, d + 1)?;
        }
        if let Some(base) = Self::prop_val(vm, a, "BaseValue")? {
            self.visit_init_data(vm, &base, d + 1)?;
        }
        Ok(())
    }

    fn visit_cond_exprs(&mut self, vm: &mut Vm, cond: &Value, d: usize) -> Result<(), VmError> {
        if d >= INJURED_MAX_DEPTH {
            return Ok(());
        }
        if let Some(def_v) = struct_field(vm, cond, "DefaultBaseValue") {
            self.visit_init_data(vm, &def_v, d)?;
        }
        if let Some(list) = struct_field(vm, cond, "ConditionalExpressionList") {
            for entry in list.elements().unwrap_or(&[]) {
                if let Some(exprs) = struct_field(vm, entry, "Expressions") {
                    for expr in exprs.elements().unwrap_or(&[]) {
                        for op in ["AttributeOperand1", "AttributeOperand2"] {
                            if let Some(Value::Object(Some(attr))) = struct_field(vm, expr, op) {
                                self.visit_attr(vm, attr, d)?;
                            }
                        }
                    }
                }
                if let Some(if_true) = struct_field(vm, entry, "BaseValueIfTrue") {
                    self.visit_init_data(vm, &if_true, d)?;
                }
            }
        }
        Ok(())
    }

    fn visit_init_def(&mut self, vm: &mut Vm, def: ObjRef, d: usize) -> Result<(), VmError> {
        if !self.visit_obj(vm, def, d)? {
            return Ok(());
        }
        if let Some(formula) = Self::prop_val(vm, def, "ValueFormula")? {
            for term in ["Multiplier", "Level", "Power", "Offset"] {
                if let Some(init) = struct_field(vm, &formula, term) {
                    self.visit_init_data(vm, &init, d + 1)?;
                }
            }
        }
        if let Some(cond) = Self::prop_val(vm, def, "ConditionalInitialization")? {
            self.visit_cond_exprs(vm, &cond, d + 1)?;
        }
        if let Some(var) = Self::prop_val(vm, def, "RandomVariance")? {
            for bound in ["LowerBound", "UpperBound"] {
                if let Some(init) = struct_field(vm, &var, bound) {
                    self.visit_init_data(vm, &init, d + 1)?;
                }
            }
        }
        if let Some(range) = Self::prop_val(vm, def, "RangeRestriction")? {
            for bound in ["MinValue", "MaxValue"] {
                if let Some(init) = struct_field(vm, &range, bound) {
                    self.visit_init_data(vm, &init, d + 1)?;
                }
            }
        }
        Ok(())
    }

    fn visit_init_data(&mut self, vm: &mut Vm, init: &Value, d: usize) -> Result<(), VmError> {
        if d >= INJURED_MAX_DEPTH {
            return Ok(());
        }
        if let Some(Value::Object(Some(attr))) = struct_field(vm, init, "BaseValueAttribute") {
            self.visit_attr(vm, attr, d)?;
        }
        if let Some(Value::Object(Some(def))) = struct_field(vm, init, "InitializationDefinition") {
            self.visit_init_def(vm, def, d)?;
        }
        Ok(())
    }

    fn visit_effect_array(&mut self, vm: &mut Vm, holder: ObjRef, prop: &str, d: usize) -> Result<(), VmError> {
        let Some(list) = Self::prop_val(vm, holder, prop)? else { return Ok(()) };
        for entry in list.elements().unwrap_or(&[]) {
            if let Some(Value::Object(Some(attr))) = struct_field(vm, entry, "AttributeToModify") {
                self.visit_attr(vm, attr, d)?;
            }
            for f in ["BaseModifierValue", "PerGradeUpgrade"] {
                if let Some(init) = struct_field(vm, entry, f) {
                    self.visit_init_data(vm, &init, d)?;
                }
            }
        }
        Ok(())
    }

    fn visit_behavior(&mut self, vm: &mut Vm, beh: ObjRef, d: usize) -> Result<(), VmError> {
        if !self.visit_obj(vm, beh, d)? {
            return Ok(());
        }
        self.visit_effect_array(vm, beh, "AttributeEffects", d + 1)?;
        if let Some(skill) = object_slot(vm, beh, "AttributeEffect")?
            && self.visit_obj(vm, skill, d + 1)?
        {
            self.visit_effect_array(vm, skill, "SkillEffectDefinitions", d + 2)?;
        }
        if let Some(pct) = Self::prop_val(vm, beh, "Percentage")? {
            self.visit_init_data(vm, &pct, d + 1)?;
        }
        if let Some(res) = object_slot(vm, beh, "Resource")? {
            self.visit_resource(vm, res, d + 1)?;
        }
        Ok(())
    }
}

fn preload_injured_attributes(vm: &mut Vm, class_def: ObjRef) -> Result<(), VmError> {
    if !present(vm, class_def)? {
        return Ok(());
    }
    let Some(injured_def) = object_slot(vm, class_def, "CharacterInjuredDefinition")? else {
        return Ok(());
    };
    let mut walk = InjuredWalk { seen: DetMap::new() };
    if !walk.visit_obj(vm, injured_def, 0)? {
        return Ok(());
    }
    walk.visit_effect_array(vm, injured_def, "InjuredAttributeModifiers", 1)?;
    for beh in objects_of(vm, injured_def, "InjuredBehaviors")? {
        walk.visit_behavior(vm, beh, 1)?;
    }
    Ok(())
}

fn special_move_owner_setup(vm: &mut Vm, pawn: Option<ClassId>) -> Result<(), VmError> {
    let (line, outcome) = preload_class(vm, SPECIAL_MOVE_INTERFACE);
    vm.log.push(line);
    outcome?;
    let Some(pawn) = pawn else { return Ok(()) };
    let Some(iface) = vm.space.classes.by_path(SPECIAL_MOVE_INTERFACE) else { return Ok(()) };
    let (ck, ik, decoded) = {
        let code = vm.defs.code();
        let (Some(ck), Some(ik)) = (code.key_of(pawn), code.key_of(iface)) else { return Ok(()) };
        (ck, ik, code.class(ik).body_decoded() && code.super_chain(ck).all(|k| code.class(k).body_decoded()))
    };
    if !decoded {
        return Ok(());
    }
    let _ = vm.resolve_interface_tables(pawn);
    let strict = {
        let (code, store) = vm.defs.code_mut();
        code.implements_declared(store, ck, ik)
    };
    let read = vm.defs.code().implements_resolved_chain(ck, ik);
    if !matches!((strict, read), (Ok(Some(a)), Ok(b)) if a == b) {
        return Err(NotYet::not_read("set-up interface tables for SpecialMoveInterface", OWNER_RECORD).into());
    }
    vm.log.push(format!(
        "harness input: set-up interface tables resolved for {SPECIAL_MOVE_INTERFACE} (UNVERIFIED stand-in)"
    ));
    Ok(())
}

fn objects_in(v: &Value, out: &mut Vec<ObjRef>) {
    match v {
        Value::Object(Some(o)) => out.push(*o),
        Value::Struct(s) => s.fields.iter().for_each(|f| objects_in(f, out)),
        Value::Array(a) => a.iter().for_each(|e| objects_in(e, out)),
        _ => {}
    }
}

fn preload_player_tree(vm: &mut Vm) -> Result<(), VmError> {
    let path = ObjectPath::parse(PLAYER_TREE_PATH).map_err(|e| script_err("host-slice-gate", e.to_string()))?;
    vm.log.push(format!("harness input: preload {PLAYER_TREE_PATH} (UNVERIFIED stand-in)"));
    let found = vm.defs.find(&mut vm.space, &path);
    vm.log.extend(vm.defs.take_log());
    let Some(tree) = found.map_err(VmError::Def)? else { return Ok(()) };
    let mut seen = vec![tree];
    let mut next = 0;
    while next < seen.len() && next < PLAYER_TREE_WALK_CAP {
        let o = seen[next];
        next += 1;
        let loaded = vm.defs.ensure_loaded(&mut vm.space, o);
        vm.log.extend(vm.defs.take_log());
        loaded.map_err(VmError::Def)?;
        let class = vm.space.heap.get(o)?.class;
        for name in ["Children", "SkelControlLists", "NextControl"] {
            let Some(p) = vm.space.prop(class, name) else { continue };
            let mut found = Vec::new();
            objects_in(vm.space.read(o, PropAddr::scalar(p))?, &mut found);
            for r in found {
                if !seen.contains(&r) {
                    seen.push(r);
                }
            }
        }
    }
    Ok(())
}

fn preload_mesh(vm: &mut Vm, path: &str) -> Result<(), VmError> {
    let parsed = ObjectPath::parse(path).map_err(|e| script_err("host-slice-gate", e.to_string()))?;
    vm.log.push(format!("harness input: preload {path} (Maya skeletal mesh; UNVERIFIED stand-in)"));
    let found = vm.defs.find(&mut vm.space, &parsed);
    vm.log.extend(vm.defs.take_log());
    let Some(mesh) = found.map_err(VmError::Def)? else { return Ok(()) };
    let loaded = vm.defs.ensure_loaded(&mut vm.space, mesh);
    vm.log.extend(vm.defs.take_log());
    loaded.map_err(VmError::Def)
}

fn preload_mesh_sockets(vm: &mut Vm, path: &str) -> Result<(), VmError> {
    vm.log.push(format!("harness input: preload sockets of {path} (UNVERIFIED stand-in)"));
    let parsed = ObjectPath::parse(path).map_err(|e| script_err("host-slice-gate", e.to_string()))?;
    let found = vm.defs.find(&mut vm.space, &parsed);
    vm.log.extend(vm.defs.take_log());
    let Some(mesh) = found.map_err(VmError::Def)? else { return Ok(()) };
    let class = vm.space.heap.get(mesh)?.class;
    let Some(p) = vm.space.prop(class, "Sockets") else { return Ok(()) };
    let items = vm.space.read(mesh, PropAddr::scalar(p))?.elements().unwrap_or(&[]).to_vec();
    for item in items {
        let Value::Object(Some(s)) = item else { continue };
        if vm.defs.is_unloaded(&vm.space, s) {
            let r = vm.defs.ensure_loaded(&mut vm.space, s);
            vm.log.extend(vm.defs.take_log());
            r.map_err(VmError::Def)?;
        }
    }
    Ok(())
}

/// Builds the Off combat `Run` and its `HostMissionBridge` used by Links 1, 3, 4, 5, 13, and 14.
pub fn build_combat_run(cooked: &Path) -> Result<(Run, Rc<HostMissionBridge>), VmError> {
    let defs = DefStore::open(cooked.to_path_buf(), IdentityPolicy::FirstInScanOrder, ParityMode::Off)
        .map_err(VmError::Def)?;
    let attrs = AttributeSystem::standard().map_err(VmError::Attr)?;
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(attrs), ParityMode::Off)
        .with_stub_policy(StubPolicy::refuse_all());
    ow_vm::natives_core::register(&mut vm)?;
    let snapshot = BalanceSnapshot::new(
        Playthrough::NORMAL,
        OpLevel::new(0).map_err(|e| script_err("host-slice-gate", e.to_string()))?,
        PlayerCount::SINGLE,
        ExpLevel::new(1),
        GameStage(1),
        AwesomeLevel::new(0),
        LevelCapUpgrades::ALL,
    )
    .map_err(|e| script_err("host-slice-gate", e.to_string()))?;
    let pack = ow_combat::hit::Pack;
    let manager = ow_skills::action_skill::manager::Pack;
    let pawn_data = ow_world::world::pawn_data::Pack;
    let skill_tree = ow_skills::tree::init::Pack;
    let packs: [&dyn NativePack; 4] = [&pack, &manager, &pawn_data, &skill_tree];
    let mut world = World::new(vm, BalanceState::new(snapshot), &packs).map_err(|e| match e {
        ow_world::world::WorldError::Vm(v) => v,
        other => script_err("host-slice-gate", other.to_string()),
    })?;

    ow_world::world::online::register_offline_engine(&mut world.vm)?;
    ow_world::world::physx_level::set_physx_level(&mut world.vm, ow_world::world::physx_level::HARNESS_PHYSX_LEVEL)?;
    ow_inventory::equip::material_instances::register(&mut world.vm)?;
    ow_inventory::attach_mesh::bind_engine_attach(&mut world.vm)?;
    ow_inventory::manager::register_iterators(&mut world.vm)?;
    ow_inventory::pickup::register_get_inventory_pawn(&mut world.vm)?;
    ow_inventory::link6::register_play_ak_event(&mut world.vm)?;
    ow_inventory::equip::natives::register_remove_modifier(&mut world.vm)?;
    ow_behavior::kernel::register_get_behavior_context(&mut world.vm)?;
    ow_combat::starting_values::preload_kinds(&mut world.vm)?;
    ow_combat::links5_13_14::install_queries(&mut world.vm)?;
    ow_combat::links5_13_14::bind_resolve_context(&mut world.vm)?;
    ow_combat::protection_timer::bind_add_modifier(&mut world.vm)?;
    ow_skills::action_skill::special_move::register(&mut world.vm)?;
    ow_skills::action_skill::register_get_sm_component(&mut world.vm)?;
    ow_ai::awareness::vm::Pack.register(&mut world.vm)?;

    ow_world::placement::install_collision(&mut world.vm, Rc::new(ow_world::placement::NoLevel))?;
    world.vm.log.push(COMBAT_COLLISION_SETUP.to_string());
    ow_world::world::set_physics::enable_no_level_base_search(&mut world.vm)?;
    ow_combat::spawn_positions::enable_spawn_positions(&mut world.vm)?;
    ow_combat::bleed_natives::enable_headless_no_geometry_teleport(&mut world.vm)?;
    ow_world::world::actor_trace::enable_no_level_world_geometry_trace_miss(&mut world.vm)?;

    let bridge = HostMissionBridge::new(&mut world)?;

    ow_combat::bcyl_tail::enable_trace_component_miss(&mut world.vm)?;
    world.vm.log.push(TRACE_MISS_SETUP.to_string());
    ow_world::world::proxy_natives::enable_nothing_touched(&mut world.vm)?;
    ow_combat::combat_music::enable_threat_model_no_op(&mut world.vm)?;
    ow_combat::bleed_natives::enable_headless_presentation(&mut world.vm)?;
    ow_combat::xp::enable_headless_xp_presentation_no_op(&mut world.vm)?;
    let flags = ow_inventory::attach_mesh::particle_activation::ParticleEngineFlags::SLICE;
    ow_inventory::attach_mesh::particle_activation::add_particle_engine_flags(&mut world.vm, flags)?;
    world.vm.log.push(
        "harness input: ParticleSystemComponent engine flags: SLICE preset (UNVERIFIED)".to_string(),
    );
    ow_inventory::link6::enable_audio_stand_in(&mut world.vm)?;
    preload_globals_definition_if_unset(&mut world)?;
    let willow_globals = world
        .query()
        .try_borrow()
        .map_err(|_| VmError::ServiceBorrowed("WorldQuery"))?
        .globals();
    if let Some(wg) = willow_globals
        && let Some(Value::Object(Some(gdef))) = ow_inventory::equip::read_prop(&world.vm, wg, "TheGlobalsDefinition")
    {
        if world.vm.defs.is_unloaded(&world.vm.space, gdef) {
            world.vm.defs.ensure_loaded(&mut world.vm.space, gdef)?;
            world.vm.log.extend(world.vm.defs.take_log());
        }
        ow_ai::awareness::vm::install(&mut world.vm, Rc::new(std::cell::RefCell::new(CombatAwarenessHost)), gdef)?;
    }
    ow_combat::combat_music::preload_manager_inputs(&mut world.vm)?;
    ow_combat::links34_tail::preload_dialog_globals(&mut world.vm)?;
    ow_combat::links5_13_14::resolve_mind_tables(&mut world.vm)?;
    ow_combat::shield_stage::resolve_player_pawn_tables(&mut world.vm)?;
    ow_combat::xp::resolve_balanced_actor_tables(&mut world.vm)?;
    ow_combat::links5_13_14::enable_down_telemetry_no_op(&mut world.vm)?;
    ow_combat::run::enable_player_pawn_during_set_up(&mut world.vm)?;

    let bridge = Rc::new(bridge);
    let dyn_bridge: Rc<dyn PlayerBridge> = Rc::clone(&bridge) as Rc<dyn PlayerBridge>;
    let run = Run::with_bridge(world, Some(dyn_bridge))?;
    Ok((run, bridge))
}

// ------------------------------------------------------------------------------------------------ link 2 fight area

#[derive(Debug)]
pub enum FightAreaError {
    Vm(VmError),
    Check(String),
}

impl From<VmError> for FightAreaError {
    fn from(e: VmError) -> Self {
        Self::Vm(e)
    }
}

pub fn fight_area_centre(area: &FightArea, start: [f64; 3]) -> [f64; 3] {
    [start[0] + area.offset[0], start[1] + area.offset[1], start[2] + area.offset[2]]
}

pub fn horizontal(a: [f64; 3], b: [f64; 3]) -> f64 {
    let (dx, dy) = (a[0] - b[0], a[1] - b[1]);
    sqrt_f64(dx * dx + dy * dy)
}

fn distance3(a: [f64; 3], b: [f64; 3]) -> f64 {
    let (dx, dy, dz) = (a[0] - b[0], a[1] - b[1], a[2] - b[2]);
    sqrt_f64(dx * dx + dy * dy + dz * dz)
}

pub fn fight_area_stop(err: &FightAreaError) -> (Outcome, Stop) {
    match err {
        FightAreaError::Vm(e) => typed_stop("fight_area", e),
        FightAreaError::Check(text) => (
            Outcome::Error,
            Stop {
                step: "fight_area".into(),
                text: text.clone(),
                ..Stop::default()
            },
        ),
    }
}

fn after_writes_fa(f: FightAreaError) -> FightAreaError {
    match f {
        FightAreaError::Vm(VmError::NotYet(n)) if !n.what.starts_with("stopped after partial writes") => {
            FightAreaError::Vm(VmError::NotYet(n.after_partial_writes()))
        }
        other => other,
    }
}

fn gate_world_for_dummy(cooked: &Path) -> Result<World, VmError> {
    let defs = DefStore::open(cooked.to_path_buf(), IdentityPolicy::FirstInScanOrder, ParityMode::Off)?;
    let attrs = AttributeSystem::standard()?;
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(attrs), ParityMode::Off);
    ow_vm::natives_core::register(&mut vm)?;
    let snapshot = BalanceSnapshot::new(
        Playthrough::NORMAL,
        OpLevel::new(0).map_err(|e| script_err("fight_area", e.to_string()))?,
        PlayerCount::SINGLE,
        ExpLevel::new(1),
        GameStage(1),
        AwesomeLevel::new(0),
        LevelCapUpgrades::ALL,
    )
    .map_err(|e| script_err("fight_area", e.to_string()))?;
    let combat = ow_combat::hit::Pack;
    let inventory = ow_inventory::manager::Pack;
    let packs: [&dyn NativePack; 2] = [&combat, &inventory];
    let mut world = World::new(vm, BalanceState::new(snapshot), &packs).map_err(|e| match e {
        ow_world::world::WorldError::Vm(v) => v,
        other => script_err("fight_area", other.to_string()),
    })?;
    let info = make_from_defaults(&mut world.vm, "Engine.WorldInfo")?;
    world
        .actors()
        .try_borrow_mut()
        .map_err(|_| VmError::ServiceBorrowed("Actors"))?
        .place_world_info(info)?;
    Ok(world)
}

fn dummy_shape(vm: &mut Vm) -> Result<Shape, FightAreaError> {
    let path = ObjectPath::parse(DUMMY_PAWN).map_err(|e| FightAreaError::Check(e.to_string()))?;
    let holders = vm.defs.owners(&path).map_err(VmError::from)?;
    let Some(holder) = holders.holders.first() else {
        return Err(FightAreaError::Check(format!("no package holds {DUMMY_PAWN}")));
    };
    let Some(id) = holder.id else {
        return Err(FightAreaError::Check(format!("holder of {DUMMY_PAWN} is not loaded")));
    };
    let (_, store) = vm.defs.code_mut();
    let pkg = store.shared(id);
    let unreadable = |what: &str| {
        FightAreaError::Vm(
            NotYet::not_read(format!("fight area: dummy collision cylinder ({what})"), FIGHT_AREA_RECORD).into(),
        )
    };
    let own = props::read_tagged(&pkg, holder.export, ow_object::prefix::PropertyPrefix::Ordinary.bytes(), &NoArrayTypes)
        .map_err(|e| unreadable(&e.to_string()))?
        .entries;
    let comp = match own.iter().find(|e| e.name == "CylinderComponent").map(|e| &e.value) {
        Some(PropValue::Object(r)) if *r > 0 => *r,
        _ => return Err(unreadable("CylinderComponent")),
    };
    let cyl = props::read_tagged(&pkg, comp, ow_object::prefix::PropertyPrefix::Component.bytes(), &NoArrayTypes)
        .map_err(|e| unreadable(&e.to_string()))?
        .entries;
    let read_f = |name: &str| match cyl.iter().find(|e| e.name == name).map(|e| &e.value) {
        Some(PropValue::Float(x)) if x.is_finite() && *x > 0.0 => Ok(f64::from(*x)),
        _ => Err(unreadable(name)),
    };
    Ok(Shape::Cylinder {
        radius: read_f("CollisionRadius")?,
        half_height: read_f("CollisionHeight")?,
    })
}

fn floor_spot(
    world: &CollisionWorld,
    area: &FightArea,
    walker: &MovementParams,
    shape: Shape,
    centre: [f64; 3],
) -> Result<[f64; 3], FightAreaError> {
    if !centre.iter().all(|v| v.is_finite()) {
        return Err(FightAreaError::Check("fight area centre is not finite".into()));
    }
    let start = [centre[0], centre[1], centre[2] + area.floor_above];
    let end = [centre[0], centre[1], centre[2] - area.floor_below];
    let hit = world.trace(&shape, start, end);
    if hit.start_solid {
        return Err(FightAreaError::Check("dummy floor search starts in solid".into()));
    }
    if !hit.blocked() {
        return Err(FightAreaError::Check("no floor under fight area centre".into()));
    }
    if hit.normal[2].is_nan() || hit.normal[2] < walker.walkable_floor_z {
        return Err(FightAreaError::Check("floor under fight area centre is not walkable".into()));
    }
    if world.trace(&shape, hit.end, hit.end).start_solid {
        return Err(FightAreaError::Check("dummy stands in solid on fight area floor".into()));
    }
    Ok(hit.end)
}

fn reachable(
    world: &CollisionWorld,
    walker: &MovementParams,
    from: [f64; 3],
    shape: Shape,
    to: [f64; 3],
) -> Result<(), FightAreaError> {
    let step = walker.max_step_height;
    let feet = (from[2] - walker.shape.half_height()) - (to[2] - shape.half_height());
    if feet.is_nan() || feet.abs() > step {
        return Err(FightAreaError::Check("Maya and dummy are not on the same floor".into()));
    }
    let dt = ow_assets::movement::sanctuary::walk_dt();
    let straight = horizontal(from, to) / (walker.ground_speed * dt);
    let budget = ow_assets::movement::geom::floor_index(2.0 * straight + 2.0 / dt, 1_000_000);
    let mut mover = Mover::spawn(*walker, from, ow_core::units::Rotator::new(0, 0, 0));
    mover.physics = Physics::Walking;
    let lowest = from[2] - step;
    for _ in 0..budget {
        if horizontal(mover.location, to) <= ARRIVE_DIST {
            return Ok(());
        }
        let (dx, dy) = (to[0] - mover.location[0], to[1] - mover.location[1]);
        mover.tick(world, &MoveInput::new(dx, dy, false, 0, 0), dt);
        if mover.location[2].is_nan() || mover.location[2] < lowest {
            return Err(FightAreaError::Check("Maya dropped below start floor walking to dummy".into()));
        }
    }
    Err(FightAreaError::Check("Maya could not reach dummy within tick budget".into()))
}

/// Checks Maya's reach and places the target dummy at the floor under `centre` through `ow_world::actors::spawn`.
pub fn place_fight_area_dummy(
    cooked: &Path,
    collision: &CollisionWorld,
    area: &FightArea,
    centre: [f64; 3],
    maya: [f64; 3],
) -> Result<[f64; 3], FightAreaError> {
    let mut world = gate_world_for_dummy(cooked)?;
    let actors = world.actors();
    let info = actors
        .try_borrow()
        .map_err(|_| FightAreaError::Check("actor list is borrowed".into()))?
        .world_info()
        .ok_or_else(|| FightAreaError::Check("fight area world has no WorldInfo".into()))?;
    let vm = &mut world.vm;
    let shape = dummy_shape(vm)?;
    let spot = floor_spot(collision, area, &MovementParams::maya(), shape, centre)?;
    reachable(collision, &MovementParams::maya(), maya, shape, spot)?;
    let mut loc_val = ow_combat::hit::access::get(vm, info, "Location")?
        .ok_or_else(|| FightAreaError::Check("WorldInfo has no Location".into()))?;
    for (axis, x) in ["X", "Y", "Z"].into_iter().zip(spot) {
        if !ow_combat::hit::access::set_field(vm, &mut loc_val, axis, Value::Float(ow_combat::hit::access::to_f32(x))) {
            return Err(FightAreaError::Check(format!("Location has no {axis}")));
        }
    }
    let spawn_res = (|| -> Result<[f64; 3], FightAreaError> {
        let path = ObjectPath::parse(DUMMY_PAWN).map_err(|e| FightAreaError::Check(e.to_string()))?;
        let found = vm.defs.find(&mut vm.space, &path);
        vm.log.extend(vm.defs.take_log());
        let archetype = found
            .map_err(VmError::from)?
            .ok_or_else(|| FightAreaError::Check(format!("no package holds {DUMMY_PAWN}")))?;
        let class = vm.space.heap.get(archetype).map_err(VmError::from)?.class;
        let class_path = vm
            .space
            .classes
            .get_layout(class)
            .map(|l| l.path().as_str().to_string())
            .ok_or_else(|| FightAreaError::Check("dummy class has no layout".into()))?;
        let defaults = vm.defs.class_default(&mut vm.space, &class_path);
        vm.log.extend(vm.defs.take_log());
        let defaults = defaults.map_err(VmError::from)?;
        let mut shared = Vec::new();
        for name in OWN_COMPONENTS {
            let a = match ow_combat::hit::access::get(vm, archetype, name)? {
                Some(Value::Object(r)) => r,
                _ => None,
            };
            let b = match ow_combat::hit::access::get(vm, defaults, name)? {
                Some(Value::Object(r)) => r,
                _ => None,
            };
            shared.push([a, b]);
        }
        let req = SpawnRequest::new(Some(class))
            .with_template(Some(archetype))
            .with_location(loc_val)
            .with_no_collision_fail(true);
        let made = ow_world::actors::spawn(vm, info, &req)?
            .ok_or_else(|| FightAreaError::Check("spawn path refused dummy".into()))?;
        let listed = actors
            .try_borrow()
            .map_err(|_| FightAreaError::Check("actor list is borrowed".into()))?
            .list()
            .contains(&made);
        if !listed {
            return Err(FightAreaError::Check("spawned dummy is not in actor list".into()));
        }
        for (name, theirs) in OWN_COMPONENTS.into_iter().zip(&shared) {
            let Some(Value::Object(Some(own))) = ow_combat::hit::access::get(vm, made, name)? else {
                return Err(FightAreaError::Check(format!("spawned dummy has no {name}")));
            };
            let outer = vm.space.heap.get(own).map_err(VmError::from)?.outer;
            if outer != Some(made) || theirs.contains(&Some(own)) {
                return Err(FightAreaError::Check(format!("spawned dummy's {name} is not its own copy")));
            }
        }
        let v = ow_combat::hit::access::get(vm, made, "Location")?
            .ok_or_else(|| FightAreaError::Check("dummy has no Location".into()))?;
        let mut at = [0.0; 3];
        for (slot, axis) in at.iter_mut().zip(["X", "Y", "Z"]) {
            match ow_combat::hit::access::field(vm, &v, axis) {
                Some(Value::Float(x)) => *slot = f64::from(x),
                _ => return Err(FightAreaError::Check(format!("dummy Location.{axis} unreadable"))),
            }
        }
        let off = distance3(at, spot);
        if off.is_nan() || off > 1.0 {
            return Err(FightAreaError::Check(format!(
                "spawned dummy stands {} uu from target spot",
                fmt_f(off, 1)
            )));
        }
        Ok(at)
    })();
    spawn_res.map_err(after_writes_fa)
}

// ------------------------------------------------------------------------------------------------ equip & pickup worlds

#[derive(Debug, Clone)]
pub struct WeaponLine {
    pub weapon_type: String,
    pub level: i32,
    pub balance: String,
    pub parts: Vec<(String, String)>,
}

pub fn parse_weapon_line(line: &str) -> Result<WeaponLine, VmError> {
    let mut words = line.split_whitespace();
    let weapon_type = words.next().ok_or_else(|| script_err("equip", "no weapon type"))?.to_string();
    let level = words
        .next()
        .ok_or_else(|| script_err("equip", "no level"))?
        .parse::<i32>()
        .map_err(|e| script_err("equip", format!("level: {e}")))?;
    let balance = words.next().ok_or_else(|| script_err("equip", "no balance"))?.to_string();
    let mut parts = Vec::new();
    for w in words {
        let (slot, part) = w.split_once('=').ok_or_else(|| script_err("equip", format!("{w}: not Slot=part")))?;
        let field = format!("{slot}PartDefinition");
        let known = matches!(slot, "Prefix" | "Title")
            || ow_inventory::equip::WEAPON_PART_FIELDS.contains(&field.as_str());
        if !known {
            return Err(script_err("equip", format!("{slot}: not a weapon slot")));
        }
        parts.push((field, part.to_string()));
    }
    Ok(WeaponLine { weapon_type, level, balance, parts })
}

pub fn equip_world(cooked: &Path) -> Result<World, VmError> {
    let defs = DefStore::open(cooked.to_path_buf(), IdentityPolicy::FirstInScanOrder, ParityMode::Off)?;
    let attrs = AttributeSystem::standard()?;
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(attrs), ParityMode::Off);
    ow_vm::natives_core::register(&mut vm)?;
    ow_inventory::equip::card::setup(&mut vm)?;
    let snapshot = BalanceSnapshot::new(
        Playthrough::NORMAL,
        OpLevel::new(0).map_err(|e| script_err("equip-world", e.to_string()))?,
        PlayerCount::SINGLE,
        ExpLevel::new(1),
        GameStage(1),
        AwesomeLevel::new(0),
        LevelCapUpgrades::ALL,
    )
    .map_err(|e| script_err("equip-world", e.to_string()))?;
    let combat = ow_combat::hit::Pack;
    let inventory = ow_inventory::manager::Pack;
    let skills = ow_skills::action_skill::Pack;
    let packs: [&dyn NativePack; 3] = [&combat, &inventory, &skills];
    let mut world = World::new(vm, BalanceState::new(snapshot), &packs).map_err(|e| match e {
        ow_world::world::WorldError::Vm(v) => v,
        other => script_err("equip-world", other.to_string()),
    })?;
    let before = ow_inventory::equip::card::load_mark(&world.vm);
    let init = (|| -> Result<(), VmError> {
        let info = make_from_defaults(&mut world.vm, "Engine.WorldInfo")?;
        world
            .actors()
            .try_borrow_mut()
            .map_err(|_| VmError::ServiceBorrowed("Actors"))?
            .place_world_info(info)?;
        let globals = make_from_defaults(&mut world.vm, "WillowGame.WillowGlobals")?;
        let def = find_object(&mut world.vm, GLOBALS_DEFINITION)?;
        let loaded = world.vm.defs.ensure_loaded(&mut world.vm.space, def);
        world.vm.log.extend(world.vm.defs.take_log());
        loaded.map_err(VmError::from)?;
        ow_inventory::globals::declared_reference(
            &world.vm,
            globals,
            "TheGlobalsDefinition",
            Some(ow_inventory::globals::GEARBOX_GLOBALS_DEFINITION),
            "equip world set-up",
        )?;
        write_prop(&mut world.vm, globals, "TheGlobalsDefinition", Value::Object(Some(def)))?;
        world
            .query()
            .try_borrow_mut()
            .map_err(|_| VmError::ServiceBorrowed("WorldQuery"))?
            .set_globals(globals);
        Ok(())
    })();
    match init {
        Ok(()) => Ok(world),
        Err(e) if ow_inventory::equip::card::load_mark(&world.vm) == before => Err(e),
        Err(e) => Err(ow_world::pools::after_partial_writes(e)),
    }
}

fn own_weapon_components(
    vm: &mut Vm,
    template: ObjRef,
    wrote: &mut bool,
    make: impl FnOnce(&mut Vm) -> Result<ObjRef, VmError>,
) -> Result<ObjRef, VmError> {
    vm.log.push("harness input: weapon components instanced through spawn path (UNVERIFIED)".to_string());
    let mut loaded = false;
    let plan = ow_world::actors::plan_components_tracked(vm, template, &mut loaded);
    *wrote |= loaded;
    let plan = plan?;
    let made = make(vm)?;
    *wrote = true;
    let _ = ow_world::actors::apply_plan(vm, &plan, made)?;
    Ok(made)
}

fn make_weapon_obj(vm: &mut Vm, r: &WeaponLine, wrote: &mut bool) -> Result<ObjRef, VmError> {
    let defaults = vm.defs.class_default(&mut vm.space, WEAPON_CLASS);
    vm.log.extend(vm.defs.take_log());
    let defaults = defaults.map_err(VmError::from)?;
    let weapon = own_weapon_components(vm, defaults, wrote, |vm| make_from_defaults(vm, WEAPON_CLASS))?;
    let weapon_type = find_object(vm, &r.weapon_type)?;
    let balance = find_object(vm, &r.balance)?;
    let mut data = ow_inventory::equip::read_prop(vm, weapon, "DefinitionData")
        .ok_or_else(|| script_err("equip", "weapon has no DefinitionData"))?;
    set_struct_field(vm, &mut data, "WeaponTypeDefinition", Value::Object(Some(weapon_type)))?;
    set_struct_field(vm, &mut data, "BalanceDefinition", Value::Object(Some(balance)))?;
    set_struct_field(vm, &mut data, "GameStage", Value::Int(r.level))?;
    for (field, part) in &r.parts {
        let o = find_object(vm, part)?;
        set_struct_field(vm, &mut data, field, Value::Object(Some(o)))?;
    }
    let first_mfr = ow_inventory::equip::read_prop(vm, balance, "Manufacturers")
        .and_then(|list| list.elements().and_then(|e| e.first().cloned()))
        .and_then(|entry| ow_combat::hit::access::field(vm, &entry, "Manufacturer"));
    if let Some(Value::Object(Some(mfr))) = first_mfr {
        set_struct_field(vm, &mut data, "ManufacturerDefinition", Value::Object(Some(mfr)))?;
        set_struct_field(vm, &mut data, "ManufacturerGradeIndex", Value::Int(r.level))?;
        let path = ow_vm::path_name::path_name(vm, mfr).unwrap_or_default();
        vm.log.push(format!(
            "harness input: DefinitionData.ManufacturerDefinition {path}, ManufacturerGradeIndex {} (UNVERIFIED)",
            r.level
        ));
    }
    write_prop(vm, weapon, "DefinitionData", data)?;
    write_prop(vm, weapon, "ExpLevel", Value::Int(r.level))?;
    Ok(weapon)
}

fn accuracy_pool(vm: &mut Vm, controller: ObjRef) -> Result<(), VmError> {
    let def = find_object(vm, ACCURACY_POOL)?;
    let f = vm.find_function(CREATE_POOL_FN)?;
    let made = vm.call(
        f,
        None,
        vec![
            Value::Object(None),
            Value::Object(Some(controller)),
            Value::Object(Some(def)),
            Value::Bool(true),
        ],
    )?;
    let manager = made
        .outs
        .first()
        .cloned()
        .ok_or_else(|| script_err("equip", "CreatePool returned no manager"))?;
    write_prop(vm, controller, "ResourcePoolManager", manager)?;
    write_prop(vm, controller, "AccuracyPool", made.ret)
}

pub fn prepare_owned_weapon(vm: &mut Vm, line: &str, wrote: &mut bool) -> Result<(ObjRef, ObjRef, ObjRef), VmError> {
    let r = parse_weapon_line(line)?;
    let weapon = make_weapon_obj(vm, &r, wrote)?;
    let pawn = make_from_defaults(vm, PAWN_CLASS)?;
    let controller = make_from_defaults(vm, CONTROLLER_CLASS)?;
    let manager = make_from_defaults(vm, MANAGER_CLASS)?;
    write_prop(vm, pawn, "Controller", Value::Object(Some(controller)))?;
    write_prop(vm, controller, "Pawn", Value::Object(Some(pawn)))?;
    write_prop(vm, pawn, "InvManager", Value::Object(Some(manager)))?;
    write_prop(vm, manager, "Owner", Value::Object(Some(pawn)))?;
    write_prop(vm, weapon, "Instigator", Value::Object(Some(pawn)))?;
    write_prop(vm, weapon, "Owner", Value::Object(Some(pawn)))?;
    accuracy_pool(vm, controller)?;
    Ok((weapon, pawn, controller))
}

pub fn prepare_unowned_weapon(vm: &mut Vm, line: &str, wrote: &mut bool) -> Result<ObjRef, VmError> {
    let r = parse_weapon_line(line)?;
    make_weapon_obj(vm, &r, wrote)
}

fn preload_flash(vm: &mut Vm, o: ObjRef, what: &str) -> Result<(), VmError> {
    let name = ow_vm::path_name::path_name(vm, o).unwrap_or_else(|_| format!("{o:?}"));
    vm.log.push(format!("harness input: preload {what} {name} (UNVERIFIED)"));
    let loaded = vm.defs.ensure_loaded(&mut vm.space, o);
    vm.log.extend(vm.defs.take_log());
    loaded.map_err(VmError::from)
}

pub fn preload_muzzle_flashes(vm: &mut Vm, weapon: ObjRef) -> Result<(), VmError> {
    let data = ow_inventory::equip::read_prop(vm, weapon, "DefinitionData")
        .ok_or_else(|| script_err("equip", "weapon has no DefinitionData"))?;
    let mut collections = Vec::new();
    for field in ["BarrelPartDefinition", "WeaponTypeDefinition"] {
        let Some(Value::Object(Some(holder))) = ow_attr::eval::field(&vm.space, &data, field).ok().cloned() else {
            continue;
        };
        if let Some(Value::Object(Some(c))) = ow_inventory::equip::read_prop(vm, holder, "MuzzleFlashPSTemplates") {
            collections.push(c);
        }
    }
    for c in collections {
        preload_flash(vm, c, "muzzle-flash collection")?;
        let entries = ow_inventory::equip::read_prop(vm, c, "ParticleEffects").unwrap_or(Value::None);
        let mut evaluators = Vec::new();
        for e in entries.elements().unwrap_or(&[]) {
            match ow_attr::eval::field(&vm.space, e, "Expression") {
                Ok(Value::Object(Some(o))) => evaluators.push(*o),
                _ => break,
            }
        }
        for e in evaluators {
            preload_flash(vm, e, "muzzle-flash evaluator")?;
            if let Some(attr_eval_cls) =
                vm.space.classes.by_path(ow_inventory::equip::particle_effect::ATTRIBUTE_EVALUATOR)
                && vm.space.classes.is_child_of(vm.space.heap.get(e)?.class, attr_eval_cls)
                && let Some(expr) = ow_inventory::equip::read_prop(vm, e, "Expression")
            {
                for op in ["AttributeOperand1", "AttributeOperand2"] {
                    let Ok(Value::Object(Some(attr))) = ow_attr::eval::field(&vm.space, &expr, op).cloned() else {
                        continue;
                    };
                    preload_flash(vm, attr, "evaluator attribute")?;
                    for chain in ["ContextResolverChain", "ValueResolverChain"] {
                        let rs: Vec<ObjRef> = ow_inventory::equip::read_prop(vm, attr, chain)
                            .as_ref()
                            .and_then(Value::elements)
                            .unwrap_or(&[])
                            .iter()
                            .filter_map(|v| match v {
                                Value::Object(Some(o)) => Some(*o),
                                _ => None,
                            })
                            .collect();
                        for r in rs {
                            preload_flash(vm, r, "evaluator resolver")?;
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

pub fn preload_gestalt_mesh(vm: &mut Vm, weapon: ObjRef) -> Result<(), VmError> {
    let data = ow_inventory::equip::read_prop(vm, weapon, "DefinitionData")
        .ok_or_else(|| script_err("equip", "weapon has no DefinitionData"))?;
    let Ok(Value::Object(Some(wt))) = ow_attr::eval::field(&vm.space, &data, "WeaponTypeDefinition").cloned() else {
        return Ok(());
    };
    let Some(Value::Object(Some(gestalt))) = ow_inventory::equip::read_prop(vm, wt, "GestaltMesh") else {
        return Ok(());
    };
    if vm.defs.is_unloaded(&vm.space, gestalt) {
        let name = ow_vm::path_name::path_name(vm, gestalt).unwrap_or_else(|_| format!("{gestalt:?}"));
        vm.log.push(format!("harness input: preload GestaltMesh {name} (UNVERIFIED)"));
        let res = vm.defs.ensure_loaded(&mut vm.space, gestalt);
        vm.log.extend(vm.defs.take_log());
        res.map_err(VmError::from)?;
    }
    Ok(())
}

pub fn preload_gestalt_skeletal_mesh(vm: &mut Vm, weapon: ObjRef) -> Result<(), VmError> {
    let data = ow_inventory::equip::read_prop(vm, weapon, "DefinitionData")
        .ok_or_else(|| script_err("equip", "weapon has no DefinitionData"))?;
    let Ok(Value::Object(Some(wt))) = ow_attr::eval::field(&vm.space, &data, "WeaponTypeDefinition").cloned() else {
        return Ok(());
    };
    let Some(Value::Object(Some(gestalt))) = ow_inventory::equip::read_prop(vm, wt, "GestaltMesh") else {
        return Ok(());
    };
    if vm.defs.is_unloaded(&vm.space, gestalt) {
        return Ok(());
    }
    let Some(Value::Object(Some(mesh))) = ow_inventory::equip::read_prop(vm, gestalt, "GestaltSkeletalMesh") else {
        return Ok(());
    };
    if vm.defs.is_unloaded(&vm.space, mesh) {
        let name = ow_vm::path_name::path_name(vm, mesh).unwrap_or_else(|_| format!("{mesh:?}"));
        vm.log.push(format!("harness input: preload GestaltSkeletalMesh {name} (UNVERIFIED)"));
        let res = vm.defs.ensure_loaded(&mut vm.space, mesh);
        vm.log.extend(vm.defs.take_log());
        res.map_err(VmError::from)?;
    }
    Ok(())
}

pub fn preload_material_part_material(vm: &mut Vm, weapon: ObjRef) -> Result<(), VmError> {
    let data = ow_inventory::equip::read_prop(vm, weapon, "DefinitionData")
        .ok_or_else(|| script_err("equip", "weapon has no DefinitionData"))?;
    let Ok(Value::Object(Some(part))) = ow_attr::eval::field(&vm.space, &data, "MaterialPartDefinition").cloned() else {
        return Ok(());
    };
    if vm.defs.is_unloaded(&vm.space, part) {
        return Ok(());
    }
    let Some(Value::Object(Some(material))) = ow_inventory::equip::read_prop(vm, part, "Material") else {
        return Ok(());
    };
    let mut queue = VecDeque::from([material]);
    let mut seen = vec![material];
    let mut visits = 0usize;
    while let Some(cur) = queue.pop_front() {
        if visits >= MATERIAL_WALK_CAP {
            break;
        }
        visits += 1;
        if vm.defs.is_unloaded(&vm.space, cur) {
            let is_startup = matches!(
                vm.defs.handle_source(cur),
                Some((pkg, _)) if pkg.eq_ignore_ascii_case(STARTUP_PACKAGE)
            );
            if !is_startup {
                continue;
            }
            let name = ow_vm::path_name::path_name(vm, cur).unwrap_or_else(|_| format!("{cur:?}"));
            vm.log.push(format!("harness input: preload Startup material {name} (UNVERIFIED)"));
            let res = vm.defs.ensure_loaded(&mut vm.space, cur);
            vm.log.extend(vm.defs.take_log());
            res.map_err(VmError::from)?;
        }
        if let Some(Value::Object(Some(parent))) = ow_inventory::equip::read_prop(vm, cur, "Parent")
            && !seen.contains(&parent)
        {
            seen.push(parent);
            queue.push_back(parent);
        }
        if let Some(list) = ow_inventory::equip::read_prop(vm, cur, "Expressions") {
            for e in list.elements().unwrap_or(&[]) {
                if let Value::Object(Some(o)) = e
                    && !seen.contains(o)
                {
                    seen.push(*o);
                    queue.push_back(*o);
                }
            }
        }
    }
    Ok(())
}

fn class_code_load(vm: &mut Vm, path: &str) -> Result<(), VmError> {
    let ready = vm.space.classes.by_path(path).is_some_and(|c| class_ready(vm, c));
    if ready {
        return Ok(());
    }
    vm.log.push(format!("harness input: set-up load of material class {path} (UNVERIFIED)"));
    let res = vm.find_class(path);
    vm.log.extend(vm.defs.take_log());
    res.map(|_| ())
}

pub fn preload_material_classes(vm: &mut Vm, weapon: ObjRef) -> Result<(), VmError> {
    let mic = ow_inventory::equip::weapon_material::MATERIAL_INSTANCE_CONSTANT;
    class_code_load(vm, mic)?;
    // Load scalar expression class if material chain has expressions.
    let data = ow_inventory::equip::read_prop(vm, weapon, "DefinitionData")
        .ok_or_else(|| script_err("equip", "weapon has no DefinitionData"))?;
    if let Ok(Value::Object(Some(part))) = ow_attr::eval::field(&vm.space, &data, "MaterialPartDefinition").cloned()
        && !vm.defs.is_unloaded(&vm.space, part)
    {
        let mut cursor = match ow_inventory::equip::read_prop(vm, part, "Material") {
            Some(Value::Object(Some(m))) => Some(m),
            _ => None,
        };
        let mut seen = Vec::new();
        while let Some(o) = cursor {
            if seen.contains(&o) || seen.len() >= MATERIAL_WALK_CAP || vm.defs.is_unloaded(&vm.space, o) {
                break;
            }
            seen.push(o);
            if ow_inventory::equip::read_prop(vm, o, "Expressions")
                .and_then(|v| v.elements().map(|e| e.iter().any(|x| matches!(x, Value::Object(Some(_))))))
                .unwrap_or(false)
            {
                class_code_load(vm, SCALAR_EXPRESSION_CLASS)?;
                break;
            }
            cursor = match ow_inventory::equip::read_prop(vm, o, "Parent") {
                Some(Value::Object(Some(p))) => Some(p),
                _ => None,
            };
        }
    }
    let Ok(Value::Object(Some(wt))) = ow_attr::eval::field(&vm.space, &data, "WeaponTypeDefinition").cloned() else {
        return Ok(());
    };
    if vm.defs.is_unloaded(&vm.space, wt) {
        return Ok(());
    }
    let Some(Value::Class(Some(class))) = ow_inventory::equip::read_prop(vm, wt, "MaterialClass") else {
        return Ok(());
    };
    let defined = vm.space.classes.get_layout(class).filter(|l| l.is_defined()).map(|l| l.path().as_str().to_string());
    let in_family = vm.space.classes.by_path(mic).is_some_and(|fam| vm.space.classes.is_child_of(class, fam));
    let Some(path) = defined.filter(|_| in_family) else { return Ok(()) };
    class_code_load(vm, &path)?;
    let resident = vm.space.heap.handles().into_iter().any(|o| {
        vm.space.heap.get(o).is_ok_and(|x| x.class == class && matches!(x.origin, Origin::Default { .. }))
    });
    if !resident {
        vm.log.push(format!("harness input: set-up default object of {path} (UNVERIFIED)"));
        let built = vm.defs.class_default(&mut vm.space, &path);
        vm.log.extend(vm.defs.take_log());
        built.map(|_| ()).map_err(VmError::from)?;
    }
    Ok(())
}

pub fn install_mesh_layer(vm: &mut Vm, _weapon: ObjRef) -> Result<(), VmError> {
    if vm.service::<ow_world::world::skeletal::SkeletalMeshes>().is_none() {
        install_skeleton_source(vm, &psk_roots())?;
    }
    Ok(())
}

pub fn preload_threshold_attributes(vm: &mut Vm, weapon: ObjRef) -> Result<(), VmError> {
    let Some(data) = ow_inventory::equip::read_prop(vm, weapon, "DefinitionData") else { return Ok(()) };
    let Value::Object(Some(wt)) = ow_attr::eval::field(&vm.space, &data, "WeaponTypeDefinition")?.clone() else {
        return Ok(());
    };
    let Some(Value::Array(entries)) = ow_inventory::equip::read_prop(vm, wt, "AnimThresholdValues") else {
        return Ok(());
    };
    let mut dests = Vec::new();
    for entry in entries.iter() {
        if let Value::Object(Some(attr)) = ow_attr::eval::field(&vm.space, entry, "Attribute")?.clone()
            && !dests.contains(&attr)
        {
            dests.push(attr);
        }
    }
    for attr in dests {
        if vm.defs.is_unloaded(&vm.space, attr) {
            let p = object_path(vm, attr);
            vm.log.push(format!("harness input: preload {p} (SetBaseValue destination; UNVERIFIED)"));
            let r = vm.defs.ensure_loaded(&mut vm.space, attr);
            vm.log.extend(vm.defs.take_log());
            if r.is_err() {
                continue;
            }
        }
        let mut resolvers = Vec::new();
        if let Some(Value::Array(rs)) = ow_inventory::equip::read_prop(vm, attr, "ContextResolverChain") {
            resolvers.extend(rs.iter().filter_map(|v| match v {
                Value::Object(Some(r)) => Some(*r),
                _ => None,
            }));
        }
        if let Some(Value::Array(rs)) = ow_inventory::equip::read_prop(vm, attr, "ValueResolverChain") {
            for r in rs.iter() {
                match r {
                    Value::Object(Some(o)) => resolvers.push(*o),
                    _ => break,
                }
            }
        }
        for r in resolvers {
            if vm.defs.is_unloaded(&vm.space, r) {
                let p = object_path(vm, r);
                vm.log.push(format!("harness input: preload {p} (SetBaseValue resolver; UNVERIFIED)"));
                let _ = vm.defs.ensure_loaded(&mut vm.space, r);
                vm.log.extend(vm.defs.take_log());
            }
        }
    }
    Ok(())
}

pub fn run_equip_phase(vm: &mut Vm, name: &str, weapon: ObjRef) -> Option<VmError> {
    let call_fn = |vm: &mut Vm, path: &str, args: Vec<Value>| -> Option<VmError> {
        let f = match vm.find_function(path) {
            Ok(f) => f,
            Err(e) => return Some(e),
        };
        vm.call(f, Some(weapon), args).err()
    };
    match name {
        "init" => call_fn(vm, INITIALIZE_FN, vec![Value::Bool(false)]),
        "bases" => call_fn(vm, ow_inventory::equip::CALCULATE_WEAPON_BASE_VALUES, Vec::new()),
        "equip" => call_fn(vm, EQUIP_FN, Vec::new()),
        "unequip" => call_fn(vm, UNEQUIP_FN, Vec::new()),
        other => Some(script_err("equip", format!("{other}: unknown phase"))),
    }
}

pub fn external_records(vm: &Vm, weapon: ObjRef) -> usize {
    match ow_inventory::equip::read_prop(vm, weapon, "ExternalAttributeModifiers") {
        Some(Value::Array(items)) => items.len(),
        _ => 0,
    }
}

pub fn equip_evident(
    error_lines: usize,
    before: Option<usize>,
    after_equip: Option<usize>,
    after_unequip: Option<usize>,
) -> bool {
    match (before, after_equip, after_unequip) {
        (Some(b), Some(e), Some(u)) => error_lines == 0 && e > b && u == 0,
        _ => false,
    }
}

pub fn pickup_gun_init(vm: &mut Vm, weapon: ObjRef) -> Result<(), VmError> {
    preload_muzzle_flashes(vm, weapon)?;
    preload_gestalt_mesh(vm, weapon)?;
    preload_gestalt_skeletal_mesh(vm, weapon)?;
    preload_material_part_material(vm, weapon)?;
    preload_material_classes(vm, weapon)?;
    install_mesh_layer(vm, weapon)?;
    preload_threshold_attributes(vm, weapon)?;
    if let Some(e) = run_equip_phase(vm, "init", weapon) {
        return Err(e);
    }
    Ok(())
}

#[derive(Debug, Clone, Copy)]
pub struct PickupSetup {
    pub weapon_defaults: ObjRef,
    pub definition_class: ClassId,
}

pub fn pickup_world(cooked: &Path) -> Result<(World, PickupSetup), VmError> {
    let mut world = equip_world(cooked)?;
    let vm = &mut world.vm;
    let defaults = vm.defs.class_default(&mut vm.space, WEAPON_CLASS);
    vm.log.extend(vm.defs.take_log());
    let weapon_defaults = defaults.map_err(VmError::from)?;
    let globals = ow_inventory::globals::world_globals(vm)?;
    ow_inventory::globals::globals_schemas(vm, globals, "pickup world set-up")?;
    let definition = match ow_inventory::equip::read_prop(vm, globals, "TheGlobalsDefinition") {
        Some(Value::Object(Some(d))) => d,
        other => return Err(script_err("pickup", format!("globals definition is {other:?}"))),
    };
    let definition_class = vm.space.heap.get(definition)?.class;
    ow_inventory::anim_tree::add_empty_registry(&mut world.vm)?;
    ow_inventory::attach_mesh::add_empty_scene(&mut world.vm)?;
    // Particle preload & SLICE flags.
    {
        use ow_inventory::attach_mesh::pickup_particles as pp;
        if let Some(Value::Object(Some(tmpl))) = ow_inventory::equip::read_prop(&world.vm, definition, "PartPickup") {
            let loaded = world.vm.defs.ensure_loaded(&mut world.vm.space, tmpl);
            world.vm.log.extend(world.vm.defs.take_log());
            loaded.map_err(VmError::from)?;
        }
        let class = world.vm.find_class(pp::COMPONENT_CLASS)?;
        let defaults = world.vm.defs.class_default(&mut world.vm.space, pp::COMPONENT_CLASS);
        world.vm.log.extend(world.vm.defs.take_log());
        let defaults = defaults.map_err(VmError::from)?;
        pp::add_particle_preload(&mut world.vm, pp::ParticlePreload { class, defaults })?;
        let flags = ow_inventory::attach_mesh::particle_activation::ParticleEngineFlags::SLICE;
        ow_inventory::attach_mesh::particle_activation::add_particle_engine_flags(&mut world.vm, flags)?;
    }
    // GameInfo.
    {
        let info = world
            .actors()
            .try_borrow()
            .map_err(|_| VmError::ServiceBorrowed("Actors"))?
            .world_info()
            .ok_or_else(|| script_err("pickup", "no WorldInfo"))?;
        let vm = &mut world.vm;
        let class = vm.space.heap.get(info)?.class;
        if let Some(gp) = vm.space.prop(class, "Game")
            && matches!(vm.space.read(info, PropAddr::scalar(gp))?, Value::Object(None))
        {
            let game = make_from_defaults(vm, GAME_INFO_CLASS)?;
            write_prop(vm, game, "Role", Value::Byte(ow_world::actors::ROLE_AUTHORITY))?;
            write_prop(vm, game, "WorldInfo", Value::Object(Some(info)))?;
            write_prop(vm, info, "Game", Value::Object(Some(game)))?;
            vm.log.push(GAME_INFO_INPUT.to_string());
        }
    }
    // Preload ammo definitions.
    {
        let class = world.vm.space.heap.get(definition)?.class;
        for (field, _, _) in ow_inventory::pickup_take::AMMO {
            let Some(p) = world.vm.space.prop(class, field) else { continue };
            let Value::Object(Some(ammo)) = world.vm.space.read(definition, PropAddr::scalar(p))?.clone() else {
                continue;
            };
            if world.vm.defs.is_unloaded(&world.vm.space, ammo) {
                let path = world.vm.defs.handle_path(ammo).unwrap_or_else(|| format!("{ammo:?}"));
                world.vm.log.push(format!("harness input: set-up preload: {path} (ammo def; UNVERIFIED)"));
                let r = world.vm.defs.ensure_loaded(&mut world.vm.space, ammo);
                world.vm.log.extend(world.vm.defs.take_log());
                r.map_err(VmError::from)?;
            }
        }
    }
    ow_inventory::pickup_take::enable_at_rest_body_pose(&mut world.vm)?;
    world.vm.log.push(AT_REST_INPUT.to_string());
    ow_inventory::link6::enable_audio_stand_in(&mut world.vm)?;
    // Preload HUDDefinition.
    {
        let class = world.vm.space.heap.get(definition)?.class;
        if let Some(p) = world.vm.space.prop(class, "HUDDefinition")
            && let Value::Object(Some(hud)) = world.vm.space.read(definition, PropAddr::scalar(p))?.clone()
            && world.vm.defs.is_unloaded(&world.vm.space, hud)
        {
            let path = world.vm.defs.handle_path(hud).unwrap_or_else(|| format!("{hud:?}"));
            world.vm.log.push(format!("harness input: set-up preload: {path} (HUDDefinition; UNVERIFIED)"));
            let r = world.vm.defs.ensure_loaded(&mut world.vm.space, hud);
            world.vm.log.extend(world.vm.defs.take_log());
            r.map_err(VmError::from)?;
        }
    }
    ow_inventory::hud_harness::enable_hud_targeting_harness(&mut world.vm)?;
    // Mapless collision & line-check stand-ins.
    ow_world::placement::install_collision(&mut world.vm, Rc::new(ow_world::placement::NoLevel))?;
    world.vm.log.push(
        "harness input: pickup world collision service is NoLevel (UNVERIFIED stand-in)".to_string(),
    );
    ow_world::world::set_physics::enable_no_level_base_search(&mut world.vm)?;
    world.vm.log.push(ow_world::world::set_physics::BASE_STAND_IN_INPUT.to_string());
    ow_inventory::pickup_targeting::enable_no_level_line_check(&mut world.vm)?;
    world.vm.log.push(ow_inventory::pickup_targeting::NO_LEVEL_LINE_INPUT.to_string());
    Ok((world, PickupSetup { weapon_defaults, definition_class }))
}

#[derive(Debug, Clone, Copy)]
pub struct PickupFixture {
    pub weapon: ObjRef,
    pub pawn: ObjRef,
    pub controller: ObjRef,
    pub pickup: ObjRef,
    pub decoy: Option<(ObjRef, ObjRef)>,
}

fn bound_native(vm: &mut Vm, path: &str) -> Result<(), VmError> {
    let f = vm.find_function(path)?;
    let key = vm
        .function(f)
        .and_then(|d| d.native_key.clone())
        .ok_or_else(|| script_err("pickup", format!("{path} is not declared native")))?;
    if !vm.is_bound(f) {
        return Err(VmError::UnboundNative(key));
    }
    Ok(())
}

fn pickup_preflight(vm: &mut Vm, setup: &PickupSetup) -> Result<ClassId, VmError> {
    let weapon = vm.find_class(WEAPON_CLASS)?;
    for field in ["Owner", "Instigator"] {
        if vm.space.prop(weapon, field).is_none() {
            return Err(script_err("pickup", format!("{WEAPON_CLASS} declares no {field}")));
        }
    }
    let class = match read_prop(vm, setup.weapon_defaults, "DroppedPickupClass")? {
        Value::Class(Some(c)) => c,
        other => return Err(script_err("pickup", format!("DroppedPickupClass is {other:?}"))),
    };
    let init = vm
        .find_method(class, "InitializeFromInventory", None)?
        .ok_or_else(|| script_err("pickup", "pickup class has no InitializeFromInventory"))?;
    let kinds: Vec<PropKind> = vm
        .function(init)
        .map(|d| d.params.iter().map(|p| p.kind.clone()).collect())
        .unwrap_or_default();
    if !matches!(kinds.as_slice(), [PropKind::Object { .. }, PropKind::Object { .. }, PropKind::Bool]) {
        return Err(script_err("pickup", format!("unexpected InitializeFromInventory params: {kinds:?}")));
    }
    let state = vm.space.names.intern("Pickup");
    if !vm.class_declares_state(class, state)? {
        return Err(script_err("pickup", "pickup class declares no Pickup state"));
    }
    use ow_inventory::globals as g;
    let globals = g::world_globals(vm)?;
    let willow = vm.find_class("WillowGame.WillowGlobals")?;
    if !vm.space.classes.is_child_of(vm.space.heap.get(globals)?.class, willow) {
        return Err(script_err("pickup", "world globals is not WillowGlobals"));
    }
    g::globals_schemas(vm, globals, "pickup globals")?;
    g::rarity_schema(vm, setup.definition_class, "pickup globals")?;
    let def = g::globals_definition(vm, globals, "pickup globals")?;
    if vm.space.heap.get(def)?.class != setup.definition_class {
        return Err(script_err("pickup", "globals definition class mismatch"));
    }
    g::pickup_list(vm, globals, "pickup globals")?;
    g::rarity_bands(vm, def, "pickup globals")?;
    for path in [
        g::GET_WILLOW_GLOBALS,
        g::ADD_PICKUP,
        g::GET_GLOBALS_DEFINITION,
        g::GET_DROP_LIFE_SPAN_TYPE,
        GET_INVENTORY_DEFINITION,
    ] {
        bound_native(vm, path)?;
    }
    Ok(class)
}

fn call_method(vm: &mut Vm, o: ObjRef, name: &str, given: &[Value]) -> Result<Value, VmError> {
    let (class, state) = {
        let h = vm.space.heap.get(o)?;
        (h.class, h.state)
    };
    let f = vm
        .find_method(class, name, state)?
        .ok_or_else(|| script_err("pickup", format!("{} has no {name}", ow_attr::eval::class_path(&vm.space, o))))?;
    let params = vm.function(f).map(|d| d.params.clone()).unwrap_or_default();
    let mut args = Vec::with_capacity(params.len());
    for (i, p) in params.iter().enumerate() {
        let v = match given.get(i) {
            Some(v) => v.clone(),
            None => vm.space.classes.default_value(&p.kind).map_err(|e| script_err("pickup", e.to_string()))?,
        };
        args.push(v);
    }
    Ok(vm.call(f, Some(o), args)?.ret)
}

fn place_vector(vm: &Vm, pawn: ObjRef, at: [f32; 3]) -> Result<Value, VmError> {
    let mut v = read_prop(vm, pawn, "Location")?;
    for (axis, x) in ["X", "Y", "Z"].into_iter().zip(at) {
        if !ow_combat::hit::access::set_field(vm, &mut v, axis, Value::Float(x)) {
            return Err(script_err("pickup", format!("Location has no {axis}")));
        }
    }
    Ok(v)
}

fn drop_weapon_at(vm: &mut Vm, class: ClassId, weapon: ObjRef, spawner: ObjRef, at: [f32; 3]) -> Result<ObjRef, VmError> {
    write_prop(vm, weapon, "Owner", Value::Object(None))?;
    write_prop(vm, weapon, "Instigator", Value::Object(None))?;
    let location = place_vector(vm, spawner, at)?;
    let req = SpawnRequest::new(Some(class)).with_no_collision_fail(true).with_location(location);
    let pickup = ow_world::actors::spawn(vm, spawner, &req)?
        .ok_or_else(|| script_err("pickup", "pickup class did not spawn"))?;
    ow_inventory::hud_harness::register_pickup(vm, pickup)?;
    call_method(
        vm,
        pickup,
        "InitializeFromInventory",
        &[Value::Object(Some(weapon)), Value::Object(None), Value::Bool(true)],
    )?;
    let st = vm.space.names.intern("Pickup");
    call_method(vm, pickup, "GotoState", &[Value::Name(st)])?;
    if vm.space.heap.get(pickup)?.state != Some(st) {
        return Err(script_err("pickup", "pickup did not enter Pickup state"));
    }
    Ok(pickup)
}

pub fn make_pickup_fixture(vm: &mut Vm, setup: &PickupSetup, line: &str, decoy: bool) -> Result<PickupFixture, VmError> {
    let pickup_class = pickup_preflight(vm, setup)?;
    let mut wrote = false;
    let built = (|| -> Result<PickupFixture, VmError> {
        let (weapon, pawn, controller) = prepare_owned_weapon(vm, line, &mut wrote)?;
        pickup_gun_init(vm, weapon)?;
        let origin = place_vector(vm, pawn, [0.0, 0.0, 0.0])?;
        write_prop(vm, pawn, "Location", origin)?;
        wrote = true;
        let pickup = drop_weapon_at(vm, pickup_class, weapon, pawn, AIMED_AT)?;
        // Copy level WorldInfo onto controller and pawn (matching headless pickup harness).
        let pickup_cls = vm.space.heap.get(pickup)?.class;
        if vm.space.prop(pickup_cls, "WorldInfo").is_some()
            && let Some(info) = object_val(&read_prop(vm, pickup, "WorldInfo")?)
        {
            for a in [controller, pawn] {
                if object_val(&read_prop(vm, a, "WorldInfo")?).is_none() {
                    write_prop(vm, a, "WorldInfo", Value::Object(Some(info)))?;
                }
            }
            vm.log.push(WORLD_INFO_INPUT.to_string());
        }
        if ow_inventory::hud_harness::harness_on(vm) {
            ow_inventory::hud_harness::harness_hud(vm, controller)?;
        }
        let decoy_pair = if decoy {
            let dw = prepare_unowned_weapon(vm, line, &mut wrote)?;
            pickup_gun_init(vm, dw)?;
            Some((dw, drop_weapon_at(vm, pickup_class, dw, pawn, DECOY_AT)?))
        } else {
            None
        };
        Ok(PickupFixture { weapon, pawn, controller, pickup, decoy: decoy_pair })
    })();
    built.map_err(|e| if wrote { ow_world::pools::after_partial_writes(e) } else { e })
}

pub fn pickup_taken(vm: &Vm, p: &PickupFixture) -> bool {
    let held = || -> Result<bool, VmError> {
        let Some(mgr) = object_val(&read_prop(vm, p.pawn, "InvManager")?) else { return Ok(false) };
        let mut cursor = object_val(&read_prop(vm, mgr, "InventoryChain")?);
        for _ in 0..256 {
            let Some(item) = cursor else { return Ok(false) };
            if item == p.weapon {
                return Ok(true);
            }
            cursor = object_val(&read_prop(vm, item, "Inventory")?);
        }
        Ok(false)
    };
    let consumed = || ow_world::actors::is_destroyed(&vm.space, p.pickup);
    let decoy_left = || -> Result<bool, VmError> {
        let Some((gun, pickup)) = p.decoy else { return Ok(true) };
        let enabled = matches!(read_prop(vm, pickup, "bPickupable")?, Value::Bool(true));
        Ok(!ow_world::actors::is_destroyed(&vm.space, pickup)?
            && object_val(&read_prop(vm, pickup, "Inventory")?) == Some(gun)
            && enabled)
    };
    matches!((held(), consumed(), decoy_left()), (Ok(true), Ok(true), Ok(true)))
}

// ------------------------------------------------------------------------------------------------ phaselock world

pub type CastActors = (Option<ObjRef>, Option<ObjRef>, Option<ObjRef>);

pub fn phaselock_world(cooked: &Path, harness: &mut Vec<String>) -> Result<World, VmError> {
    let defs = DefStore::open(cooked.to_path_buf(), IdentityPolicy::FirstInScanOrder, ParityMode::Off)
        .map_err(VmError::Def)?;
    let attrs = AttributeSystem::standard().map_err(VmError::Attr)?;
    let vm = Vm::new(ObjectSpace::new(), defs, Rc::new(attrs), ParityMode::Off);
    let snapshot = BalanceSnapshot::new(
        Playthrough::NORMAL,
        OpLevel::NONE,
        PlayerCount::SINGLE,
        ExpLevel::new(8),
        GameStage(8),
        AwesomeLevel::new(0),
        LevelCapUpgrades::NONE,
    )
    .map_err(|e| script_err("phaselock", e.to_string()))?;
    let packs: [&dyn NativePack; 3] = [
        &ow_vm::natives_core::Pack,
        &ow_skills::tree::Pack,
        &ow_skills::action_skill::Pack,
    ];
    let mut world = World::new(vm, BalanceState::new(snapshot), &packs)
        .map_err(|e| script_err("phaselock", format!("{e:?}")))?;
    use ow_combat::pawn_interface as pi;
    for path in [
        TARGET_MIND_FALLBACK,
        TARGET_FLAG_PROVIDER,
        TARGET_RULE_ENGINE_OWNER,
        pi::AI_INTERFACE,
        pi::PLAYER_MASTER_INTERFACE,
        pi::PAWN,
        pi::WILLOW_AI_PAWN,
        pi::WILLOW_VEHICLE,
        pi::WILLOW_WEAPON_PAWN,
        pi::WILLOW_PLAYER_CONTROLLER,
    ] {
        let (line, outcome) = preload_class(&mut world.vm, path);
        harness.push(line);
        outcome?;
    }
    for path in PHASELOCK_SETUP_OBJECTS {
        let (line, outcome) = preload_object(&mut world.vm, path);
        harness.push(line);
        outcome?;
    }
    ow_combat::holds::register(&mut world.vm)?;
    ow_combat::hit::register_pawn_natives(&mut world.vm)?;
    let info = make_from_defaults(&mut world.vm, "Engine.WorldInfo")?;
    world
        .actors()
        .try_borrow_mut()
        .map_err(|_| VmError::ServiceBorrowed("Actors"))?
        .place_world_info(info)?;
    ow_world::placement::install_collision(&mut world.vm, Rc::new(ow_world::placement::NoLevel))?;
    ow_world::world::set_physics::enable_no_level_base_search(&mut world.vm)?;
    harness.push(ow_world::world::set_physics::BASE_STAND_IN_INPUT.to_string());
    ow_inventory::pickup_targeting::enable_no_level_line_check(&mut world.vm)?;
    harness.push(ow_inventory::pickup_targeting::NO_LEVEL_LINE_INPUT.to_string());
    ow_inventory::attach_mesh::add_empty_scene(&mut world.vm)?;
    harness.push(TARGET_SCENE_INPUT.to_string());
    Ok(world)
}

pub fn phaselock_actors(vm: &mut Vm, classes: &[&str; 3]) -> Result<CastActors, VmError> {
    let spawner = ow_world::actors::actors_of(vm)?
        .try_borrow()
        .map_err(|_| VmError::ServiceBorrowed("Actors"))?
        .world_info()
        .ok_or_else(|| script_err("phaselock", "no WorldInfo"))?;
    let mut committed = 0usize;
    let mut spawn_one = |class: &str| -> Result<Option<ObjRef>, VmError> {
        let made = vm
            .find_class(class)
            .and_then(|c| ow_world::actors::spawn(vm, spawner, &SpawnRequest::new(Some(c))))
            .and_then(|m| m.ok_or_else(|| script_err("phaselock", format!("spawn refused {class}"))));
        match made {
            Ok(a) => {
                committed += 1;
                Ok(Some(a))
            }
            Err(VmError::NotYet(n)) if committed > 0 => Err(n.after_partial_writes().into()),
            Err(e) => Err(e),
        }
    };
    let pawn = spawn_one(classes[0])?;
    let controller = spawn_one(classes[1])?;
    let target = spawn_one(classes[2])?;
    if let Some(t) = target {
        attach_target_mind(vm, spawner, t).map_err(|e| match e {
            VmError::NotYet(n) => n.after_partial_writes().into(),
            other => other,
        })?;
    }
    Ok((pawn, controller, target))
}

fn attach_target_mind(vm: &mut Vm, spawner: ObjRef, target: ObjRef) -> Result<(), VmError> {
    let class = vm.space.heap.get(target)?.class;
    if vm.space.prop(class, "Controller").is_none() {
        return Ok(());
    }
    for existing in ["Controller", "MyWillowMind"] {
        if let Some(p) = vm.space.prop(class, existing)
            && let Value::Object(Some(_)) = vm.space.read(target, PropAddr::scalar(p))?
        {
            return Ok(());
        }
    }
    let named = match vm.space.prop(class, "ControllerClass").map(|p| vm.space.read(target, PropAddr::scalar(p))) {
        Some(Ok(Value::Class(Some(c)))) => Some(*c),
        _ => None,
    };
    let base = vm.space.classes.by_path("Engine.Controller");
    let chosen = named.filter(|c| base.is_some_and(|b| vm.space.classes.is_child_of(*c, b)));
    let mind_class = match chosen {
        Some(c) => c,
        None => match vm.space.classes.by_path(TARGET_MIND_FALLBACK) {
            Some(c) if class_ready(vm, c) => c,
            _ => return Err(script_err("phaselock", format!("{TARGET_MIND_FALLBACK} not resolved at set-up"))),
        },
    };
    vm.log.push(format!(
        "harness input: the target's mind {TARGET_MIND_FALLBACK} (UNVERIFIED stand-in for population AI controller)"
    ));
    let plan = [
        (class, "Controller", true, mind_class, true),
        (class, "MyWillowMind", false, mind_class, true),
        (mind_class, "Pawn", true, class, false),
        (mind_class, "MyWillowPawn", false, class, false),
    ];
    let mut slots = Vec::with_capacity(plan.len());
    for (holder, field, required, val_cls, on_target) in plan {
        let Some(p) = vm.space.prop(holder, field) else {
            if required {
                return Err(script_err("phaselock", format!("{field} not declared")));
            }
            continue;
        };
        let fits = matches!(
            vm.space.classes.decl(p).map(|d| &d.kind),
            Some(PropKind::Object { class: want }) if vm.space.classes.is_child_of(val_cls, *want)
        );
        if !fits {
            return Err(script_err("phaselock", format!("{field} cannot hold target/mind class")));
        }
        slots.push((on_target, p));
    }
    let mind = ow_world::actors::spawn(vm, spawner, &SpawnRequest::new(Some(mind_class)))?
        .ok_or_else(|| script_err("phaselock", "spawn refused target mind"))?;
    for (on_target, p) in slots {
        let (o, v) = if on_target { (target, mind) } else { (mind, target) };
        vm.space.write(o, PropAddr::scalar(p), Value::Object(Some(v)))?;
    }
    Ok(())
}

pub fn phaselock_evident(vm: &Vm, skill: ObjRef, target: Option<ObjRef>) -> bool {
    let Some(target) = target else { return false };
    let Ok(class) = vm.space.heap.get(skill).map(|o| o.class) else { return false };
    let (Some(lifted), Some(state)) = (vm.space.prop(class, "LiftedPawn"), vm.space.prop(class, "CurrentState")) else {
        return false;
    };
    if !matches!(vm.space.read(skill, PropAddr::scalar(lifted)), Ok(Value::Object(Some(o))) if *o == target) {
        return false;
    }
    let Some(PropKind::Byte { enum_: Some(e) }) = vm.space.classes.decl(state).map(|d| d.kind.clone()) else {
        return false;
    };
    let Some(want) = vm
        .space
        .names
        .find(PHASELOCK_LIFTED_STATE)
        .and_then(|n| vm.space.classes.enum_layout(e)?.index_of(n))
    else {
        return false;
    };
    matches!(vm.space.read(skill, PropAddr::scalar(state)), Ok(Value::Byte(b)) if usize::from(*b) == want)
}

// ------------------------------------------------------------------------------------------------ fire mission world

#[derive(Debug)]
pub struct FireFailure {
    pub message: String,
    pub not_yet: bool,
}

impl From<String> for FireFailure {
    fn from(message: String) -> Self {
        Self { message, not_yet: false }
    }
}

impl From<BehaviorError> for FireFailure {
    fn from(e: BehaviorError) -> Self {
        Self {
            not_yet: e.not_yet().is_some(),
            message: e.to_string(),
        }
    }
}

pub fn fire_load_set(source_file: &Path) -> Option<LoadSet> {
    let source = Package::load(source_file).ok()?;
    let source = PackageName::parse(&source.name).ok()?;
    let startup = PackageName::parse(MISSION_PACKAGE).ok()?;
    let mut packages = vec![startup];
    if !packages.contains(&source) {
        packages.push(source);
    }
    for name in ow_object::reflect::CODE_PACKAGES {
        let name = PackageName::parse(name).ok()?;
        if !packages.contains(&name) {
            packages.push(name);
        }
    }
    Some(LoadSet::new(packages))
}

pub fn open_fire_slice(cooked: &Path, policy: IdentityPolicy) -> Result<(World, FireMissionSlice), FireFailure> {
    let source = ow_core::install::resolve_or_join(cooked, FIRE_SOURCE).map_err(|e| e.to_string())?;
    let package = Package::load(&source).map_err(|e| e.to_string())?;
    let name = PackageName::parse(&package.name).map_err(|e| e.to_string())?;
    let defs = DefStore::open(cooked.to_path_buf(), policy, ParityMode::Off).map_err(BehaviorError::from)?;
    let cooked_root = defs.packages().root().to_path_buf();
    let attrs = AttributeSystem::standard().map_err(|e| e.to_string())?;
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(attrs), ParityMode::Off)
        .with_stub_policy(StubPolicy::refuse_all());
    ow_vm::natives_core::register(&mut vm).map_err(|e| e.to_string())?;
    BehaviorPack.register(&mut vm).map_err(BehaviorError::from)?;
    ow_ai::awareness::actions::register_activate_event(&mut vm).map_err(|e| e.to_string())?;
    let roots = ow_core::install::localization_roots(&cooked_root).map_err(|e| format!("localization: {e}"))?;
    let backend = ow_world::world::localize::Localization::ready(roots, "INT", false).map_err(BehaviorError::from)?;
    vm.add_service(backend).map_err(|e| e.to_string())?;
    let mut world = bridge::world(vm)?;
    let fire = FireMissionSlice::new(&mut world, FIRE_MISSION, &name, DUMMY_PROVIDER)?;
    // Unlock achievement & globals preload.
    ow_inventory::globals::achievement::register(&mut world.vm).map_err(BehaviorError::Vm)?;
    let globals = world
        .query()
        .try_borrow()
        .map_err(|_| BehaviorError::Vm(VmError::ServiceBorrowed("WorldQuery")))?
        .globals();
    if let Some(globals) = globals {
        preload_globals_def_into(&mut world.vm, globals, "Fire driver set-up").map_err(BehaviorError::Vm)?;
        world.vm.log.push(format!(
            "harness input: preload {GLOBALS_DEFINITION} into TheGlobalsDefinition (Fire set-up; UNVERIFIED)"
        ));
    }
    ow_combat::links34_tail::preload_dialog_globals(&mut world.vm).map_err(BehaviorError::Vm)?;
    for path in fire.script().preload_balance_definitions(&mut world.vm)? {
        world.vm.log.push(format!(
            "harness input: preload region balance definition {path} (UNVERIFIED)"
        ));
    }
    Ok((world, fire))
}

pub fn run_fire_step(
    vm: &mut Vm,
    slice: &FireMissionSlice,
    completed: &DetSet<String>,
    step: &str,
) -> Result<bool, FireFailure> {
    if step == "accept" {
        Ok(slice.accept(vm, completed)?)
    } else if step == "use" {
        Ok(slice.use_marcus(vm, completed)?.interface_opened)
    } else if step == "range" {
        Ok(slice.enter_range(vm)?)
    } else if step == "spawn" {
        Ok(slice.spawn_dummy(vm)?)
    } else if step == "hit:fire" {
        Ok(slice.hit_dummy(vm, true)?)
    } else if step == "turnin" {
        Ok(slice.turn_in(vm)?)
    } else if step == "confirmreward" {
        Ok(slice.confirm_reward(vm)?)
    } else if step == "close" {
        Ok(slice.close_screen(vm)?)
    } else if let Some(n) = step.strip_prefix("stage:") {
        let stage = n.parse::<i32>().map_err(|e| format!("invalid stage {n}: {e}"))?;
        slice.set_region_game_stage(stage);
        Ok(true)
    } else if let Some(rest) = step.strip_prefix("player:") {
        let (lvl, xp) = rest.split_once(':').ok_or_else(|| format!("invalid player step {step}"))?;
        let lvl = lvl.parse::<i32>().map_err(|e| format!("invalid level {lvl}: {e}"))?;
        let xp = xp.parse::<i64>().map_err(|e| format!("invalid xp {xp}: {e}"))?;
        slice.set_player_experience(vm, lvl, xp)?;
        Ok(true)
    } else if let Some(secs) = step.strip_prefix("tick:") {
        let dt = secs.parse::<f64>().map_err(|e| format!("invalid tick {secs}: {e}"))?;
        slice.tick(vm, dt)?;
        Ok(true)
    } else {
        Err(FireFailure::from(format!("unknown fire step {step}")))
    }
}
