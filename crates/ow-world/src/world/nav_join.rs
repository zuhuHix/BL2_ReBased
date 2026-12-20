//! Owner: lane IMPL-MAPLOAD-NAVLIST (decision 2026-11-19-155, number pending). A level's navigation, cover and pylon
//! lists joined onto the world's, in `ParityMode::Off`, coded from docs/verification/NATIVE_MAP_LOAD.md sections 5 and 6
//! alone (#536 at d89963fe; clean room: lane ANALYST-MAPLOAD-NAVLIST-PLAYACTOR read the executable, this lane did not).
//! AI-assisted (Claude Code). **Every rule here is UNVERIFIED in the running game.**
//!
//! **Nothing calls it yet.** The persistent level's join belongs in the bring-up's begin-play-once step, after the game
//! info's spawn and before the actor initialisation pass (SLICE_MAPLOAD.md section 3, step 6); the bring-up's lane
//! (lane 2, then lane 4 for the drivers) calls [`join_level`] there. This lane does not edit the bring-up.
//!
//! **The level's pairs** ([`level_list_pairs`] / [`decode_level_list_refs`]): decoded structurally from the level
//! export's untagged tail (`NATIVE_WORLD_NAV_DATASTORE_LEVELUP_AND_PATH_NAME_GAPS.md` section 1.1, UNVERIFIED in
//! game), checking every count, element size, and skip length against the export slice before advancing. Every
//! non-zero decoded export index is mapped to its resident heap handle (no lazy load; an absent or unloaded handle is
//! `NotYet { NotPorted }`). A caller (or test) that has the pairs another way hands them to [`join_level_lists`].
//!
//! **The join** ([`join_level_lists`], note 5.3 and gaps section 1.2–1.3), on the world's one `WorldInfo`:
//! 1. **A write-free preflight of all three kinds** before any splice. Per kind:
//!    - a null pair (both ends None) is a no-op for that kind ([`KindOutcome::Empty`]);
//!    - a half-null pair is refused as `VmError::Script` ([`HALF`], host data-validation error);
//!    - the world's list of the kind is walked from its head; one that loops, or holds an entry not of the kind's
//!      class, is refused as `VmError::Script` ([`WORLD_LOOP`], [`NOT_OF_KIND`]);
//!    - a level whose start is already in the world's list of that kind was joined before: a no-op for that kind
//!      ([`KindOutcome::AlreadyJoined`]). A level some of whose set kinds are joined and others not is refused as
//!      `VmError::Script` ([`PARTLY_JOINED`]);
//!    - otherwise the level's chain is walked from its start along the kind's link. It must reach the end and find None
//!      after it ([`MISSES_END`], [`PAST_END`]), never revisit an entry ([`LOOP`]), never pass through an entry of the
//!      world's list of the same kind ([`SHARED`]), and hold only entries of the kind's class ([`NOT_OF_KIND`]);
//!    - the two writes are checked too (review r1 of #544): the level's start against the class `WorldInfo`'s head
//!      field declares, and the world's head (when set) against the class the end's link field declares, so no
//!      typed write can fail after an earlier kind was spliced ([`DECLARED`]);
//!    - a missing list kind class (`Engine.NavigationPoint`, `CoverLink`, or `Pylon`) in the loaded class table is
//!      `NotYet { NotPorted }` ([`KIND_CLASS`]).
//!
//!    The membership tests are per kind: one actor may be in two kinds (a pylon is in the navigation list and the
//!    pylon list).
//! 2. **The splices**, only once every kind has passed, in the order navigation, cover, pylon: the level's end's link
//!    becomes the world's head, then the world's head becomes the level's start ([`ListKind`] names the fields).
//!
//! **Per-point engine call (gaps section 1.2):** native `AddLevelNavList` calls `AddToNavigationOctree` on each point,
//! which performs pure native spatial-octree / navmesh registration and modifies zero UnrealScript-visible properties.
//! It is omitted from the headless list join with zero `NotRead` stops.
//!
//! Under Reference the join is `NotYet { NotPorted }`: the C++ reference has no join.

use ow_core::{DetSet, NotYet, ParityMode};
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, ObjRef, PropAddr, PropId};
use ow_object::layout::PropKind;
use ow_object::prefix::PropertyPrefix;
use ow_object::value::Value;
use ow_package::package::Package;
use ow_package::props::{self, NoArrayTypes};
use ow_vm::api::Vm;
use ow_vm::error::VmError;

/// The record the rules come from.
pub const RECORD: &str = "NATIVE_MAP_LOAD.md";
/// The gaps record closing all remaining `NotRead` stops in this module.
pub const RECORD_GAPS: &str = "docs/verification/NATIVE_WORLD_NAV_DATASTORE_LEVELUP_AND_PATH_NAME_GAPS.md";
const UNIT: &str = "the level navigation join";

/// The refusal texts (module documentation).
pub const PAIRS: &str =
    "the level tail's navigation, cover and pylon list pairs (their position after the URL is not decoded)";
pub const HALF: &str = "a level list pair with one end None";
pub const MISSES_END: &str = "a level list whose walk from its start does not reach its end";
pub const PAST_END: &str = "a level list whose end links on to another entry";
pub const LOOP: &str = "a level list that loops back to an entry already walked";
pub const SHARED: &str = "a level list that passes through an entry already in the world's list of that kind";
pub const NOT_OF_KIND: &str = "a list entry that is not of the list kind's class";
pub const WORLD_LOOP: &str = "a world list that loops back to an entry already walked";
pub const PARTLY_JOINED: &str = "a level some of whose lists are already in the world's and others not";
pub const KIND_CLASS: &str = "a list kind's class that is not in the loaded classes";
pub const DECLARED: &str = "a list entry that is not of the class its list field declares";

/// The three list kinds a level carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListKind {
    Navigation,
    Cover,
    Pylon,
}

impl ListKind {
    /// The kinds in splice order.
    pub const ALL: [ListKind; 3] = [ListKind::Navigation, ListKind::Cover, ListKind::Pylon];

    /// The class every entry of the kind belongs to.
    pub fn class_path(self) -> &'static str {
        match self {
            ListKind::Navigation => "Engine.NavigationPoint",
            ListKind::Cover => "Engine.CoverLink",
            ListKind::Pylon => "Engine.Pylon",
        }
    }

    /// The entry's link to the next entry.
    pub fn link(self) -> &'static str {
        match self {
            ListKind::Navigation => "nextNavigationPoint",
            ListKind::Cover => "NextCoverLink",
            ListKind::Pylon => "NextPylon",
        }
    }

    /// The `WorldInfo` field holding the world's head.
    pub fn head(self) -> &'static str {
        match self {
            ListKind::Navigation => "NavigationPointList",
            ListKind::Cover => "CoverList",
            ListKind::Pylon => "PylonList",
        }
    }

    fn name(self) -> &'static str {
        match self {
            ListKind::Navigation => "navigation",
            ListKind::Cover => "cover",
            ListKind::Pylon => "pylon",
        }
    }
}

/// A level's list ends; both None for an empty list.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ListPair {
    pub start: Option<ObjRef>,
    pub end: Option<ObjRef>,
}

/// A level's three list pairs, as its tail holds them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LevelLists {
    pub navigation: ListPair,
    pub cover: ListPair,
    pub pylon: ListPair,
}

impl LevelLists {
    pub fn pair(&self, kind: ListKind) -> ListPair {
        match kind {
            ListKind::Navigation => self.navigation,
            ListKind::Cover => self.cover,
            ListKind::Pylon => self.pylon,
        }
    }
}

/// What the join did with one kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KindOutcome {
    /// A null pair: nothing to join.
    Empty,
    /// Spliced in front of the world's list.
    Joined,
    /// The level's start was already in the world's list: a second join, nothing done.
    AlreadyJoined,
}

/// What the join did, per kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JoinOutcome {
    pub navigation: KindOutcome,
    pub cover: KindOutcome,
    pub pylon: KindOutcome,
}

fn data_err(kind: Option<ListKind>, what: &str) -> VmError {
    let text = match kind {
        Some(k) => format!("({} list): {what}", k.name()),
        None => what.to_string(),
    };
    script(text)
}

fn not_ported(kind: Option<ListKind>, what: &str) -> VmError {
    let text = match kind {
        Some(k) => format!("{UNIT} ({} list): {what}", k.name()),
        None => format!("{UNIT}: {what}"),
    };
    NotYet::not_ported(text, RECORD_GAPS).into()
}

fn script(message: String) -> VmError {
    VmError::Script { function: UNIT.to_string(), message: format!("{UNIT}: {message}") }
}

fn require_resident(vm: &Vm, o: ObjRef, what: &str) -> Result<(), VmError> {
    if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) {
        return Err(not_ported(None, what));
    }
    let obj = vm.space.heap.get(o)?;
    if vm.space.classes.get_layout(obj.class).is_some_and(|l| obj.slots.len() < l.slot_count() as usize) {
        return Err(not_ported(None, what));
    }
    Ok(())
}

fn check_not_skipped(vm: &Vm, o: ObjRef, prop: PropId, name: &str) -> Result<(), VmError> {
    let mut cur = Some(o);
    let mut hops = 0usize;
    while let Some(at) = cur {
        if vm.defs.is_skipped_or_inherited(&vm.space, at, prop) {
            return Err(NotYet::not_read(
                format!("{UNIT}: {name} was skipped when decoded"),
                RECORD_GAPS,
            )
            .into());
        }
        hops += 1;
        if hops >= 64 {
            break;
        }
        cur = vm.space.heap.get(at).ok().and_then(|x| x.archetype);
    }
    Ok(())
}

fn is_child_defined(space: &ObjectSpace, class: ClassId, base: ClassId) -> Result<bool, VmError> {
    let mut cur = Some(class);
    let mut steps = 0usize;
    while let Some(c) = cur.filter(|_| steps < 256) {
        steps += 1;
        if c == base {
            return Ok(true);
        }
        let Some(l) = space.classes.get_layout(c) else {
            return Ok(false);
        };
        if !l.is_defined() {
            return Err(NotYet::not_read(
                format!("{UNIT}: class {} is not defined (ancestry cannot be resolved)", l.path().as_str()),
                RECORD_GAPS,
            )
            .into());
        }
        cur = l.super_class();
    }
    Ok(false)
}

/// Object field `name` of `o`, read only (enforcing scalar `array_dim == 1` and decode-skip guards).
fn object_field(vm: &Vm, o: ObjRef, name: &str) -> Result<Option<ObjRef>, VmError> {
    let p = object_prop(&vm.space, o, name)?;
    check_not_skipped(vm, o, p, name)?;
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Object(r) => Ok(*r),
        other => Err(script(format!("{name} holds {}, not an object reference", other.kind_name()))),
    }
}

/// The join is Off only: under Reference it is `NotYet { NotPorted }` (the C++ reference has none).
fn off_only(vm: &Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Err(NotYet::not_ported(format!("{UNIT} under Reference (the C++ reference has none)"), RECORD).into());
    }
    Ok(())
}

/// The six signed object references decoded from a level export's untagged tail (gaps section 1.1, UNVERIFIED).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LevelListRefs {
    pub nav_start: i32,
    pub nav_end: i32,
    pub cover_start: i32,
    pub cover_end: i32,
    pub pylon_start: i32,
    pub pylon_end: i32,
}

struct TailCursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> TailCursor<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn i32(&mut self, what: &str) -> Result<i32, String> {
        let end = self.pos.checked_add(4).ok_or_else(|| format!("{what}: offset overflow"))?;
        let b = self
            .data
            .get(self.pos..end)
            .ok_or_else(|| format!("{what}: level tail truncated at byte {}", self.pos))?;
        self.pos = end;
        Ok(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn count(&mut self, what: &str) -> Result<usize, String> {
        let n = self.i32(what)?;
        usize::try_from(n).map_err(|_| format!("{what}: negative count {n}"))
    }

    fn skip(&mut self, bytes: usize, what: &str) -> Result<(), String> {
        let end = self.pos.checked_add(bytes).ok_or_else(|| format!("{what}: skip overflow"))?;
        if end > self.data.len() {
            return Err(format!(
                "{what}: needs {bytes} bytes at offset {} but tail has {} bytes",
                self.pos,
                self.data.len()
            ));
        }
        self.pos = end;
        Ok(())
    }

    fn skip_n(&mut self, count: usize, elem_bytes: usize, what: &str) -> Result<(), String> {
        let total = count.checked_mul(elem_bytes).ok_or_else(|| format!("{what}: byte count overflow"))?;
        self.skip(total, what)
    }

    fn skip_string(&mut self, what: &str) -> Result<(), String> {
        let raw = self.i32(what)?;
        if raw == 0 {
            return Ok(());
        }
        if raw > 0 {
            let len = usize::try_from(raw).map_err(|_| format!("{what}: bad string length {raw}"))?;
            self.skip(len, what)
        } else {
            let units = usize::try_from(i64::from(raw).unsigned_abs())
                .map_err(|_| format!("{what}: bad UTF-16 string length {raw}"))?;
            self.skip_n(units, 2, what)
        }
    }

    fn skip_bulk_array(&mut self, what: &str) -> Result<(), String> {
        let elem_size = self.count(what)?;
        let elem_count = self.count(what)?;
        self.skip_n(elem_count, elem_size, what)
    }
}

/// Decodes the leading level tail prefix up through `GameSequences[]` (sections 1-3 of `ULevel::Serialize`).
/// When `allow_minimal_synthetic` is true and the tail ends immediately after `URL.Protocol` (as in minimal
/// synthetic test fixtures), returns `Ok(Vec::new())` with `cur` at EOF.
fn decode_tail_through_game_sequences(
    pkg: &Package,
    level: i32,
    cur: &mut TailCursor<'_>,
    allow_minimal_synthetic: bool,
) -> Result<Vec<i32>, String> {
    // 1. Level base actor list.
    let owner = cur.i32("Actors.Owner")?;
    if owner != level {
        return Err(format!("level tail Actors owner is {owner}, expected {level}"));
    }
    let actor_count = cur.count("Actors.Count")?;
    cur.skip_n(actor_count, 4, "Actors")?;

    // 2. Level URL: Protocol, Host, Map, Portal, Options[], Port, Valid.
    cur.skip_string("URL.Protocol")?;
    if allow_minimal_synthetic && cur.pos == cur.data.len() {
        return Ok(Vec::new());
    }
    for field in ["URL.Host", "URL.Map", "URL.Portal"] {
        cur.skip_string(field)?;
    }
    let opt_count = cur.count("URL.Options")?;
    for _ in 0..opt_count {
        cur.skip_string("URL.Options[i]")?;
    }
    cur.skip(8, "URL.Port+Valid")?;

    // 3. BSP model and sequences: Model, ModelComponents[], GameSequences[].
    cur.skip(4, "Model")?;
    let mc_count = cur.count("ModelComponents")?;
    cur.skip_n(mc_count, 4, "ModelComponents")?;
    let gs_count = cur.count("GameSequences")?;
    let gs_bytes = gs_count
        .checked_mul(4)
        .ok_or_else(|| "GameSequences: byte count overflow".to_string())?;
    let gs_end = cur
        .pos
        .checked_add(gs_bytes)
        .ok_or_else(|| "GameSequences: offset overflow".to_string())?;
    if gs_end > cur.data.len() {
        return Err(format!(
            "GameSequences: needs {gs_bytes} bytes at offset {} but tail has {} bytes",
            cur.pos,
            cur.data.len()
        ));
    }
    let mut sequences = Vec::with_capacity(gs_count);
    for _ in 0..gs_count {
        let r = cur.i32("GameSequences[i]")?;
        if r != 0 {
            if r < 0 {
                return Err(format!("GameSequences entry ({r}) is an import reference, expected an export of the level"));
            }
            pkg.object(r).map_err(|e| format!("GameSequences entry ({r}): {e}"))?;
            sequences.push(r);
        }
    }
    Ok(sequences)
}

/// Structurally decodes `GameSequences[]` (export indices of root `Engine.Sequence` / `Main_Sequence` objects)
/// from level export `level`'s untagged tail in `pkg` (UNVERIFIED in game).
/// Returns an empty list for minimal synthetic level fixtures that terminate immediately after `URL.Protocol`.
pub fn decode_level_game_sequences(pkg: &Package, level: i32) -> Result<Vec<i32>, String> {
    let object = pkg.object(level).map_err(|e| e.to_string())?;
    let start = usize::try_from(object.offset).map_err(|_| "negative export offset".to_string())?;
    let size = usize::try_from(object.size).map_err(|_| "negative export size".to_string())?;
    let tagged = props::read_tagged(pkg, level, PropertyPrefix::Ordinary.bytes(), &NoArrayTypes)
        .map_err(|e| e.to_string())?;
    let end = start.checked_add(size).ok_or_else(|| "export end overflow".to_string())?;
    let tail_start = start.checked_add(tagged.end).ok_or_else(|| "tail start overflow".to_string())?;
    let tail = pkg.data.get(tail_start..end).ok_or_else(|| "level tail past package data".to_string())?;

    let mut cur = TailCursor::new(tail);
    decode_tail_through_game_sequences(pkg, level, &mut cur, true)
}

/// Structurally decodes the six navigation, cover, and pylon list references from level export `level`'s untagged
/// tail in `pkg` (`NATIVE_WORLD_NAV_DATASTORE_LEVELUP_AND_PATH_NAME_GAPS.md` section 1.1, UNVERIFIED in game).
/// Every count, element size, and skip length is bounds-checked against the export slice before advancing.
pub fn decode_level_list_refs(pkg: &Package, level: i32) -> Result<LevelListRefs, String> {
    let object = pkg.object(level).map_err(|e| e.to_string())?;
    let start = usize::try_from(object.offset).map_err(|_| "negative export offset".to_string())?;
    let size = usize::try_from(object.size).map_err(|_| "negative export size".to_string())?;
    let tagged = props::read_tagged(pkg, level, PropertyPrefix::Ordinary.bytes(), &NoArrayTypes)
        .map_err(|e| e.to_string())?;
    let end = start.checked_add(size).ok_or_else(|| "export end overflow".to_string())?;
    let tail_start = start.checked_add(tagged.end).ok_or_else(|| "tail start overflow".to_string())?;
    let tail = pkg.data.get(tail_start..end).ok_or_else(|| "level tail past package data".to_string())?;

    let mut cur = TailCursor::new(tail);
    let _sequences = decode_tail_through_game_sequences(pkg, level, &mut cur, false)?;

    // 4. Texture streaming instance maps.
    let tmap_count = cur.count("TextureToInstancesMap")?;
    for _ in 0..tmap_count {
        cur.skip(4, "TextureToInstancesMap.Key")?;
        let inner = cur.count("TextureToInstancesMap.Instances")?;
        cur.skip_n(inner, 20, "TextureToInstancesMap.Instances")?;
    }
    if pkg.version > 796 {
        let dmap_count = cur.count("DynamicTextureInstances")?;
        for _ in 0..dmap_count {
            cur.skip(4, "DynamicTextureInstances.Key")?;
            let inner = cur.count("DynamicTextureInstances.Instances")?;
            cur.skip_n(inner, 32, "DynamicTextureInstances.Instances")?;
        }
    }

    // 5. Byte-skipped block (version > 680).
    if pkg.version > 680 {
        let skip_bytes = cur.count("ByteSkippedBlock")?;
        cur.skip(skip_bytes, "ByteSkippedBlock")?;
    }

    // 6. Cached physics data.
    cur.skip_bulk_array("CachedPhysBSPData")?;
    let sm_map = cur.count("CachedPhysSMDataMap")?;
    cur.skip_n(sm_map, 20, "CachedPhysSMDataMap")?;
    let sm_store_outer = cur.count("CachedPhysSMDataStore")?;
    for _ in 0..sm_store_outer {
        let sm_store_inner = cur.count("CachedPhysSMDataStore[i]")?;
        for _ in 0..sm_store_inner {
            cur.skip_bulk_array("CachedPhysSMDataStore[i][j]")?;
        }
    }
    let per_tri_map = cur.count("CachedPhysPerTriSMDataMap")?;
    cur.skip_n(per_tri_map, 20, "CachedPhysPerTriSMDataMap")?;
    let per_tri_store = cur.count("CachedPhysPerTriSMDataStore")?;
    for _ in 0..per_tri_store {
        cur.skip_bulk_array("CachedPhysPerTriSMDataStore[i]")?;
    }
    cur.skip(8, "CachedPhysVersions")?;

    // 7. Force-stream textures.
    let force_tex = cur.count("ForceStreamTextures")?;
    cur.skip_n(force_tex, 8, "ForceStreamTextures")?;

    // 8. Cached convex BSP data (version > 689).
    if pkg.version > 689 {
        let convex = cur.count("CachedConvexBSPData")?;
        for _ in 0..convex {
            cur.skip_bulk_array("CachedConvexBSPData[i]")?;
        }
        cur.skip(4, "CachedConvexBSPDataVersion")?;
    }

    // 9. Six list references (NavStart/End, CoverStart/End, PylonStart/End for version > 584).
    let nav_start = cur.i32("NavListStart")?;
    let nav_end = cur.i32("NavListEnd")?;
    let cover_start = cur.i32("CoverListStart")?;
    let cover_end = cur.i32("CoverListEnd")?;
    let (pylon_start, pylon_end) = if pkg.version > 584 {
        (cur.i32("PylonListStart")?, cur.i32("PylonListEnd")?)
    } else {
        (0, 0)
    };

    for (label, r) in [
        ("NavListStart", nav_start),
        ("NavListEnd", nav_end),
        ("CoverListStart", cover_start),
        ("CoverListEnd", cover_end),
        ("PylonListStart", pylon_start),
        ("PylonListEnd", pylon_end),
    ] {
        if r != 0 {
            if r < 0 {
                return Err(format!("{label} ({r}) is an import reference, expected an export of the level"));
            }
            pkg.object(r).map_err(|e| format!("{label} ({r}): {e}"))?;
        }
    }

    Ok(LevelListRefs { nav_start, nav_end, cover_start, cover_end, pylon_start, pylon_end })
}

/// The level's three list pairs, structurally decoded from its untagged tail (gaps section 1.1, UNVERIFIED in game).
/// Writes and loads nothing.
pub fn level_list_pairs(vm: &Vm, level: ObjRef) -> Result<LevelLists, VmError> {
    let entry = vm.space.heap.get(level)?;
    let (package, index) = match entry.origin {
        Origin::Export { package, index } | Origin::Resource { package, index } if index > 0 => (package, index),
        _ => return Err(script(format!("{PAIRS}: level object has no package export tail"))),
    };
    let pkg = vm.defs.packages().get(package);
    let refs = decode_level_list_refs(pkg, index).map_err(|e| script(format!("{PAIRS}: {e}")))?;

    let resolve_resident = |label: &str, r: i32| -> Result<Option<ObjRef>, VmError> {
        if r == 0 {
            return Ok(None);
        }
        let mut found = None;
        for o in vm.space.heap.handles() {
            let obj = vm.space.heap.get(o)?;
            if matches!(
                obj.origin,
                Origin::Export { package: p, index: i } | Origin::Resource { package: p, index: i }
                    if p == package && i == r
            ) {
                found = Some(o);
                break;
            }
        }
        let Some(handle) = found else {
            return Err(not_ported(None, &format!("{label} export {r} is not placed in the heap")));
        };
        require_resident(vm, handle, &format!("{label} export {r} is not resident (a load is a write)"))?;
        Ok(Some(handle))
    };

    Ok(LevelLists {
        navigation: ListPair {
            start: resolve_resident("NavListStart", refs.nav_start)?,
            end: resolve_resident("NavListEnd", refs.nav_end)?,
        },
        cover: ListPair {
            start: resolve_resident("CoverListStart", refs.cover_start)?,
            end: resolve_resident("CoverListEnd", refs.cover_end)?,
        },
        pylon: ListPair {
            start: resolve_resident("PylonListStart", refs.pylon_start)?,
            end: resolve_resident("PylonListEnd", refs.pylon_end)?,
        },
    })
}

/// The join of `level` onto the world whose `WorldInfo` is `world_info`: the level's pairs ([`level_list_pairs`]),
/// then [`join_level_lists`]. The entry point the bring-up calls (module documentation).
pub fn join_level(vm: &mut Vm, world_info: ObjRef, level: ObjRef) -> Result<JoinOutcome, VmError> {
    off_only(vm)?;
    let lists = level_list_pairs(vm, level)?;
    join_level_lists(vm, world_info, &lists)
}

/// One kind's plan, from the preflight.
enum Plan {
    Empty,
    AlreadyJoined,
    Join { start: ObjRef, end: ObjRef, head: Option<ObjRef>, head_field: PropId, link_field: PropId },
}

/// Joins `lists` onto the world's lists on `world_info` (module documentation): every kind checked first, then the
/// splices. Off only.
pub fn join_level_lists(vm: &mut Vm, world_info: ObjRef, lists: &LevelLists) -> Result<JoinOutcome, VmError> {
    off_only(vm)?;
    {
        let space = &vm.space;
        let world_info_class = space.classes.by_path("Engine.WorldInfo");
        let class = space.heap.get(world_info)?.class;
        let ok = match world_info_class {
            Some(w) => is_child_defined(space, class, w)?,
            None => false,
        };
        if !ok {
            return Err(script(format!("{} is not a WorldInfo", space.classes.layout(class).path())));
        }
    }
    require_resident(vm, world_info, "WorldInfo is not resident (a load is a write)")?;
    // 1. The preflight, every kind, reads only.
    let mut plans = Vec::with_capacity(3);
    for kind in ListKind::ALL {
        plans.push(check(vm, world_info, kind, lists.pair(kind))?);
    }
    let already = plans.iter().any(|p| matches!(p, Plan::AlreadyJoined));
    let fresh = plans.iter().any(|p| matches!(p, Plan::Join { .. }));
    if already && fresh {
        return Err(data_err(None, PARTLY_JOINED));
    }
    // 2. The splices, in kind order.
    let mut outcome = [KindOutcome::Empty; 3];
    for (i, plan) in plans.into_iter().enumerate() {
        outcome[i] = match plan {
            Plan::Empty => KindOutcome::Empty,
            Plan::AlreadyJoined => KindOutcome::AlreadyJoined,
            Plan::Join { start, end, head, head_field, link_field } => {
                vm.space.write(end, PropAddr::scalar(link_field), Value::Object(head))?;
                vm.space.write(world_info, PropAddr::scalar(head_field), Value::Object(Some(start)))?;
                KindOutcome::Joined
            }
        };
    }
    Ok(JoinOutcome { navigation: outcome[0], cover: outcome[1], pylon: outcome[2] })
}

/// The preflight of one kind (module documentation, step 1). Reads only.
fn check(vm: &Vm, world_info: ObjRef, kind: ListKind, pair: ListPair) -> Result<Plan, VmError> {
    let space = &vm.space;
    let (start, end) = match (pair.start, pair.end) {
        (None, None) => return Ok(Plan::Empty),
        (Some(s), Some(e)) => (s, e),
        _ => return Err(data_err(Some(kind), HALF)),
    };
    let base = space.classes.by_path(kind.class_path()).ok_or_else(|| not_ported(Some(kind), KIND_CLASS))?;
    let of_kind = |o: ObjRef| -> Result<(), VmError> {
        let class: ClassId = space.heap.get(o)?.class;
        if !is_child_defined(space, class, base)? {
            return Err(data_err(Some(kind), NOT_OF_KIND));
        }
        require_resident(vm, o, "list entry is not resident (a load is a write)")
    };
    // The world's list of this kind.
    let head = object_field(vm, world_info, kind.head())?;
    let mut world: DetSet<ObjRef> = DetSet::new();
    let mut cur = head;
    while let Some(o) = cur {
        if !world.insert(o) {
            return Err(data_err(Some(kind), WORLD_LOOP));
        }
        of_kind(o)?;
        cur = object_field(vm, o, kind.link())?;
    }
    if world.contains(&start) {
        return Ok(Plan::AlreadyJoined);
    }
    // The level's chain, from its start to its end.
    let mut walked: DetSet<ObjRef> = DetSet::new();
    let mut cur = start;
    loop {
        of_kind(cur)?;
        if !walked.insert(cur) {
            return Err(data_err(Some(kind), LOOP));
        }
        if world.contains(&cur) {
            return Err(data_err(Some(kind), SHARED));
        }
        let next = object_field(vm, cur, kind.link())?;
        if cur == end {
            if next.is_some() {
                return Err(data_err(Some(kind), PAST_END));
            }
            break;
        }
        cur = next.ok_or_else(|| data_err(Some(kind), MISSES_END))?;
    }
    // The two writes, checked against their fields' declared classes (review r1 of #544).
    let head_field = object_prop(space, world_info, kind.head())?;
    let link_field = object_prop(space, end, kind.link())?;
    let fits = |o: ObjRef, field: PropId| -> Result<(), VmError> {
        let Some(PropKind::Object { class: declared }) = space.classes.decl(field).map(|d| &d.kind) else {
            return Err(script("a list field that is not an object property".to_string()));
        };
        if is_child_defined(space, space.heap.get(o)?.class, *declared)? { Ok(()) } else { Err(data_err(Some(kind), DECLARED)) }
    };
    fits(start, head_field)?;
    if let Some(h) = head {
        fits(h, link_field)?;
    }
    space
        .heap
        .check_write_in(&space.classes, end, PropAddr::scalar(link_field), &[], &Value::Object(head))?;
    space
        .heap
        .check_write_in(&space.classes, world_info, PropAddr::scalar(head_field), &[], &Value::Object(Some(start)))?;
    Ok(Plan::Join { start, end, head, head_field, link_field })
}

/// The id of `o`'s scalar (`array_dim == 1`) object field `name`.
fn object_prop(space: &ObjectSpace, o: ObjRef, name: &str) -> Result<PropId, VmError> {
    let class = space.heap.get(o)?.class;
    let prop = space
        .prop(class, name)
        .ok_or_else(|| script(format!("{} declares no {name}", space.classes.layout(class).path())))?;
    let decl = space.classes.decl(prop).ok_or_else(|| script(format!("{name} has no declaration")))?;
    if decl.array_dim != 1 {
        return Err(script(format!("{name} has array_dim {}, expected scalar (1)", decl.array_dim)));
    }
    Ok(prop)
}

#[cfg(test)]
#[path = "nav_join_tests.rs"]
mod tests;
