//! Owner: lane U3-SANCTUARY-VM-BRINGUP. Off-mode Maya (`GD_Siren.Character.CharClass_Siren`) streaming preload and
//! class selection for `ow-host` map bring-up (`build_installed`), mirroring `ow-cli`'s Link-1 `apply_class_inputs`
//! using native package readers (`ow_assets::skeletal_lods`, `ow_assets::aim_profiles`) with zero external `.psk`
//! dependency. AI-assisted (Antigravity / Gemini 4 Neon). **Every rule here is UNVERIFIED in the running game.**
//!
//! `ParityMode::Reference` is a strict no-op.

use ow_core::{ObjectPath, ParityMode};
use ow_object::heap::Origin;
use ow_object::ids::{ClassId, ObjRef, PropAddr};
use ow_object::value::Value;
use ow_vm::api::Vm;
use ow_vm::error::VmError;
use ow_world::world::aim_profiles::{AimProfiles, ProfileSource, SourceProfile, SourceProfiles};
use ow_world::world::anim_node_init::SPECIAL_MOVE_INTERFACE;
use ow_world::world::render_hooks::GEAR_LIKENESS;
use ow_world::world::skeletal::{BoneBind, MeshBounds, ReferenceSkeleton, SkeletalMeshes, SkeletonBone, SkeletonSource};

/// Maya's `PlayerClassDefinition` object path.
pub const MAYA_CLASS_PATH: &str = "GD_Siren.Character.CharClass_Siren";
/// Maya's skeletal body mesh object path.
pub const MAYA_MESH_PATH: &str = "Char_Siren.Mesh.Skel_SirenBody";
/// Maya's mesh component class whose interface table is resolved for `GearLikeness`.
const MAYA_MESH_CLASS: &str = "WillowGame.WillowSkeletalMeshComponent";
/// Shared player animation tree template.
const PLAYER_TREE_PATH: &str = "GD_PlayerShared.Character.AnimTree_Player";
/// Export property offset for skeletal mesh and aim-offset profile readers.
const EXPORT_PROPERTY_OFFSET: usize = 4;
/// Cap on objects visited during the body-composition preload walk.
const BODY_WALK_CAP: usize = 64;
/// Cap on nodes visited during the shared player AnimTree preload walk (`UNVERIFIED` host guard).
const PLAYER_TREE_WALK_CAP: usize = 512;

/// Package-native `SkeletonSource` backed directly by `ow_assets::skeletal_lods` (no `.psk` files required; UNVERIFIED).
struct PackageSkeletonSource;

impl SkeletonSource for PackageSkeletonSource {
    fn skeleton(&self, _package: &str, _path: &str, _leaf: &str) -> Result<Option<ReferenceSkeleton>, String> {
        Ok(None)
    }

    fn skeleton_in(&self, package: &ow_package::package::Package, index: i32) -> Result<Option<ReferenceSkeleton>, String> {
        let typer = ow_package::schema::SchemaTyper::new_empty();
        let read = ow_assets::skeletal_lods::read_lod_models(package, index, EXPORT_PROPERTY_OFFSET, &typer)
            .map_err(|e| e.to_string())?;
        Ok(Some(ReferenceSkeleton {
            bones: read
                .skeleton
                .iter()
                .map(|b| SkeletonBone {
                    name: b.name.clone(),
                    parent: b.parent,
                    bind: Some(BoneBind { rotation: b.rotation, translation: b.position }),
                })
                .collect(),
        }))
    }

    fn lod_count_in(&self, package: &ow_package::package::Package, index: i32) -> Result<Option<usize>, String> {
        let typer = ow_package::schema::SchemaTyper::new_empty();
        ow_assets::skeletal_lods::read_lod_models(package, index, EXPORT_PROPERTY_OFFSET, &typer)
            .map(|l| Some(l.prefix.lod_count))
            .map_err(|e| e.to_string())
    }

    fn lod_trailing_in(&self, package: &ow_package::package::Package, index: i32) -> Result<Option<Vec<usize>>, String> {
        let typer = ow_package::schema::SchemaTyper::new_empty();
        ow_assets::skeletal_lods::read_lod_models(package, index, EXPORT_PROPERTY_OFFSET, &typer)
            .map(|l| Some(l.models.iter().map(|m| m.trailing).collect()))
            .map_err(|e| e.to_string())
    }

    fn mesh_bounds_in(&self, package: &ow_package::package::Package, index: i32) -> Result<Option<MeshBounds>, String> {
        let typer = ow_package::schema::SchemaTyper::new_empty();
        let read = ow_assets::skeletal_lods::read_lod_models(package, index, EXPORT_PROPERTY_OFFSET, &typer)
            .map_err(|e| e.to_string())?;
        let p = &read.prefix;
        Ok(Some(MeshBounds { origin: p.bounds_origin, extent: p.bounds_extent, bones: p.bones }))
    }
}

/// Package-native `ProfileSource` backed by `ow_assets::aim_profiles` (UNVERIFIED).
struct PackageAimProfiles;

impl ProfileSource for PackageAimProfiles {
    fn profiles_in(
        &self,
        package: &ow_package::package::Package,
        index: i32,
        property_offset: usize,
    ) -> Result<SourceProfiles, String> {
        let read = ow_assets::aim_profiles::read_export(package, index, property_offset).map_err(|e| e.to_string())?;
        let profiles = read.profiles.map(|p| {
            p.into_iter()
                .map(|x| SourceProfile {
                    name: x.profile_name,
                    bones: x.components.into_iter().map(|c| c.bone_name).collect(),
                })
                .collect()
        });
        Ok((profiles, read.tags_end))
    }
}

fn script_err(message: impl Into<String>) -> VmError {
    VmError::Script { function: "ow-host Maya preload".into(), message: message.into() }
}

fn file_package(vm: &Vm, o: ObjRef) -> Option<ow_package::PackageId> {
    match vm.space.heap.get(o).map(|x| x.origin) {
        Ok(Origin::Export { package, .. } | Origin::Resource { package, .. }) => Some(package),
        _ => None,
    }
}

fn present(vm: &Vm, o: ObjRef) -> Result<bool, VmError> {
    let x = vm.space.heap.get(o)?;
    let slotless = vm.space.classes.get_layout(x.class).is_some_and(|l| x.slots.len() < l.slot_count() as usize);
    Ok(!(vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || slotless))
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

fn objects_in(v: &Value, out: &mut Vec<ObjRef>) {
    match v {
        Value::Object(Some(o)) => out.push(*o),
        Value::Struct(s) => s.fields.iter().for_each(|f| objects_in(f, out)),
        Value::Array(a) => a.iter().for_each(|e| objects_in(e, out)),
        _ => {}
    }
}

fn ensure_loaded(vm: &mut Vm, o: ObjRef) -> Result<(), VmError> {
    if !vm.defs.is_unloaded(&vm.space, o) {
        return Ok(());
    }
    let res = vm.defs.ensure_loaded(&mut vm.space, o);
    vm.log.extend(vm.defs.take_log());
    res.map_err(VmError::from)
}

fn load_same_package_refs(vm: &mut Vm, archetype: ObjRef) -> Result<(), VmError> {
    let Some(home) = file_package(vm, archetype) else {
        return Ok(());
    };
    let mut refs = Vec::new();
    for v in &vm.space.heap.get(archetype)?.slots {
        if let Value::Object(Some(r)) = v
            && !refs.contains(r)
        {
            refs.push(*r);
        }
    }
    for r in refs {
        if file_package(vm, r) == Some(home) && vm.defs.is_unloaded(&vm.space, r) {
            ensure_loaded(vm, r)?;
        }
    }
    Ok(())
}

fn visit_in_home(
    vm: &mut Vm,
    home: ow_package::PackageId,
    visited: &mut Vec<ObjRef>,
    o: ObjRef,
) -> Result<bool, VmError> {
    if visited.contains(&o) {
        return Ok(!vm.defs.is_unloaded(&vm.space, o));
    }
    if visited.len() >= BODY_WALK_CAP {
        return Ok(false);
    }
    visited.push(o);
    if file_package(vm, o) != Some(home) {
        let copy = vm.defs.load_export_of_file(&mut vm.space, o, home);
        vm.log.extend(vm.defs.take_log());
        return match copy {
            Ok(ow_defs::store::FileCopy::Loaded) => Ok(true),
            Ok(ow_defs::store::FileCopy::NotInFile) => Ok(false),
            Err(e) => Err(VmError::from(e)),
        };
    }
    if vm.defs.is_unloaded(&vm.space, o) {
        ensure_loaded(vm, o)?;
    }
    Ok(true)
}

fn preload_body_composition(vm: &mut Vm, archetype: ObjRef) -> Result<(), VmError> {
    let Some(home) = file_package(vm, archetype) else {
        return Ok(());
    };
    let Some(body) = object_slot(vm, archetype, "BodyClass")? else {
        return Ok(());
    };
    let mut visited = Vec::new();
    if visit_in_home(vm, home, &mut visited, body)?
        && let Some(p) = vm.space.prop(vm.space.heap.get(body)?.class, "BodyComposition")
    {
        let comp = vm.space.read(body, PropAddr::scalar(p))?.clone();
        if let Some(items) = struct_field(vm, &comp, "Attachments").and_then(|v| v.elements().map(|e| e.to_vec())) {
            let mut templates = Vec::new();
            for item in &items {
                if let Some(Value::Object(Some(t))) = struct_field(vm, item, "Data")
                    .and_then(|d| struct_field(vm, &d, "ComponentData"))
                    .and_then(|c| struct_field(vm, &c, "Component"))
                    && !templates.contains(&t)
                {
                    templates.push(t);
                }
            }
            for t in templates {
                if visit_in_home(vm, home, &mut visited, t)? {
                    let t_class = vm.space.heap.get(t)?.class;
                    vm.resolve_interface_tables(t_class);
                    if let Some(mesh) = object_slot(vm, t, "SkeletalMesh")? {
                        let _ = visit_in_home(vm, home, &mut visited, mesh)?;
                    }
                }
            }
        }
    }
    // Weapon holds along WeaponActionParentClass chain.
    let mut bodies = vec![body];
    let mut i = 0;
    while let Some(&b) = bodies.get(i) {
        i += 1;
        if !visit_in_home(vm, home, &mut visited, b)? {
            continue;
        }
        let mut holds = objects_of(vm, b, "WeaponHoldDefs")?;
        if let Some(d) = object_slot(vm, b, "DefaultWeaponHoldDef")?
            && !holds.contains(&d)
        {
            holds.push(d);
        }
        for h in holds {
            let mut cur = Some(h);
            let mut seen_h = Vec::new();
            while let Some(x) = cur {
                if seen_h.contains(&x) {
                    break;
                }
                seen_h.push(x);
                if !visit_in_home(vm, home, &mut visited, x)? {
                    break;
                }
                cur = object_slot(vm, x, "ParentDefinition")?;
            }
        }
        if let Some(parent) = object_slot(vm, b, "WeaponActionParentClass")?
            && !bodies.contains(&parent)
        {
            bodies.push(parent);
        }
    }
    Ok(())
}

fn preload_anim_sets(vm: &mut Vm, archetype: ObjRef) -> Result<(), VmError> {
    let mut sets = Vec::new();
    if let Some(mesh) = object_slot(vm, archetype, "Mesh")?
        && present(vm, mesh)?
    {
        sets.extend(objects_of(vm, mesh, "AnimSets")?);
    }
    if let Some(body) = object_slot(vm, archetype, "BodyClass")? {
        let mut cur = Some(body);
        let mut seen = Vec::new();
        while let Some(b) = cur {
            if seen.contains(&b) || !present(vm, b)? {
                break;
            }
            seen.push(b);
            let mut holds = objects_of(vm, b, "WeaponHoldDefs")?;
            if let Some(d) = object_slot(vm, b, "DefaultWeaponHoldDef")?
                && !holds.contains(&d)
            {
                holds.push(d);
            }
            for hold in holds {
                let mut h = Some(hold);
                let mut chain = Vec::new();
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
            cur = object_slot(vm, b, "WeaponActionParentClass")?;
        }
    }
    for s in sets {
        ensure_loaded(vm, s)?;
        if !present(vm, s)? {
            continue;
        }
        for seq in objects_of(vm, s, "Sequences")? {
            ensure_loaded(vm, seq)?;
        }
    }
    Ok(())
}

fn preload_body_class_defs(vm: &mut Vm, archetype: ObjRef) -> Result<(), VmError> {
    let Some(body) = object_slot(vm, archetype, "BodyClass")? else {
        return Ok(());
    };
    ensure_loaded(vm, body)?;
    if !present(vm, body)? {
        return Ok(());
    }
    let mut seen = Vec::new();
    let mut visit = |vm: &mut Vm, o: ObjRef| -> Result<bool, VmError> {
        if seen.contains(&o) {
            return present(vm, o);
        }
        seen.push(o);
        ensure_loaded(vm, o)?;
        if !present(vm, o)? {
            return Ok(false);
        }
        if let Some(def) = object_slot(vm, o, "BehaviorProviderDefinition")?
            && !seen.contains(&def)
        {
            seen.push(def);
            ensure_loaded(vm, def)?;
            if present(vm, def)?
                && let Some(p) = vm.space.prop(vm.space.heap.get(def)?.class, "BehaviorSequences")
            {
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
                        ensure_loaded(vm, c)?;
                        if present(vm, c)?
                            && let Some(obj) = object_slot(vm, c, "LinkedObjective")?
                            && !seen.contains(&obj)
                        {
                            seen.push(obj);
                            ensure_loaded(vm, obj)?;
                        }
                    }
                }
            }
        }
        Ok(true)
    };
    let regions = objects_of(vm, body, "HitRegionList")?;
    if let Some(d) = object_slot(vm, body, "DefaultHitRegion")?
        && regions.contains(&d)
    {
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

fn preload_player_tree(vm: &mut Vm) -> Result<(), VmError> {
    let path = ObjectPath::parse(PLAYER_TREE_PATH).map_err(|e| script_err(e.to_string()))?;
    let found = vm.defs.find(&mut vm.space, &path);
    vm.log.extend(vm.defs.take_log());
    let Some(tree) = found.map_err(VmError::Def)? else {
        return Ok(());
    };
    let mut seen = vec![tree];
    let mut next = 0;
    while next < seen.len() {
        let o = seen[next];
        next += 1;
        ensure_loaded(vm, o)?;
        let class = vm.space.heap.get(o)?.class;
        for name in ["Children", "SkelControlLists", "NextControl"] {
            let Some(p) = vm.space.prop(class, name) else { continue };
            let mut found = Vec::new();
            objects_in(vm.space.read(o, PropAddr::scalar(p))?, &mut found);
            for r in found {
                if seen.len() >= PLAYER_TREE_WALK_CAP {
                    break;
                }
                if !seen.contains(&r) {
                    seen.push(r);
                }
            }
        }
    }
    Ok(())
}

fn preload_mesh_and_sockets(vm: &mut Vm, path: &str) -> Result<(), VmError> {
    let parsed = ObjectPath::parse(path).map_err(|e| script_err(e.to_string()))?;
    let found = vm.defs.find(&mut vm.space, &parsed);
    vm.log.extend(vm.defs.take_log());
    let Some(mesh) = found.map_err(VmError::Def)? else {
        return Ok(());
    };
    let class = vm.space.heap.get(mesh)?.class;
    let Some(p) = vm.space.prop(class, "Sockets") else {
        return Ok(());
    };
    let items = vm.space.read(mesh, PropAddr::scalar(p))?.elements().unwrap_or(&[]).to_vec();
    for item in items {
        if let Value::Object(Some(s)) = item {
            ensure_loaded(vm, s)?;
        }
    }
    Ok(())
}

fn resolve_interfaces(vm: &mut Vm, controller_class: ClassId, pawn_class: Option<ClassId>) -> Result<(), VmError> {
    let _ = vm.find_class_if_present(SPECIAL_MOVE_INTERFACE)?;
    vm.resolve_interface_tables(controller_class);
    if let Some(pc) = pawn_class {
        vm.resolve_interface_tables(pc);
    }
    let _ = vm.find_class_if_present(GEAR_LIKENESS)?;
    for name in [
        MAYA_MESH_CLASS,
        "GearboxFramework.GearboxSkeletalMeshComponent",
        "Engine.SkeletalMeshComponent",
        "Engine.StaticMeshComponent",
    ] {
        if let Some(mc) = vm.find_class_if_present(name)? {
            vm.resolve_interface_tables(mc);
        }
    }
    Ok(())
}

fn populate_object_class_slot(vm: &mut Vm, o: ObjRef) -> Result<(), VmError> {
    let cls = vm.space.heap.get(o)?.class;
    if let Some(p) = vm.space.prop(cls, "Class")
        && vm
            .space
            .classes
            .decl(p)
            .is_some_and(|d| d.array_dim == 1 && matches!(d.kind, ow_object::layout::PropKind::Class { .. }))
        && matches!(vm.space.read(o, PropAddr::scalar(p))?, Value::Class(None))
    {
        vm.space.write(o, PropAddr::scalar(p), Value::Class(Some(cls)))?;
    }
    Ok(())
}

fn preload_actor_components(vm: &mut Vm) -> Result<(), VmError> {
    let actors_list = vm
        .service::<ow_world::actors::Actors>()
        .and_then(|a| a.try_borrow().ok().map(|b| b.list().to_vec()))
        .unwrap_or_default();
    let primitive_cls = vm.space.classes.by_path("Engine.PrimitiveComponent");
    let mut seen = ow_core::DetSet::new();
    let mut comps = Vec::new();
    let is_primitive = |vm: &Vm, c: ObjRef| {
        primitive_cls.is_none_or(|p| {
            vm.space.heap.get(c).is_ok_and(|o| vm.space.classes.is_child_of(o.class, p))
        })
    };
    for actor in actors_list {
        if let Some(c) = object_slot(vm, actor, "CollisionComponent")?
            && seen.insert(c)
            && is_primitive(vm, c)
        {
            comps.push(c);
        }
        for c in objects_of(vm, actor, "Components")? {
            if seen.insert(c) && is_primitive(vm, c) {
                comps.push(c);
            }
        }
        if let Some(pv) = object_slot(vm, actor, "PhysicsVolume")?
            && seen.insert(pv)
        {
            comps.push(pv);
        }
    }
    if let Some(wi) = vm
        .service::<ow_world::actors::Actors>()
        .and_then(|a| a.try_borrow().ok()?.world_info())
        && let Some(pv) = object_slot(vm, wi, "DefaultPhysicsVolume")?
        && seen.insert(pv)
    {
        comps.push(pv);
    }
    for c in comps {
        ensure_loaded(vm, c)?;
    }
    Ok(())
}

/// Preloads Maya (`CharClass_Siren` + `Pawn_Siren` + streaming assets) and invokes `ServerPlayerSelectClass` on
/// `controller` in `ParityMode::Off`, spawning and possessing Maya with live Health, Shield, XP/Level, and SkillTree.
/// No-op in `ParityMode::Reference`.
pub(crate) fn select_maya_for_play(
    vm: &mut Vm,
    controller: ObjRef,
    notes: &mut Vec<String>,
) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    let class = vm.space.heap.get(controller)?.class;
    if let Some(p) = vm.space.prop(class, "PlayerClass")
        && matches!(vm.space.read(controller, PropAddr::scalar(p))?, Value::Object(Some(_)))
    {
        return Ok(());
    }
    if vm.find_method(class, "ServerPlayerSelectClass", vm.space.heap.get(controller)?.state)?.is_none() {
        return Ok(());
    }

    let note = |vm: &mut Vm, notes: &mut Vec<String>, line: String| {
        notes.push(line.clone());
        vm.log.push(line);
    };
    note(
        vm,
        notes,
        format!(
            "harness input: preload {MAYA_CLASS_PATH} and Maya streaming assets (ow_assets::skeletal_lods + \
             aim_profiles), then ServerPlayerSelectClass({MAYA_CLASS_PATH}) (UNVERIFIED)"
        ),
    );

    if vm.service::<SkeletalMeshes>().is_none() {
        SkeletalMeshes::install(vm, Box::new(PackageSkeletonSource))?;
    }
    if vm.service::<AimProfiles>().is_none() {
        AimProfiles::install(vm, Box::new(PackageAimProfiles))?;
    }

    let class_path = ObjectPath::parse(MAYA_CLASS_PATH).map_err(|e| script_err(e.to_string()))?;
    let found = vm.defs.find(&mut vm.space, &class_path);
    vm.log.extend(vm.defs.take_log());
    let def = found.map_err(VmError::Def)?;
    let mut pawn_class = None;
    if let Some(definition) = def {
        let dclass = vm.space.heap.get(definition)?.class;
        if let Some(p) = vm.space.prop(dclass, "PawnArchetypePath")
            && let Value::Str(text) = vm.space.read(definition, PropAddr::scalar(p))?.clone()
            && let Ok(arch_path) = ObjectPath::parse(&text)
        {
            let loaded = vm.defs.find(&mut vm.space, &arch_path);
            vm.log.extend(vm.defs.take_log());
            if let Some(archetype) = loaded.map_err(VmError::Def)? {
                pawn_class = Some(vm.space.heap.get(archetype)?.class);
                populate_object_class_slot(vm, archetype)?;
                load_same_package_refs(vm, archetype)?;
                preload_body_composition(vm, archetype)?;
                preload_anim_sets(vm, archetype)?;
                preload_body_class_defs(vm, archetype)?;
            }
        }
    }
    if let Some(actors) = vm.service::<ow_world::actors::Actors>()
        && let Some(wi) = actors.try_borrow().ok().and_then(|a| a.world_info())
        && let Some(game) = object_slot(vm, wi, "Game")?
    {
        populate_object_class_slot(vm, game)?;
    }
    resolve_interfaces(vm, class, pawn_class)?;
    preload_player_tree(vm)?;
    preload_mesh_and_sockets(vm, MAYA_MESH_PATH)?;
    preload_actor_components(vm)?;

    let (own, state) = {
        let c = vm.space.heap.get(controller)?;
        (c.class, c.state)
    };
    if let Some(f) = vm.find_method(own, "ServerPlayerSelectClass", state)? {
        vm.call(f, Some(controller), vec![Value::Str(MAYA_CLASS_PATH.into())])?;
    }
    Ok(())
}
