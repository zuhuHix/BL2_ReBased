//! Owner: lane H-PAWNS (part 1). Third-person skinned pawns in the host: a pawn archetype's mesh, AnimSets and
//! AnimTree read through the definition store, the mesh and clips from UModel's ActorX exports under `local/` (as
//! H6 stage 1), posed by H7's AnimTree idle, skinned by H6-SKIN's GPU path, and drawn as world objects: lit by the
//! scene's `Lighting` and depth-tested inside the scene pass (`crate::render::SceneRenderer::encode_with`).
//!
//! AI-assisted (Claude Code). Decision: `docs/decisions/2026-11/2026-11-16-77-*`.
//!
//! **What is read** (all from the archetype, class defaults applied by the store): the pawn's `Mesh` component; from
//! it `SkeletalMesh`, `AnimSets`, `AnimTreeTemplate`, and its `Translation`, `Rotation`, `Scale` and `Scale3D`, which
//! place the mesh relative to the pawn ([`PawnDef`]).
//!
//! **Placement and dynamic sync.** The caller gives the pawn's location and yaw (`--pawn`), or the loaded world gives
//! placed pawns' `Location` and `Rotation` after each tick (lane H-WORLD, [`PawnLayer::place_world`]; dynamic spawn,
//! despawn, role/pose/visibility updates and deterministic `world_path` ordering go through [`PawnLayer::sync_world`]
//! and [`PawnLayer::sync_snapshots`]; the look is read from the placed actor's archetype, [`load_archetype`]: that the
//! placed actor does not override its archetype's mesh component is UNVERIFIED). The mesh's world transform is the
//! component's, then the actor's (`crate::frame::component_to_world`, H3's composition, the one confirmed against the
//! running engine for static components). Applying it to a pawn's skeletal component is UNVERIFIED.
//!
//! **Pose and visibility.** Alive pawns drive the tree with `physics = 1` and `injured = 0` (as H7's report drives
//! Maya's body tree); downed pawns ([`PawnPoseState::Downed`]) set `injured = 1` for `WillowAnimNodeBlendInjured`
//! (**UNVERIFIED**); dead pawns ([`PawnPoseState::Dead`]) freeze their last evaluated pose and are hidden or kept
//! frozen according to [`DeadVisibility`] (**UNVERIFIED**). Every `NotYet` node is passed to its first child and
//! counted ([`PawnCensus`]). The clock is H6-SKIN's: step-sized chunks of the host's frame-time clock
//! (`super::arms::whole_steps`), shared by all pawns.
//!
//! **Look.** A flat colour per pawn (a host choice; H8 owns materials), the scene's sun and sky by the scene
//! shader's rule, no light map (UE3 lights dynamic actors with light environments, not read). Depth-tested and
//! depth-writing with the scene's opaque batches, before its blended ones.

use std::path::PathBuf;
use std::time::Duration;

use ow_assets::skeletal::{
    Bone, BoneTransform, Influence, SkeletalMesh, SkinSection, SkinVertex, read_psk_file,
};
use ow_core::units::Rotator;
use ow_core::{DetMap, ObjectPath, OrderedMap};
use ow_defs::DefStore;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::value::Value;

use super::arms::whole_steps;
use super::gpu::{SkinnedMesh, bind_normals};
use super::pose::{Pose, Skeleton};
use super::skin::skin_matrices;
use super::tree::eval::DriverState;
use super::tree::report::{library, locate};
use super::tree::{
    ClipLibrary, Driver, EvalError, Inputs, Kind, Node, TreeDef, Unsupported, load_tree,
};
use crate::frame::{Affine, Mat4, Placement, ToEngine};
use crate::render::Lighting;

/// A pawn this host knows how to draw: its archetype and the flat colour it is drawn in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PawnKind {
    pub name: &'static str,
    pub archetype: &'static str,
    /// Linear RGB (a host choice).
    pub color: [f32; 3],
}

/// The kind of a pawn the loaded world placed (lane H-WORLD): its look is its archetype's, its colour a host choice.
pub const WORLD_KIND: PawnKind = PawnKind { name: "world", archetype: "", color: [0.46, 0.44, 0.38] };

/// Flat colour for a dynamically spawned enemy pawn (linear RGB, host choice, UNVERIFIED).
pub const ENEMY_KIND: PawnKind = PawnKind { name: "enemy", archetype: "", color: [0.62, 0.34, 0.24] };

/// Flat colour for a downed pawn (linear RGB, host choice, UNVERIFIED).
pub const DOWNED_KIND: PawnKind = PawnKind { name: "downed", archetype: "", color: [0.78, 0.30, 0.24] };

/// Flat colour for a loot-drop / pickup marker (linear RGB, host choice, UNVERIFIED).
pub const LOOT_MARKER_KIND: PawnKind = PawnKind { name: "loot_marker", archetype: "", color: [0.92, 0.76, 0.22] };

/// High-level role of a world pawn or pickup marker tracked by [`PawnLayer`].
///
/// Classification from class/archetype names is a labelled host heuristic (**UNVERIFIED** in the running game).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub enum PawnRole {
    /// Generic or player third-person pawn.
    #[default]
    Pawn,
    /// Hostile AI pawn (for example `WillowAIPawn` or enemy archetypes).
    Enemy,
    /// Downed / Fight For Your Life pawn.
    Downed,
    /// Loot-drop or world pickup marker (for example `WillowPickup`).
    LootMarker,
}

impl PawnRole {
    /// Classifies a world actor from its class and optional archetype path (host heuristic, **UNVERIFIED**).
    pub fn classify(class: &str, archetype: Option<&str>) -> PawnRole {
        let lower_class = class.to_ascii_lowercase();
        let lower_arch = archetype.unwrap_or("").to_ascii_lowercase();
        if lower_class.contains("pickup")
            || lower_class.contains("loot")
            || lower_arch.contains("pickup")
            || lower_arch.contains("loot")
        {
            PawnRole::LootMarker
        } else if lower_class.contains("aipawn")
            || lower_class.contains("enemy")
            || lower_arch.contains("aipawn")
            || lower_arch.contains("primalbeast")
        {
            PawnRole::Enemy
        } else {
            PawnRole::Pawn
        }
    }
}

/// Pose and visibility state of a tracked pawn (**UNVERIFIED** host mapping for third-person AnimTree inputs).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PawnPoseState {
    /// Alive and active: AnimTree ticks normally (`physics = 1`, `injured = 0`), drawn.
    #[default]
    Alive,
    /// Downed / Fight For Your Life: AnimTree ticks with `injured = 1` (`WillowAnimNodeBlendInjured`), drawn.
    Downed,
    /// Dead: AnimTree playback freezes on the last evaluated pose (or bind pose if never ticked). Visibility is
    /// controlled by [`Pawn::visible`] / [`DeadVisibility`].
    Dead,
}

/// Whether a pawn transitioning to [`PawnPoseState::Dead`] is hidden or kept visible in its frozen last pose.
/// Host choice (**UNVERIFIED**; ragdoll physics and corpse decay timers are not ported).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DeadVisibility {
    /// Hide dead pawns (skipped during skinning and drawing).
    #[default]
    Hide,
    /// Keep dead pawns visible in their frozen last pose.
    KeepFrozen,
}

/// One per-frame world actor snapshot fed into [`PawnLayer::sync_snapshots`].
///
/// Wraps [`crate::world::PawnActor`] with optional host-side role, pose state, and visibility override without
/// changing `crate::world::PawnActor`.
#[derive(Debug, Clone, PartialEq)]
pub struct WorldPawnSnapshot {
    pub actor: crate::world::PawnActor,
    pub role: PawnRole,
    pub pose_state: PawnPoseState,
    /// Explicit visibility override (`None` derives visibility from `pose_state` and the layer's [`DeadVisibility`]).
    pub visible: Option<bool>,
}

impl WorldPawnSnapshot {
    /// Builds a snapshot from a world [`crate::world::PawnActor`] with heuristic [`PawnRole`] and [`PawnPoseState::Alive`].
    pub fn from_actor(actor: crate::world::PawnActor) -> Self {
        let role = PawnRole::classify(&actor.class, actor.archetype.as_deref());
        WorldPawnSnapshot {
            actor,
            role,
            pose_state: PawnPoseState::Alive,
            visible: None,
        }
    }

    pub fn with_role(mut self, role: PawnRole) -> Self {
        self.role = role;
        self
    }

    pub fn with_pose_state(mut self, pose_state: PawnPoseState) -> Self {
        self.pose_state = pose_state;
        self
    }

    pub fn with_visible(mut self, visible: bool) -> Self {
        self.visible = Some(visible);
        self
    }
}

impl From<crate::world::PawnActor> for WorldPawnSnapshot {
    fn from(actor: crate::world::PawnActor) -> Self {
        WorldPawnSnapshot::from_actor(actor)
    }
}

/// Summary of one [`PawnLayer::sync_world`] / [`PawnLayer::sync_snapshots`] pass, all path lists in sorted order.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncReport {
    /// Paths of newly spawned world pawns added in this frame.
    pub spawned: Vec<String>,
    /// Paths of existing world pawns updated in this frame.
    pub updated: Vec<String>,
    /// Paths of world pawns removed because they were absent from the snapshot.
    pub despawned: Vec<String>,
    /// Paths skipped or kept at last placement because their snapshot location was not finite.
    pub invalid_placement: Vec<String>,
    /// Paths whose spawn callback returned an error: `(path, error)`.
    pub spawn_failed: Vec<(String, String)>,
    /// Duplicate snapshot entries ignored (first-wins per path).
    pub duplicates_ignored: usize,
}

/// The pawns `--pawn` names: the stock adult bullymong (the archetype the Phaselock work read: its balance names it)
/// and Maya's third-person body.
pub const KINDS: [PawnKind; 2] = [
    PawnKind {
        name: "bullymong",
        archetype: "GD_PrimalBeastAdult.Character.Pawn_PrimalBeastAdult",
        color: [0.50, 0.38, 0.26],
    },
    PawnKind {
        name: "maya",
        archetype: "GD_Siren_Streaming.Pawn_Siren",
        color: [0.42, 0.40, 0.46],
    },
];

/// The kind called `name`.
pub fn kind(name: &str) -> Option<PawnKind> {
    KINDS
        .iter()
        .copied()
        .find(|k| k.name.eq_ignore_ascii_case(name))
}

/// What a pawn archetype names for its look (module notes).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct PawnDef {
    pub archetype: String,
    pub component: String,
    pub mesh: String,
    pub anim_sets: Vec<String>,
    pub tree: String,
    /// The component's placement relative to the pawn.
    pub component_placement: Placement,
}

fn bad(what: &str, why: impl std::fmt::Display) -> String {
    format!("{what}: {why}")
}

/// Property `name` of `o`, or `None` where the class declares none.
fn read(space: &ObjectSpace, o: ObjRef, name: &str) -> Option<Value> {
    let class = space.heap.get(o).ok()?.class;
    let p = space.prop(class, name)?;
    space.read(o, PropAddr::scalar(p)).ok().cloned()
}

fn field<'v>(space: &ObjectSpace, v: &'v Value, name: &str) -> Option<&'v Value> {
    let s = v.as_struct()?;
    let layout = space.classes.struct_layout(s.ty)?;
    let (entry, _) = layout.field(space.names.find(name)?)?;
    s.fields.get(usize::try_from(entry).ok()?)
}

/// The object path of a loaded or referenced object (its export's path in its file).
fn path_of(defs: &DefStore, space: &ObjectSpace, o: ObjRef) -> Option<String> {
    match space.heap.get(o).ok()?.origin {
        Origin::Export { package, index } | Origin::Resource { package, index } => {
            defs.packages().get(package).path_of(index).ok()
        }
        _ => None,
    }
}

fn object(
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    o: ObjRef,
    name: &str,
) -> Result<ObjRef, String> {
    match read(space, o, name) {
        Some(Value::Object(Some(r))) => {
            defs.ensure_loaded(space, r).map_err(|e| bad(name, e))?;
            Ok(r)
        }
        Some(Value::Object(None)) => Err(format!("{name} is None")),
        other => Err(format!(
            "{name} is {:?}, not an object",
            other.map(|v| v.kind_name())
        )),
    }
}

fn vector(
    space: &ObjectSpace,
    o: ObjRef,
    name: &str,
    default: [f32; 3],
) -> Result<[f32; 3], String> {
    let Some(v) = read(space, o, name) else {
        return Ok(default);
    };
    let mut out = [0.0f32; 3];
    for (slot, axis) in out.iter_mut().zip(["X", "Y", "Z"]) {
        *slot = match field(space, &v, axis) {
            Some(Value::Float(f)) if f.is_finite() => *f,
            _ => return Err(format!("{name}.{axis} is not a finite float")),
        };
    }
    Ok(out)
}

/// Reads `archetype`'s look through `defs` (module notes).
pub fn read_pawn(
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    archetype: &str,
) -> Result<PawnDef, String> {
    let path =
        ObjectPath::parse(archetype).map_err(|_| format!("{archetype} is not an object path"))?;
    let pawn = defs
        .find(space, &path)
        .map_err(|e| bad(archetype, e))?
        .ok_or_else(|| format!("no package holds {archetype}"))?;
    let component = object(defs, space, pawn, "Mesh")?;
    let mesh = object(defs, space, component, "SkeletalMesh")?;
    let tree = object(defs, space, component, "AnimTreeTemplate")?;
    let mut anim_sets = Vec::new();
    if let Some(Value::Array(items)) = read(space, component, "AnimSets") {
        for item in items.iter() {
            if let Value::Object(Some(r)) = item {
                anim_sets.push(path_of(defs, space, *r).ok_or("an AnimSet has no export path")?);
            }
        }
    }
    let rotation = match read(space, component, "Rotation") {
        Some(v) => {
            let axis = |n: &str| match field(space, &v, n) {
                Some(Value::Int(i)) => Ok(*i),
                _ => Err(format!("Rotation.{n} is not an int")),
            };
            Rotator::new(axis("Pitch")?, axis("Yaw")?, axis("Roll")?)
        }
        None => Rotator::default(),
    };
    let scale = match read(space, component, "Scale") {
        Some(Value::Float(f)) if f.is_finite() => f,
        None => 1.0,
        _ => return Err("Scale is not a finite float".into()),
    };
    let component_placement = Placement::new(
        vector(space, component, "Translation", [0.0; 3])?,
        rotation,
        scale,
        vector(space, component, "Scale3D", [1.0; 3])?,
    );
    let name = |o| path_of(defs, space, o).unwrap_or_default();
    Ok(PawnDef {
        archetype: archetype.to_string(),
        component: name(component),
        mesh: name(mesh),
        anim_sets,
        tree: name(tree),
        component_placement,
    })
}

/// The tree's classes: evaluated nodes and `NotYet` ones (passed to their first child), by class.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PawnCensus {
    pub nodes: usize,
    pub evaluated: usize,
    pub not_yet: DetMap<String, usize>,
}

pub fn census(tree: &TreeDef) -> PawnCensus {
    let mut c = PawnCensus {
        nodes: tree.nodes.len(),
        ..PawnCensus::default()
    };
    for n in tree.nodes.values() {
        if matches!(n.kind, Kind::NotYet { .. }) {
            *c.not_yet.entry(n.class.clone()).or_insert(0) += 1;
        } else {
            c.evaluated += 1;
        }
    }
    c
}

/// One pawn, loaded: its look, its tree and clips, its role/pose/visibility state, and its driver state.
pub struct Pawn {
    pub kind: PawnKind,
    pub def: PawnDef,
    pub mesh: SkeletalMesh,
    pub skeleton: Skeleton,
    pub tree: TreeDef,
    pub clips: ClipLibrary,
    pub normals: Vec<[f32; 3]>,
    pub census: PawnCensus,
    /// Where the caller put it: location (uu) and rotation.
    pub actor: Placement,
    /// The world actor it stands for (its object path), when the loaded world placed it (lane H-WORLD).
    pub world_path: Option<String>,
    /// High-level role of this pawn or marker (host classification, UNVERIFIED).
    pub role: PawnRole,
    /// Current alive / downed / dead pose state (host mapping, UNVERIFIED).
    pub pose_state: PawnPoseState,
    /// Whether this pawn is skinned and drawn.
    pub visible: bool,
    state: Option<DriverState>,
    last_pose: Option<Pose>,
    /// `NotYet` nodes passed through, summed over the evaluations so far.
    pub passed_through: u64,
}

/// The driver's inputs for a pawn (module notes).
pub fn inputs() -> Inputs {
    let mut inputs = Inputs::default();
    inputs.select.insert("physics".into(), 1);
    inputs
}

/// The mesh's short name: the last part of its path (`Char_PrimalBeast.Mesh.Skel_PrimalBeast` -> `Skel_PrimalBeast`).
fn short(path: &str) -> &str {
    path.rsplit('.').next().unwrap_or(path)
}

/// Loads pawn `kind` at `actor` from the exports under `roots` and the store.
pub fn load(
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    kind: PawnKind,
    roots: &[PathBuf],
    actor: Placement,
) -> Result<Pawn, String> {
    let def = read_pawn(defs, space, kind.archetype)?;
    load_def(defs, space, kind, def, roots, actor)
}

/// Loads the pawn the loaded world placed at `path` with archetype `archetype`, at `actor` (lane H-WORLD).
pub fn load_archetype(
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    path: &str,
    archetype: &str,
    roots: &[PathBuf],
    actor: Placement,
) -> Result<Pawn, String> {
    let def = read_pawn(defs, space, archetype)?;
    let mut pawn = load_def(defs, space, WORLD_KIND, def, roots, actor)?;
    pawn.world_path = Some(path.to_string());
    Ok(pawn)
}

/// [`load`] from a look already read.
fn load_def(
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    kind: PawnKind,
    def: PawnDef,
    roots: &[PathBuf],
    actor: Placement,
) -> Result<Pawn, String> {
    let mesh_file = locate(roots, &format!("SkeletalMesh3/{}.psk", short(&def.mesh)))
        .map_err(|e| e.to_string())?;
    let mesh = read_psk_file(&mesh_file).map_err(|e| bad(&def.mesh, e))?;
    let skeleton = Skeleton::new(&mesh).map_err(|e| bad(&def.mesh, e))?;
    let tree = load_tree(defs, space, &def.tree).map_err(|e| bad(&def.tree, e))?;
    let sets: Vec<&str> = def.anim_sets.iter().map(String::as_str).collect();
    let clips = library(defs, space, &mesh, &sets, roots).map_err(|e| e.to_string())?;
    let normals = bind_normals(&mesh);
    Pawn::from_parts(kind, def, mesh, skeleton, tree, clips, normals, actor, None)
}

/// Builds a synthetic single-bone diamond marker [`Pawn`] for a loot drop or world pickup at `actor` (host stand-in,
/// **UNVERIFIED**; requires no UModel exports).
pub fn loot_marker_pawn(path: &str, actor: Placement) -> Result<Pawn, String> {
    let bones = vec![Bone::new(
        "Root",
        None,
        BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0; 3]),
    )];
    let v = |p: [f32; 3], i: usize| SkinVertex::new(p, [0.0, 0.0], i, vec![Influence::new(0, 1.0)]);
    // 18 uu radius, 36 uu tall diamond marker centred above z = 0.
    let vertices = vec![
        v([0.0, 0.0, 36.0], 0),
        v([18.0, 0.0, 18.0], 1),
        v([0.0, 18.0, 18.0], 2),
        v([-18.0, 0.0, 18.0], 3),
        v([0.0, -18.0, 18.0], 4),
        v([0.0, 0.0, 0.0], 5),
    ];
    let indices = vec![
        0, 2, 1, 0, 3, 2, 0, 4, 3, 0, 1, 4, // upper pyramid
        5, 1, 2, 5, 2, 3, 5, 3, 4, 5, 4, 1, // lower pyramid
    ];
    let mesh = SkeletalMesh::new(
        bones,
        vertices,
        indices,
        vec![SkinSection::new(0, 0, 8)],
        vec!["LootMarkerMat".into()],
    );
    let skeleton = Skeleton::new(&mesh).map_err(|e| e.to_string())?;
    let mut nodes = OrderedMap::new();
    nodes.insert(1, Node::new("LootMarker.Root", "Engine.AnimTree", Kind::Root, Vec::new()));
    let tree = TreeDef::new("LootMarker.Tree", 1, nodes);
    let normals = bind_normals(&mesh);
    let def = PawnDef {
        archetype: "Host.LootMarker".into(),
        component: "Host.LootMarkerMesh".into(),
        mesh: "Host.LootMarkerMesh".into(),
        anim_sets: Vec::new(),
        tree: tree.path.clone(),
        component_placement: Placement::new([0.0; 3], Rotator::default(), 1.0, [1.0; 3]),
    };
    let mut pawn = Pawn::from_parts(
        LOOT_MARKER_KIND,
        def,
        mesh,
        skeleton,
        tree,
        ClipLibrary::new(),
        normals,
        actor,
        Some(path.to_string()),
    )?;
    pawn.role = PawnRole::LootMarker;
    Ok(pawn)
}

impl Pawn {
    /// Builds a [`Pawn`] directly from in-memory parts (used by [`load`], [`loot_marker_pawn`], and synthetic tests).
    /// Evaluates the tree once at load so a broken setup fails immediately.
    #[allow(clippy::too_many_arguments)]
    pub fn from_parts(
        kind: PawnKind,
        def: PawnDef,
        mesh: SkeletalMesh,
        skeleton: Skeleton,
        tree: TreeDef,
        clips: ClipLibrary,
        normals: Vec<[f32; 3]>,
        actor: Placement,
        world_path: Option<String>,
    ) -> Result<Pawn, String> {
        if normals.len() != mesh.vertices.len() {
            return Err("not one bind normal per vertex".into());
        }
        let census = census(&tree);
        let mut pawn = Pawn {
            kind,
            def,
            mesh,
            skeleton,
            tree,
            clips,
            normals,
            census,
            actor,
            world_path,
            role: PawnRole::Pawn,
            pose_state: PawnPoseState::Alive,
            visible: true,
            state: None,
            last_pose: None,
            passed_through: 0,
        };
        // Evaluate once at load, so a broken set-up fails here and not on the first frame.
        pawn.advance_steps(0, 0.0)?;
        Ok(pawn)
    }

    /// The AnimTree driver inputs derived from this pawn's current [`PawnPoseState`] and [`PawnRole`]
    /// (**UNVERIFIED** host mapping: `physics = 1`, `injured = 1` when downed, `0` otherwise).
    pub fn effective_inputs(&self) -> Inputs {
        let mut out = inputs();
        let injured = usize::from(
            self.pose_state == PawnPoseState::Downed || self.role == PawnRole::Downed,
        );
        out.select.insert("injured".into(), injured);
        out
    }

    /// Updates this pawn's pose state and derives its visibility from `dead_visibility`.
    pub fn set_pose_state(&mut self, state: PawnPoseState, dead_visibility: DeadVisibility) {
        self.pose_state = state;
        self.visible = match state {
            PawnPoseState::Dead => dead_visibility == DeadVisibility::KeepFrozen,
            PawnPoseState::Alive | PawnPoseState::Downed => true,
        };
    }

    /// The last pose evaluated for this pawn, if any.
    pub fn last_pose(&self) -> Option<&Pose> {
        self.last_pose.as_ref()
    }

    /// Ticks the tree `steps` times by `step` seconds and returns the pose.
    /// When [`Pawn::pose_state`] is [`PawnPoseState::Dead`], playback freezes on the last evaluated pose (or the
    /// bind pose if never evaluated) without advancing the AnimTree driver.
    pub fn advance_steps(&mut self, steps: u32, step: f64) -> Result<Pose, String> {
        if !step.is_finite() || step < 0.0 {
            return Err(EvalError::BadStep.to_string());
        }
        if self.pose_state == PawnPoseState::Dead {
            let frozen = self
                .last_pose
                .clone()
                .unwrap_or_else(|| self.skeleton.bind_pose());
            self.last_pose = Some(frozen.clone());
            return Ok(frozen);
        }
        let driver_inputs = self.effective_inputs();
        let saved = self.state.take();
        let mut d = match saved.clone() {
            Some(s) => Driver::resume(&self.tree, &self.clips, &self.skeleton, driver_inputs, s),
            None => Driver::new(&self.tree, &self.clips, &self.skeleton, driver_inputs),
        }
        .map_err(|e| {
            self.state = saved.clone();
            e.to_string()
        })?;
        d.unsupported = Unsupported::PassFirstChild;
        for _ in 0..steps {
            if let Err(e) = d.tick(step) {
                self.state = saved;
                return Err(e.to_string());
            }
        }
        let locals = match d.locals() {
            Ok(locals) => locals,
            Err(e) => {
                self.state = saved;
                return Err(e.to_string());
            }
        };
        self.passed_through = d.log.passed_through.values().sum();
        // Notifies are reported, not applied (H7); a long session must not keep them.
        d.log.notifies.clear();
        self.state = Some(d.into_state());
        let pose = self
            .skeleton
            .pose_from_locals(locals)
            .map_err(|e| e.to_string())?;
        self.last_pose = Some(pose.clone());
        Ok(pose)
    }

    /// The mesh's world placement: the component's, then the actor's. `None` when it is not finite.
    pub fn placement(&self) -> Option<Affine> {
        crate::frame::component_to_world(&self.def.component_placement, &self.actor)
    }

    /// The palette into `out`: each bone's skin matrix in model space, in the engine's form.
    pub fn palette_into(&self, pose: &Pose, out: &mut Vec<Mat4>) {
        out.clear();
        out.extend(
            skin_matrices(&self.skeleton, pose)
                .iter()
                .map(Affine::to_engine),
        );
    }
}

/// An actor placement from a world actor's `Location` (uu) and `Rotation`; `None` for a non-finite location.
pub fn world_placement(location: [f32; 3], rotation: Rotator) -> Option<Placement> {
    location.iter().all(|c| c.is_finite()).then(|| Placement::new(location, rotation, 1.0, [1.0; 3]))
}

/// An actor placement from a location (uu) and a yaw in degrees (the `--pawn` form). The yaw is rounded to the
/// nearest rotator unit; `None` for a non-finite input.
pub fn actor_placement(location: [f32; 3], yaw_degrees: f64) -> Option<Placement> {
    if !(location.iter().all(|c| c.is_finite()) && yaw_degrees.is_finite()) {
        return None;
    }
    let units = ow_core::num::round_half_even(yaw_degrees.rem_euclid(360.0) * 65536.0 / 360.0);
    let yaw = ow_core::num::trunc_i64_wrap_i32(units);
    Some(Placement::new(
        location,
        Rotator::new(0, yaw, 0),
        1.0,
        [1.0; 3],
    ))
}

/// The pawns in the play window: loaded pawns, their GPU meshes, dead-visibility policy, and the shared clock.
pub struct PawnLayer {
    pawns: Vec<(Pawn, Option<SkinnedMesh>)>,
    palette: Vec<Mat4>,
    sim_time: Duration,
    drawn_at: Duration,
    carry: f64,
    dead_visibility: DeadVisibility,
    format: Option<wgpu::TextureFormat>,
}

impl PawnLayer {
    pub fn new(pawns: Vec<Pawn>) -> PawnLayer {
        PawnLayer {
            pawns: pawns.into_iter().map(|p| (p, None)).collect(),
            palette: Vec::new(),
            sim_time: Duration::ZERO,
            drawn_at: Duration::ZERO,
            carry: 0.0,
            dead_visibility: DeadVisibility::Hide,
            format: None,
        }
    }

    pub fn len(&self) -> usize {
        self.pawns.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pawns.is_empty()
    }

    /// Number of currently visible pawns in this layer.
    pub fn visible_count(&self) -> usize {
        self.pawns.iter().filter(|(p, _)| p.visible).count()
    }

    /// Current dead-pawn visibility policy.
    pub fn dead_visibility(&self) -> DeadVisibility {
        self.dead_visibility
    }

    /// Sets how [`PawnPoseState::Dead`] maps to default visibility on future updates.
    pub fn set_dead_visibility(&mut self, policy: DeadVisibility) {
        self.dead_visibility = policy;
    }

    /// Iterates over all tracked pawns in deterministic layer order (static pawns first, then world pawns by path).
    pub fn pawns(&self) -> impl Iterator<Item = &Pawn> {
        self.pawns.iter().map(|(p, _)| p)
    }

    /// Finds a world-tracked pawn by its object path.
    pub fn pawn(&self, world_path: &str) -> Option<&Pawn> {
        self.pawns
            .iter()
            .find_map(|(p, _)| (p.world_path.as_deref() == Some(world_path)).then_some(p))
    }

    /// Mutable reference to a world-tracked pawn by its object path.
    pub fn pawn_mut(&mut self, world_path: &str) -> Option<&mut Pawn> {
        self.pawns
            .iter_mut()
            .find_map(|(p, _)| (p.world_path.as_deref() == Some(world_path)).then_some(p))
    }

    /// World-tracked pawn paths in their current deterministic order.
    pub fn world_paths(&self) -> Vec<&str> {
        self.pawns
            .iter()
            .filter_map(|(p, _)| p.world_path.as_deref())
            .collect()
    }

    /// Appends a pawn, maintaining deterministic world-path ordering for world-tracked pawns.
    pub fn push(&mut self, pawn: Pawn) {
        self.pawns.push((pawn, None));
        self.sort_world_pawns();
    }

    /// Removes a world-tracked pawn by path; returns `true` if a pawn was removed.
    pub fn remove_world(&mut self, world_path: &str) -> bool {
        let before = self.pawns.len();
        self.pawns
            .retain(|(p, _)| p.world_path.as_deref() != Some(world_path));
        self.pawns.len() != before
    }

    /// Updates a world-tracked pawn's [`PawnPoseState`] and visibility; returns `false` if no such pawn exists.
    pub fn set_pose_state(&mut self, world_path: &str, state: PawnPoseState) -> bool {
        let policy = self.dead_visibility;
        if let Some(pawn) = self.pawn_mut(world_path) {
            pawn.set_pose_state(state, policy);
            true
        } else {
            false
        }
    }

    fn sort_world_pawns(&mut self) {
        let mut static_pawns = Vec::new();
        let mut world_pawns = Vec::new();
        for entry in std::mem::take(&mut self.pawns) {
            if entry.0.world_path.is_some() {
                world_pawns.push(entry);
            } else {
                static_pawns.push(entry);
            }
        }
        world_pawns.sort_by(|a, b| a.0.world_path.cmp(&b.0.world_path));
        static_pawns.extend(world_pawns);
        self.pawns = static_pawns;
    }

    pub fn attach(
        &mut self,
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
    ) -> Result<(), String> {
        self.format = Some(format);
        for (pawn, gpu) in &mut self.pawns {
            let mut mesh = SkinnedMesh::new(device, format, &pawn.mesh, &pawn.normals)?;
            mesh.set_color(pawn.kind.color);
            *gpu = Some(mesh);
        }
        Ok(())
    }

    /// Uploads GPU meshes for any dynamically spawned pawns not yet attached, using the format recorded by
    /// [`PawnLayer::attach`]. Returns how many pawns were newly attached.
    pub fn attach_pending(&mut self, device: &wgpu::Device) -> Result<usize, String> {
        let format = self
            .format
            .ok_or("the pawns have no target format yet; call attach first")?;
        let mut attached = 0;
        for (pawn, gpu) in &mut self.pawns {
            if gpu.is_none() {
                let mut mesh = SkinnedMesh::new(device, format, &pawn.mesh, &pawn.normals)?;
                mesh.set_color(pawn.kind.color);
                *gpu = Some(mesh);
                attached += 1;
            }
        }
        Ok(attached)
    }

    pub fn snapshot(&mut self, sim_time: Duration) {
        self.sim_time = sim_time;
    }

    /// Places each pawn the loaded world placed at its actor's transform in `actors` (matched by object path; a pawn
    /// whose actor is gone, or whose location is not finite, keeps its last placement). Lane H-WORLD.
    pub fn place_world(&mut self, actors: &[crate::world::PawnActor]) {
        for (pawn, _) in &mut self.pawns {
            let Some(path) = &pawn.world_path else { continue };
            if let Some(placement) = actors
                .iter()
                .find(|a| &a.path == path)
                .and_then(|a| world_placement(a.location, a.rotation))
            {
                pawn.actor = placement;
            }
        }
    }

    /// Synchronises world-tracked pawns directly from a per-frame [`crate::world::PawnActor`] slice:
    /// spawns newly appeared actors via `spawn`, updates transforms for surviving actors, despawns absent world
    /// actors, and keeps world pawns in deterministic `world_path` order. Static (`--pawn`) pawns are untouched.
    pub fn sync_world<F>(&mut self, actors: &[crate::world::PawnActor], spawn: F) -> SyncReport
    where
        F: FnMut(&WorldPawnSnapshot, Placement) -> Result<Pawn, String>,
    {
        let snapshots: Vec<WorldPawnSnapshot> = actors
            .iter()
            .cloned()
            .map(WorldPawnSnapshot::from_actor)
            .collect();
        self.sync_snapshots(&snapshots, spawn)
    }

    /// Synchronises world-tracked pawns from rich [`WorldPawnSnapshot`] entries (carrying role, pose state, and
    /// optional visibility):
    /// - Static pawns (`world_path == None`) stay in insertion order at the front and are never despawned.
    /// - Duplicate `actor.path` entries in `snapshots` follow first-wins and are counted in
    ///   [`SyncReport::duplicates_ignored`].
    /// - World pawns absent from `snapshots` are removed and listed in [`SyncReport::despawned`].
    /// - Surviving world pawns keep their AnimTree driver state and GPU mesh, updating role, pose state, visibility,
    ///   and transform (a non-finite location keeps the last valid transform and is logged in
    ///   [`SyncReport::invalid_placement`]).
    /// - Newly appeared world pawns with finite placements are built via `spawn` and placed in deterministic
    ///   ascending `world_path` order.
    pub fn sync_snapshots<F>(&mut self, snapshots: &[WorldPawnSnapshot], mut spawn: F) -> SyncReport
    where
        F: FnMut(&WorldPawnSnapshot, Placement) -> Result<Pawn, String>,
    {
        let mut report = SyncReport::default();
        let mut by_path: DetMap<String, (&WorldPawnSnapshot, Option<Placement>)> = DetMap::new();
        for snap in snapshots {
            if by_path.contains_key(&snap.actor.path) {
                report.duplicates_ignored += 1;
                continue;
            }
            let placement = world_placement(snap.actor.location, snap.actor.rotation);
            by_path.insert(snap.actor.path.clone(), (snap, placement));
        }

        let mut static_pawns = Vec::new();
        let mut existing_world: DetMap<String, (Pawn, Option<SkinnedMesh>)> = DetMap::new();
        for entry in std::mem::take(&mut self.pawns) {
            match entry.0.world_path.clone() {
                Some(path) => {
                    existing_world.entry(path).or_insert(entry);
                }
                None => static_pawns.push(entry),
            }
        }

        // Remove world pawns no longer present in the snapshot (deterministic sorted order via DetMap).
        let gone: Vec<String> = existing_world
            .keys()
            .filter(|path| !by_path.contains_key(*path))
            .cloned()
            .collect();
        for path in gone {
            existing_world.remove(&path);
            report.despawned.push(path);
        }

        let mut next_world = Vec::with_capacity(by_path.len());
        let policy = self.dead_visibility;
        for (path, (snap, placement_opt)) in by_path {
            let visible = snap.visible.unwrap_or(match snap.pose_state {
                PawnPoseState::Dead => policy == DeadVisibility::KeepFrozen,
                PawnPoseState::Alive | PawnPoseState::Downed => true,
            });
            if let Some((mut pawn, gpu)) = existing_world.remove(&path) {
                pawn.role = snap.role;
                pawn.pose_state = snap.pose_state;
                pawn.visible = visible;
                if let Some(placement) = placement_opt {
                    pawn.actor = placement;
                    report.updated.push(path);
                } else {
                    report.invalid_placement.push(path);
                }
                next_world.push((pawn, gpu));
            } else if let Some(placement) = placement_opt {
                match spawn(snap, placement) {
                    Ok(mut pawn) => {
                        pawn.world_path = Some(path.clone());
                        pawn.actor = placement;
                        pawn.role = snap.role;
                        pawn.pose_state = snap.pose_state;
                        pawn.visible = visible;
                        next_world.push((pawn, None));
                        report.spawned.push(path);
                    }
                    Err(err) => {
                        report.spawn_failed.push((path, err));
                    }
                }
            } else {
                report.invalid_placement.push(path);
            }
        }

        static_pawns.extend(next_world);
        self.pawns = static_pawns;
        report
    }

    /// Advances every visible pawn headlessly by `steps` chunks of `step` seconds; returns how many visible pawns
    /// were evaluated. Hidden pawns are skipped.
    pub fn advance_all(&mut self, steps: u32, step: f64) -> Result<usize, String> {
        if !step.is_finite() || step < 0.0 {
            return Err(EvalError::BadStep.to_string());
        }
        let mut evaluated = 0;
        for (pawn, _) in &mut self.pawns {
            if !pawn.visible {
                continue;
            }
            pawn.advance_steps(steps, step)?;
            evaluated += 1;
        }
        Ok(evaluated)
    }

    /// Attaches any newly spawned pawns on `device`, then runs [`PawnLayer::prepare`].
    pub fn prepare_with_device(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        view_proj: &Mat4,
        lighting: &Lighting,
    ) -> Result<(), String> {
        self.attach_pending(device)?;
        self.prepare(queue, encoder, view_proj, lighting)
    }

    /// Advances every visible pose, skins each visible pawn and writes its view; call before the scene pass begins,
    /// then [`PawnLayer::draw`] inside it. Hidden pawns are skipped.
    pub fn prepare(
        &mut self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        view_proj: &Mat4,
        lighting: &Lighting,
    ) -> Result<(), String> {
        let delta = self.sim_time.saturating_sub(self.drawn_at).as_secs_f64();
        self.drawn_at = self.sim_time;
        let step = crate::play::step_seconds();
        let steps = whole_steps(&mut self.carry, delta, step);
        for (pawn, gpu) in &mut self.pawns {
            if !pawn.visible {
                continue;
            }
            let pose = pawn.advance_steps(steps, step)?;
            let placement = pawn.placement().ok_or("a pawn's placement is not finite")?;
            pawn.palette_into(&pose, &mut self.palette);
            let gpu = gpu.as_ref().ok_or("the pawns are not attached")?;
            gpu.skin(queue, encoder, &self.palette, &placement.to_engine())?;
            gpu.set_view(queue, view_proj, lighting);
        }
        Ok(())
    }

    /// Draws every visible pawn into the scene pass.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        for (pawn, gpu) in &self.pawns {
            if pawn.visible
                && let Some(gpu) = gpu
            {
                gpu.draw_in(pass);
            }
        }
    }

    /// One line per pawn: what it is, where, and its tree's census.
    pub fn summary(&self) -> Vec<String> {
        self.pawns
            .iter()
            .map(|(p, _)| {
                let not_yet: Vec<String> = p.census.not_yet.iter().map(|(c, n)| format!("{c} x{n}")).collect();
                format!(
                    "pawn {}: {} ({} bones, {} vertices), tree {} ({} nodes, {} evaluated, NotYet passed to the first \
                     child: {})",
                    p.world_path.as_ref().map_or_else(|| p.kind.name.to_string(), |w| format!("{w} ({})", p.def.archetype)),
                    p.def.mesh,
                    p.skeleton.bone_count(),
                    p.mesh.vertices.len(),
                    p.def.tree,
                    p.census.nodes,
                    p.census.evaluated,
                    if not_yet.is_empty() { "none".to_string() } else { not_yet.join(", ") }
                )
            })
            .collect()
    }
}

#[cfg(test)]
mod tests;
