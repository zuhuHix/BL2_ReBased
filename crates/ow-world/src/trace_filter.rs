//! Owner: lane IMPL-SPAWN-TRACE-FILTERS (decision 2026-11-19-90). The spawn spot search's trace filters, in
//! `ParityMode::Off`: which primitives a box test or a sweep tests, and which hit a sweep returns. Coded from
//! `docs/verification/NATIVE_SPAWN_PLACEMENT.md` section 7 (analyst lane ANALYST-SPAWN-TRACE-FILTERS, decision
//! 2026-11-19-84, at its review-r3 head) alone, the implementer half of the clean room. AI-assisted (Claude Code).
//! **Every rule here is UNVERIFIED in the running game.**
//!
//! **The flag sets** (decimal, as the note gives them): every box test passes [`BOX_TEST`] (8902), with [`COMPLEX`]
//! added in template mode for a `bCollideComplex` template; every sweep passes [`SWEEP`] (8326), and the sweep routine
//! adds [`ONE_RESULT`]. The spawn's queries pass no source actor.
//!
//! **Who is a candidate** ([`tested`]; lane IMPL-LINK9-TRACE-FILTER, from NATIVE_SPAWN_TRACE_FILTER.md section 7,
//! PR #502). Each read test only rejects, so a primitive any one of them rejects is [`Candidate::NotTested`], in any
//! order (note section 3). In the walkers' order:
//! 1. **the skip flag**, read as `BulletListener` on the live primitive (the note's inferred name, UNVERIFIED): set,
//!    not tested, except in a sweep that sets bit 30 ([`SKIP_IGNORED`]), which the spawn's sweeps never do;
//! 2. **the owner** ([`owner_of`]): the component's own `Owner` field when its class declares it and it is set,
//!    otherwise the walked actor, the one whose `CollisionComponent` or `Components` holds the primitive (note
//!    section 7, step 2, review r1 of #502). The game's attach step sets that field; the port's spawn never does, so
//!    the walked actor stands for it and a walked primitive always has an owner (UNVERIFIED). A `bAttached` that reads
//!    clear is no answer on its own (note section 7, step 5): it is not read;
//! 3. the bounds against the query's region: the caller's walk (`crate::placement`), before any flag is read;
//! 4. **the blocking flag** for the query's kind (`BlockZeroExtent` for a box test of extent (0, 0, 0) and for a point
//!    sweep, `BlockNonZeroExtent` otherwise): clear, not tested;
//! 5. **the per-component test** (note section 2): the live primitive's `CollideActors`, and the live owner's
//!    `bCollideActors`, both set; otherwise not tested;
//! 6. **the owner's filter** by its exact class's row ([`Row`]; [`row_of`]): a row that rejects, not tested. The four
//!    controller classes (`Engine.Controller`, `Engine.PlayerController`, `GameFramework.GamePlayerController`,
//!    `WillowGame.WillowPlayerController`) run the
//!    `Actor` row (note section 1). No row is inherited.
//!
//! **What stays unread**, naming the rule ([`Unread`]):
//! - a `Terrain` actor's primitive (the terrain bit's handling), ahead of every test above, blocking or not;
//!
//! and, only when every read test above passes (note section 7, step 3):
//! - an owner whose exact class has no read row;
//! - a primitive every read test accepts: the collision hash's admission beyond the per-component test (the scene
//!   condition and the removal rules, note section 5), [`HASH_ADMISSION`] under the note's record.
//!
//! So a primitive is never answered "tested": the most the port can say is "not tested" or Unsupported.
//!
//! **The touch's line check** ([`Query::PointLine`]; lane IMPL-TOUCH-PICKUP-TRACE, from NATIVE_TOUCH_PICKUP_TRACE.md
//! sections 2 and 4, UNVERIFIED): a point line through the world's single-line routine with the flags [`TOUCH_TRACE`]
//! (plus [`ONE_RESULT`]) and a **source actor** ([`Source`]). Two steps differ from the spawn's queries:
//! - **the source actor's exclusion**, after the primitive's own flags and before any flag of its owner is read: a
//!   primitive whose owner is the source actor, is in the source's `Owner` chain, or holds the source in its own
//!   `Owner` chain is not tested (`owner_chains`; NATIVE_FLOOR_TRACE_FLAGS.md section 4, the hub's ruling 3 on #809,
//!   which replaces the `Base` chain of NATIVE_TOUCH_PICKUP_TRACE.md; UNVERIFIED in game). The chains are read only
//!   when a candidate reaches this step, from resident objects through lookup-only names; each walk stops at None and
//!   at a link already seen (a cycle); a class that declares no `Owner` is a data error. A link the store has not
//!   loaded leaves the exclusion undecided: the remaining read filters still run, and only a primitive they leave as a
//!   possible blocker is [`Unread::OwnerChainLink`] (review r1 of #638, item 1). An owner that is itself an unloaded
//!   handle, with the chain undecided, is [`Unread::OwnerChainLink`] too, since its flags cannot be read;
//! - **a `bPawnsOnly` volume** is [`Unread::SourceVolumeTest`] (the source actor's test, not read) instead of rejected.
//!
//! A primitive every read test accepts is still [`Unread::HashAdmission`]. Only when a test installs the hash stand-in
//! ([`Source::admission_established`]) does it become [`Unread::PrimitiveLineTest`], the primitive's own line test.
//!
//! **Which hit a sweep returns** ([`choose_sweep_hit`]): the BSP hit, or the actors' hit when there is no BSP hit.
//! Actors are walked to the BSP hit plus 5 units along the sweep, capped at the end point (the whole sweep without a
//! BSP hit). A BSP hit together with an actor hit is Unsupported (the comparator between them was not read). Among the
//! actors every hit at the minimum fraction is kept, and a tie whose locations or normals differ is Unsupported.

use ow_core::NotYet;
use ow_defs::DefStore;
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ClassId, ObjRef};
use ow_vm::error::VmError;

use crate::actors::{flag, object};

/// Bit 1: pawns.
pub const PAWNS: u32 = 1;
/// Bit 2: movers.
pub const MOVERS: u32 = 2;
/// Bit 4: the level's own BSP geometry, tested first.
pub const LEVEL_BSP: u32 = 4;
/// Bit 8: volumes.
pub const VOLUMES: u32 = 8;
/// Bit 16: other actors (non-world-geometry actors), and stationary pawns.
pub const OTHER_ACTORS: u32 = 16;
/// Bit 32: projectile targets only.
pub const PROJ_TARGETS: u32 = 32;
/// Bit 64: blocking only, through a test on the query's source actor.
pub const BLOCKING_ONLY: u32 = 64;
/// Bit 128: world-geometry actors.
pub const WORLD_GEOMETRY: u32 = 128;
/// Bit 512: stop at the first hit.
pub const STOP_AT_FIRST: u32 = 512;
/// Bit 1024: one result, added by the sweep routine.
pub const ONE_RESULT: u32 = 1024;
/// Bit 8192: terrain (`Terrain.ShouldTrace` tests only this bit; NATIVE_PLACEMENT_AND_ENCROACHMENT_GAPS.md §3).
pub const TERRAIN: u32 = 8192;
/// Bit 32768: physics volumes (`PhysicsVolume.ShouldTrace` accepts immediately when set).
pub const PHYSICS_VOLUMES: u32 = 32768;
/// Bit 131072: complex (per-polygon) collision.
pub const COMPLEX: u32 = 131072;
/// Bit 134217728: read by one game-class filter override only (NATIVE_TOUCH_PICKUP_TRACE.md section 3).
pub const TOUCH_ONLY_BIT: u32 = 134_217_728;
/// The flag set of `DroppedPickup.TouchPickupTrace` (bits 2, 4, 128, 512, 8192 and [`TOUCH_ONLY_BIT`]), before the
/// single-line routine adds [`ONE_RESULT`].
pub const TOUCH_TRACE: u32 = 134_226_566;
/// The refusal text of a live part whose class runs through an engine-native stand-in (followed by that class).
pub const STAND_IN_PART: &str = "a live actor component whose class runs through the engine-native stand-in class \
                                 (decision 2026-11-15-08)";

/// How a live part's class stands for a live collision walk (lane LIVE-COLLISION-STANDIN: the spawn's and the
/// touch trace's `placement::actor_walk`, and `Actor.Trace`'s walk).
pub enum PartClass {
    /// The class is `Engine.PrimitiveComponent` or derives from it.
    Primitive,
    /// A chain of package classes that does not reach it: not a primitive, skipped.
    Other,
    /// The chain runs through an engine-native stand-in class (named) before reaching it, so its real chain is not
    /// known (decision 2026-11-15-08; the VM's casts answer `NotYet` there too).
    Uncertain(String),
}

/// [`PartClass`] of `class`, walking its chain up; `primitive` is `None` when the table has no `PrimitiveComponent`.
/// The one stand-in rule of the port's component walks: the live collision walks use it, and the bounding cylinder's
/// and the spawn extent's `Components` walks reach it through `bounding_cylinder::primitive_class` (lane
/// UNIFY-STANDIN-RULE).
pub fn part_class(
    space: &ObjectSpace,
    class: ClassId,
    primitive: Option<ClassId>,
) -> PartClass {
    let mut cursor = Some(class);
    while let Some(c) = cursor {
        if Some(c) == primitive {
            return PartClass::Primitive;
        }
        let Some(layout) = space.classes.get_layout(c) else {
            return PartClass::Other;
        };
        if space.classes.is_native(c) {
            return PartClass::Uncertain(layout.path().as_str().to_string());
        }
        cursor = layout.super_class();
    }
    PartClass::Other
}

/// The record of the touch's line check.
pub const RECORD_TOUCH: &str = "NATIVE_TOUCH_PICKUP_TRACE.md";
/// The touch note's names for its unread rules.
pub const SOURCE_VOLUME_TEST: &str = "the source actor's volume test";
pub const OWNER_CHAIN_LINK: &str = "an Owner-chain link the store has not loaded";
pub const PRIMITIVE_LINE_TEST: &str = "the primitive's line test";

/// The flag set of every box test.
pub const BOX_TEST: u32 = 8902;
/// The flag set of every sweep, before the sweep routine adds [`ONE_RESULT`].
pub const SWEEP: u32 = 8326;
/// A sweep walks the actor collision hash only when one of these bits is set (1, 2, 8, 16, 128, 8192).
pub const SWEEP_HASH_MASK: u32 = 8347;
/// How far past the BSP hit a sweep still walks the actors, in units along the sweep.
pub const PAST_BSP: f32 = 5.0;

/// The note's names for its unread rules.
pub const TERRAIN_HANDLING: &str = "the trace filter's terrain handling";
pub const BSP_ACTOR_COMPARATOR: &str = "the trace filter's comparator between a BSP hit and an actor hit";
pub const TIE_ORDER: &str = "the trace filter's order among tied actor hits";
pub const SKIP_FLAG: &str = "the trace filter's skip flag (`BulletListener`, bit 10 of a primitive's collision flag word)";
/// The skip flag's field as NATIVE_SPAWN_TRACE_FILTER.md section 4 infers it and NATIVE_COMPONENT_SKIP_FLAG.md confirms
/// it by structure (the name stays UNVERIFIED), read by [`tested`]. The spawn extent's rule (`crate::placement`) and
/// `Actor.GetBoundingCylinder` read it by NATIVE_COMPONENT_SKIP_FLAG.md's rule (lane IMPL-SKIP-FLAG); no refusal is
/// raised with [`SKIP_FLAG`] on those paths.
pub const SKIP_FLAG_FIELD: &str = "BulletListener";
/// Bit 30: a sweep that sets it ignores the skip flag. The spawn's queries never set it.
pub const SKIP_IGNORED: u32 = 1 << 30;
/// The record of the per-component test, the controller rows, the skip flag's reading and the hash admission.
pub const RECORD_TRACE_FILTER: &str = "NATIVE_SPAWN_TRACE_FILTER.md";
/// The rule left unread for a primitive every read test accepts (NATIVE_SPAWN_TRACE_FILTER.md section 7, step 5).
pub const HASH_ADMISSION: &str = "the collision hash's admission beyond the per-component test";

/// One of the spawn's queries, as the filter sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Query {
    /// A box test; `zero_extent` for an extent of (0, 0, 0); `complex` for a template-mode test of a
    /// `bCollideComplex` template.
    BoxTest { zero_extent: bool, complex: bool },
    BoxSweep,
    PointSweep,
    /// The touch's point line (zero extent), with a source actor (module documentation).
    PointLine,
}

impl Query {
    /// The flag set the query passes.
    pub fn flags(self) -> u32 {
        match self {
            Query::BoxTest { complex, .. } => BOX_TEST | if complex { COMPLEX } else { 0 },
            Query::BoxSweep | Query::PointSweep => SWEEP | ONE_RESULT,
            Query::PointLine => TOUCH_TRACE | ONE_RESULT,
        }
    }

    /// Whether the query walks the actor collision hash.
    pub fn walks_actors(self) -> bool {
        match self {
            Query::BoxTest { .. } => true,
            Query::BoxSweep | Query::PointSweep | Query::PointLine => self.flags() & SWEEP_HASH_MASK != 0,
        }
    }

    /// The primitive flag a candidate needs to block this query's kind.
    pub fn blocking_flag(self) -> &'static str {
        match self {
            Query::BoxTest { zero_extent: true, .. } | Query::PointSweep | Query::PointLine => "BlockZeroExtent",
            Query::BoxTest { zero_extent: false, .. } | Query::BoxSweep => "BlockNonZeroExtent",
        }
    }
}

/// The owner actor's filter, by class (note section 7, step 3; extended by NATIVE_PLACEMENT_AND_ENCROACHMENT_GAPS.md
/// section 3, UNVERIFIED in the running game).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    /// `Actor`, `StaticMeshActor`, `Brush`, controllers, pickups.
    Actor,
    /// `Engine.Volume` (checks `bPawnsOnly`, world-geometry shortcut, and `bBlockProjectiles`).
    Volume,
    /// `Engine.BlockingVolume` (checks `bPawnsOnly` and volume/world-geometry rules).
    BlockingVolume,
    /// `Engine.PhysicsVolume` (checks `bPawnsOnly`, accepts when `PHYSICS_VOLUMES` bit is set, else `BlockingVolume`).
    PhysicsVolume,
    /// `Engine.Terrain` and `Engine.LandscapeProxy` (`Terrain.ShouldTrace`: returns `flags & TERRAIN != 0`).
    Terrain,
    /// `InterpActor` and `KActor`.
    Mover,
    Pawn,
}

/// The classes whose filter was read. Only these have a row. The four controller classes run `Actor`'s body
/// (NATIVE_SPAWN_TRACE_FILTER.md section 1).
const ROWS: [(&str, Row); 17] = [
    ("Engine.Actor", Row::Actor),
    ("Engine.StaticMeshActor", Row::Actor),
    ("Engine.Brush", Row::Actor),
    ("Engine.Terrain", Row::Terrain),
    ("Engine.LandscapeProxy", Row::Terrain),
    ("Engine.Volume", Row::Volume),
    ("Engine.BlockingVolume", Row::BlockingVolume),
    ("Engine.PhysicsVolume", Row::PhysicsVolume),
    ("Engine.InterpActor", Row::Mover),
    ("Engine.KActor", Row::Mover),
    ("Engine.Pawn", Row::Pawn),
    ("Engine.Controller", Row::Actor),
    ("Engine.PlayerController", Row::Actor),
    // The installed packages hold it in GameFramework (decision 2026-11-15-23 census; review r1 of #514).
    ("GameFramework.GamePlayerController", Row::Actor),
    ("WillowGame.WillowPlayerController", Row::Actor),
    // The pickup classes keep `Actor`'s filter body (NATIVE_TOUCH_PICKUP_TRACE.md section 3.1, lane
    // IMPL-PICKUP-TRACE-ROWS; UNVERIFIED). Exact-class: a subclass is still unread.
    ("Engine.DroppedPickup", Row::Actor),
    ("WillowGame.WillowPickup", Row::Actor),
];

/// The row of `class` when its filter was read; `None` for any other class (a subclass of a read class included,
/// since it may override the filter, except `Terrain` / `LandscapeProxy` which share `Terrain.ShouldTrace`).
pub fn row_of(space: &ObjectSpace, class: ClassId) -> Option<Row> {
    if let Some((_, row)) = ROWS.into_iter().find(|(path, _)| space.classes.by_path(path) == Some(class)) {
        return Some(row);
    }
    for terrain_path in ["Engine.Terrain", "Engine.LandscapeProxy"] {
        if space.classes.by_path(terrain_path).is_some_and(|t| space.classes.is_child_of(class, t)) {
            return Some(Row::Terrain);
        }
    }
    None
}

/// Whether `o` is a `Pawn` (`Engine.Pawn` or a subclass) for volume `bPawnsOnly` checks.
fn is_pawn(space: &ObjectSpace, o: ObjRef) -> Result<bool, VmError> {
    let class = space.heap.get(o)?.class;
    Ok(space.classes.by_path("Engine.Pawn").is_some_and(|p| space.classes.is_child_of(class, p)))
}

/// Whether `o` is a `Projectile` (`Engine.Projectile` or a subclass) for `Volume.ShouldTrace`'s `bBlockProjectiles`.
fn is_projectile(space: &ObjectSpace, o: ObjRef) -> Result<bool, VmError> {
    let class = space.heap.get(o)?.class;
    Ok(space.classes.by_path("Engine.Projectile").is_some_and(|p| space.classes.is_child_of(class, p)))
}

/// The owner's flags a row reads. A flag a row does not read is not read from the object.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Owner {
    pub world_geometry: bool,
    pub pawns_only: bool,
    pub ignore_all_traces: bool,
    pub stationary: bool,
    pub proj_target: bool,
    pub block_actors: bool,
}

/// The narrowing (note section 7, step 3), with no source actor: bit 32 accepts a projectile target or a blocking
/// actor with a blocking primitive; else bit 64 needs the source actor, so it rejects; else it accepts.
fn narrowed(o: &Owner, primitive_blocks_actors: bool, flags: u32) -> bool {
    if flags & PROJ_TARGETS != 0 {
        o.proj_target || (o.block_actors && primitive_blocks_actors)
    } else {
        flags & BLOCKING_ONLY == 0
    }
}

/// Whether an owner of `row` with flags `o` is tested by a query passing `flags` with no source actor.
pub fn owner_tested(row: Row, o: &Owner, primitive_blocks_actors: bool, flags: u32) -> bool {
    owner_tested_with_source(row, o, primitive_blocks_actors, flags, false, false, true)
}

/// [`owner_tested`] with source-actor classification for `Volume` / `BlockingVolume` / `PhysicsVolume`
/// (`NATIVE_PLACEMENT_AND_ENCROACHMENT_GAPS.md` section 3, **UNVERIFIED**).
pub fn owner_tested_with_source(
    row: Row,
    o: &Owner,
    primitive_blocks_actors: bool,
    flags: u32,
    source_is_pawn: bool,
    source_is_projectile: bool,
    block_projectiles: bool,
) -> bool {
    match row {
        Row::Actor => {
            (o.world_geometry && flags & WORLD_GEOMETRY != 0)
                || (flags & OTHER_ACTORS != 0 && narrowed(o, primitive_blocks_actors, flags))
        }
        Row::Volume => {
            if o.pawns_only && !source_is_pawn {
                return false;
            }
            if o.world_geometry && flags & WORLD_GEOMETRY != 0 {
                return true;
            }
            if source_is_projectile && !block_projectiles {
                return false;
            }
            flags & VOLUMES != 0 && narrowed(o, primitive_blocks_actors, flags)
        }
        Row::BlockingVolume => {
            if o.pawns_only && !source_is_pawn {
                return false;
            }
            (o.world_geometry && flags & WORLD_GEOMETRY != 0)
                || (flags & VOLUMES != 0 && narrowed(o, primitive_blocks_actors, flags))
        }
        Row::PhysicsVolume => {
            if o.pawns_only && !source_is_pawn {
                return false;
            }
            if flags & PHYSICS_VOLUMES != 0 {
                return true;
            }
            (o.world_geometry && flags & WORLD_GEOMETRY != 0)
                || (flags & VOLUMES != 0 && narrowed(o, primitive_blocks_actors, flags))
        }
        Row::Terrain => flags & TERRAIN != 0,
        Row::Mover => flags & MOVERS != 0 && narrowed(o, primitive_blocks_actors, flags),
        Row::Pawn => {
            !o.ignore_all_traces
                && (flags & PAWNS != 0 || (o.stationary && flags & OTHER_ACTORS != 0))
                && flags & BLOCKING_ONLY == 0
        }
    }
}

/// An unread rule that decides a query's answer (module documentation): the query is Unsupported, naming it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unread {
    /// A primitive whose owner's exact class has no read row; the class's path.
    OwnerClass(String),
    /// A primitive of a `Terrain` actor.
    TerrainHandling,
    /// A primitive every read test accepts: whether the game's collision hash holds it.
    HashAdmission,
    /// A `bPawnsOnly` volume in a query with a source actor: the source actor's test.
    SourceVolumeTest,
    /// A link of the source's or the owner's `Owner` chain the store has not loaded, needed to decide a candidate.
    OwnerChainLink,
    /// A primitive every read test accepts, once the hash admits it (a test stand-in only): its own line test.
    PrimitiveLineTest,
}

impl Unread {
    /// The note's name for the rule.
    pub fn rule(&self) -> String {
        match self {
            Unread::OwnerClass(class) => format!("the trace filter of {class}"),
            Unread::TerrainHandling => TERRAIN_HANDLING.to_string(),
            Unread::HashAdmission => HASH_ADMISSION.to_string(),
            Unread::SourceVolumeTest => SOURCE_VOLUME_TEST.to_string(),
            Unread::OwnerChainLink => OWNER_CHAIN_LINK.to_string(),
            Unread::PrimitiveLineTest => PRIMITIVE_LINE_TEST.to_string(),
        }
    }

    /// The record that leaves the rule unread.
    pub fn record(&self) -> &'static str {
        match self {
            Unread::OwnerClass(_) | Unread::TerrainHandling => "NATIVE_SPAWN_PLACEMENT.md",
            Unread::HashAdmission => RECORD_TRACE_FILTER,
            Unread::SourceVolumeTest | Unread::OwnerChainLink | Unread::PrimitiveLineTest => RECORD_TOUCH,
        }
    }
}

/// A primitive's standing in one query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Candidate {
    /// The query does not test it: a read test rejects it (module documentation), or the query does not walk the
    /// actors.
    NotTested,
    /// The query's answer depends on an unread rule for it: Unsupported.
    Unsupported(Unread),
}

/// The owner the filter reads for `primitive`, met in the walk of the actor `walked` (module documentation, step 2):
/// the component's `Owner` field when its class declares it and it is set, otherwise `walked`.
pub fn owner_of(space: &ObjectSpace, primitive: ObjRef, walked: ObjRef) -> Result<ObjRef, VmError> {
    let class = space.heap.get(primitive)?.class;
    if space.prop(class, "Owner").is_some()
        && let Some(owner) = object(space, primitive, "Owner")?
    {
        return Ok(owner);
    }
    Ok(walked)
}

/// A query's source actor (module documentation, the touch's line check).
pub struct Source<'a> {
    /// The source actor (the pickup).
    pub actor: ObjRef,
    /// Whether an object is a handle the store has not loaded (a link whose `Owner` cannot be read).
    pub unloaded: &'a dyn Fn(ObjRef) -> bool,
    /// A test stand-in for the hash step: when set, the hash's admission counts as established (UNVERIFIED).
    pub admission_established: bool,
}

/// Where an owner stands against a source actor's `Owner` chains ([`owner_chains`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Chain {
    /// The owner is the source, or one of the source's owners, or the source is one of the owner's owners.
    Excluded,
    /// None of these.
    Outside,
    /// Undecided: a link the store has not loaded ends a walk before it decides.
    Unloaded,
}

/// Where `owner` stands against `source` (NATIVE_FLOOR_TRACE_FLAGS.md section 4; the hub's rulings 1 and 3 on #809;
/// UNVERIFIED in game): the source itself, an actor in the source's `Owner` chain, or an actor whose `Owner` chain
/// holds the source is [`Chain::Excluded`]. Both walks read resident objects only, through lookup-only names; each
/// stops at None and at a link already seen; a link the store has not loaded (`unloaded`) ends that walk undecided.
/// One walk that excludes decides, whatever the other; otherwise an undecided walk leaves [`Chain::Unloaded`]. A class
/// on a walk that declares no `Owner` is a `VmError::Script`.
pub(crate) fn owner_chains(
    space: &ObjectSpace,
    source: ObjRef,
    owner: ObjRef,
    unloaded: &dyn Fn(ObjRef) -> bool,
) -> Result<Chain, VmError> {
    if owner == source {
        return Ok(Chain::Excluded);
    }
    let up = owner_walk(space, source, owner, unloaded)?;
    if up == Chain::Excluded {
        return Ok(up);
    }
    let down = owner_walk(space, owner, source, unloaded)?;
    Ok(match (up, down) {
        (_, Chain::Excluded) => Chain::Excluded,
        (Chain::Unloaded, _) | (_, Chain::Unloaded) => Chain::Unloaded,
        _ => Chain::Outside,
    })
}

/// One `Owner` walk from `from` (not included) looking for `target` ([`owner_chains`]).
fn owner_walk(
    space: &ObjectSpace,
    from: ObjRef,
    target: ObjRef,
    unloaded: &dyn Fn(ObjRef) -> bool,
) -> Result<Chain, VmError> {
    if unloaded(from) {
        return Ok(Chain::Unloaded);
    }
    let mut seen = vec![from];
    let mut at = from;
    loop {
        let class = space.heap.get(at)?.class;
        if space.prop(class, "Owner").is_none() {
            return Err(VmError::Script {
                function: "the trace's Owner chain".to_string(),
                message: format!("{} declares no Owner", ow_attr::eval::class_path(space, at)),
            });
        }
        match object(space, at, "Owner")? {
            None => return Ok(Chain::Outside),
            Some(next) if seen.contains(&next) => return Ok(Chain::Outside),
            Some(next) if next == target => return Ok(Chain::Excluded),
            Some(next) if unloaded(next) => return Ok(Chain::Unloaded),
            Some(next) => {
                seen.push(next);
                at = next;
            }
        }
    }
}

/// The standing of `primitive`, met in the walk of the actor `walked`, in `query` (module documentation): its owner
/// ([`owner_of`]), then the read tests in the walkers' order, each only rejecting, then the unread rules. Reads the
/// live objects only. A query with no source actor ([`tested_from`] with `None`).
pub fn tested(space: &ObjectSpace, primitive: ObjRef, walked: ObjRef, query: Query) -> Result<Candidate, VmError> {
    tested_from(space, primitive, walked, query, None)
}

fn check_not_skipped(space: &ObjectSpace, defs: Option<&DefStore>, o: ObjRef, name: &str) -> Result<(), VmError> {
    if let Some(d) = defs {
        let class = space.heap.get(o)?.class;
        if let Some(p) = space.prop(class, name)
            && d.is_skipped_or_inherited(space, o, p)
        {
            return Err(NotYet::not_read(
                format!("trace_filter: {}.{name} was skipped when decoded", ow_attr::eval::class_path(space, o)),
                crate::placement::RECORD_GAPS,
            )
            .into());
        }
    }
    Ok(())
}

fn flag_checked(space: &ObjectSpace, defs: Option<&DefStore>, o: ObjRef, name: &str) -> Result<bool, VmError> {
    check_not_skipped(space, defs, o, name)?;
    flag(space, o, name)
}

/// [`tested`] for a query that may pass a source actor (module documentation, the touch's line check).
pub fn tested_from(
    space: &ObjectSpace,
    primitive: ObjRef,
    walked: ObjRef,
    query: Query,
    source: Option<&Source<'_>>,
) -> Result<Candidate, VmError> {
    tested_from_with_defs(space, None, primitive, walked, query, source)
}

/// Like [`tested_from`], also guarding every semantic flag/Owner read against `DefStore::is_skipped_or_inherited`.
pub(crate) fn tested_from_with_defs(
    space: &ObjectSpace,
    defs: Option<&DefStore>,
    primitive: ObjRef,
    walked: ObjRef,
    query: Query,
    source: Option<&Source<'_>>,
) -> Result<Candidate, VmError> {
    if !query.walks_actors() {
        return Ok(Candidate::NotTested);
    }
    check_not_skipped(space, defs, primitive, "Owner")?;
    let owner = owner_of(space, primitive, walked)?;
    let class = space.heap.get(owner)?.class;
    // Component-level gates run before `ShouldTrace` for every class including `Terrain` / `LandscapeProxy`
    // (NATIVE_PLACEMENT_AND_ENCROACHMENT_GAPS.md section 3.1).
    let ignores_skip =
        matches!(query, Query::BoxSweep | Query::PointSweep | Query::PointLine) && query.flags() & SKIP_IGNORED != 0;
    if !ignores_skip && flag_checked(space, defs, primitive, SKIP_FLAG_FIELD)? {
        return Ok(Candidate::NotTested);
    }
    if !flag_checked(space, defs, primitive, query.blocking_flag())? {
        return Ok(Candidate::NotTested);
    }
    // The primitive's own half of the per-component test (note section 2) comes before the Owner walks: a primitive
    // that collides with no actor is never a candidate, so no link of the chain can refuse it (review r2 of #638,
    // item 1).
    if !flag_checked(space, defs, primitive, "CollideActors")? {
        return Ok(Candidate::NotTested);
    }
    // The source actor's exclusion (module documentation), before any flag of the owner is read. An undecided chain
    // (an unloaded link) is kept pending: the read filters below still reject what they can.
    let undecided = match source {
        Some(s) => match owner_chains(space, s.actor, owner, s.unloaded)? {
            Chain::Excluded => return Ok(Candidate::NotTested),
            Chain::Unloaded if (s.unloaded)(owner) => return Ok(Candidate::Unsupported(Unread::OwnerChainLink)),
            Chain::Unloaded => true,
            Chain::Outside => false,
        },
        None => false,
    };
    let unsupported = |rule: Unread| Candidate::Unsupported(if undecided { Unread::OwnerChainLink } else { rule });
    // The owner's half of the per-component test (note section 2), after the source and Owner-chain checks.
    if !flag_checked(space, defs, owner, "bCollideActors")? {
        return Ok(Candidate::NotTested);
    }
    let Some(row) = row_of(space, class) else {
        return Ok(unsupported(Unread::OwnerClass(ow_attr::eval::class_path(space, owner))));
    };
    let read = |name: &str| flag_checked(space, defs, owner, name);
    let mut o = Owner::default();
    let mut block_projectiles = true;
    let source_is_pawn = match source {
        Some(s) => is_pawn(space, s.actor)?,
        None => false,
    };
    let source_is_projectile = match source {
        Some(s) => is_projectile(space, s.actor)?,
        None => false,
    };
    match row {
        Row::Actor => {
            o.world_geometry = read("bWorldGeometry")?;
        }
        Row::Volume | Row::BlockingVolume | Row::PhysicsVolume => {
            if let Some(p) = space.prop(class, "bPawnsOnly") {
                let decl = space.classes.decl(p);
                if decl.is_none_or(|d| !matches!(d.kind, ow_object::layout::PropKind::Bool) || d.array_dim != 1) {
                    return Err(VmError::Script {
                        function: "Volume.ShouldTrace".to_string(),
                        message: "bPawnsOnly must be a scalar bool property".to_string(),
                    });
                }
            }
            o.pawns_only = read("bPawnsOnly")?;
            if o.pawns_only && !source_is_pawn {
                return Ok(Candidate::NotTested);
            }
            o.world_geometry = read("bWorldGeometry")?;
            if row == Row::Volume
                && source_is_projectile
                && let Some(p) = space.prop(class, "bBlockProjectiles")
            {
                let decl = space.classes.decl(p);
                if decl.is_none_or(|d| !matches!(d.kind, ow_object::layout::PropKind::Bool) || d.array_dim != 1) {
                    return Err(VmError::Script {
                        function: "Volume.ShouldTrace".to_string(),
                        message: "bBlockProjectiles must be a scalar bool property".to_string(),
                    });
                }
                block_projectiles = read("bBlockProjectiles")?;
            }
        }
        Row::Terrain => {}
        Row::Pawn => {
            o.ignore_all_traces = read("bIgnoreAllTraces")?;
            o.stationary = read("bStationary")?;
        }
        Row::Mover => {}
    }
    let flags = query.flags();
    let primitive_blocks = if !matches!(row, Row::Pawn | Row::Terrain) && flags & PROJ_TARGETS != 0 {
        o.proj_target = read("bProjTarget")?;
        o.block_actors = read("bBlockActors")?;
        flag_checked(space, defs, primitive, "BlockActors")?
    } else {
        false
    };
    if !owner_tested_with_source(
        row,
        &o,
        primitive_blocks,
        flags,
        source_is_pawn,
        source_is_projectile,
        block_projectiles,
    ) {
        return Ok(Candidate::NotTested);
    }
    if source.is_some_and(|s| s.admission_established) {
        return Ok(unsupported(Unread::PrimitiveLineTest));
    }
    Ok(unsupported(Unread::HashAdmission))
}

/// One sweep hit: where, the surface normal, the fraction of the whole sweep, and `bStartPenetrating`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hit {
    pub location: [f32; 3],
    pub normal: [f32; 3],
    pub fraction: f32,
    pub start_penetrating: bool,
}

/// Why [`choose_sweep_hit`] cannot answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnreadChoice {
    /// Legacy variant retained for source compatibility; `choose_sweep_hit` now compares BSP and actor hits directly.
    Comparator,
    /// Distinct hits tied on both `(fraction, bStartPenetrating)` (octree traversal order + `qsort` not ported).
    TieOrder,
}

impl UnreadChoice {
    /// The note's name for the rule.
    pub fn rule(self) -> &'static str {
        match self {
            UnreadChoice::Comparator => BSP_ACTOR_COMPARATOR,
            UnreadChoice::TieOrder => TIE_ORDER,
        }
    }
}

/// The hit a sweep of `length` units returns (`NATIVE_PLACEMENT_AND_ENCROACHMENT_GAPS.md` section 2, **UNVERIFIED**),
/// from the optional BSP hit (`start_penetrating = false`) and the actor hits within the shortened reach (`t_bsp +
/// PAST_BSP / length`, capped at `1.0`). Selects by ascending `(fraction, !start_penetrating)`; distinct hits tied on
/// both keys return `Err(UnreadChoice::TieOrder)` (octree traversal order not ported).
pub fn choose_sweep_hit(bsp: Option<Hit>, actors: &[Hit], length: f32) -> Result<Option<Hit>, UnreadChoice> {
    if bsp.is_some_and(|b| !b.fraction.is_finite()) || actors.iter().any(|h| !h.fraction.is_finite()) {
        return Err(UnreadChoice::TieOrder);
    }
    let reach = match bsp {
        Some(b) if length > 0.0 => (b.fraction + PAST_BSP / length).min(1.0),
        Some(b) => b.fraction,
        None => 1.0,
    };
    let mut candidates: Vec<Hit> = Vec::with_capacity(actors.len() + usize::from(bsp.is_some()));
    if let Some(b) = bsp {
        candidates.push(b);
    }
    candidates.extend(actors.iter().copied().filter(|h| h.fraction <= reach));
    if candidates.is_empty() {
        return Ok(None);
    }
    let min_fraction = candidates.iter().map(|h| h.fraction).fold(f32::INFINITY, f32::min);
    let at_min: Vec<Hit> = candidates.into_iter().filter(|h| h.fraction == min_fraction).collect();
    // Secondary key: bStartPenetrating == true sorts strictly before false.
    let any_penetrating = at_min.iter().any(|h| h.start_penetrating);
    let mut winners = at_min.into_iter().filter(|h| h.start_penetrating == any_penetrating);
    let Some(first) = winners.next() else {
        return Err(UnreadChoice::TieOrder);
    };
    if winners.any(|h| h.location != first.location || h.normal != first.normal) {
        Err(UnreadChoice::TieOrder)
    } else {
        Ok(Some(first))
    }
}

#[cfg(test)]
mod tests;
