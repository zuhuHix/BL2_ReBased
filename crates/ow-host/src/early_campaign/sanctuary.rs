//! `Sanctuary_P` cooked anchors, initializer & arrival helpers.
//! Split from `early_campaign.rs` (AI-assisted (Antigravity / Gemini Helium)).
//! First-time Sanctuary arrival trigger chain, Lt. Davis gate choreography, and hub NPC
//! availability polish: AI-assisted (Antigravity / Gemini Helium Medium).
//!
//! Cooked anchor coordinates below come from static read-only inspection of installed
//! `Sanctuary_P.upk` / `Sanctuary_Dynamic.upk` exports; live-game runtime parity remains
//! **`UNVERIFIED`** (`AGENTS.md` rule 7).

use super::*;

/// UE3 rotator units to radians factor (`2*PI / 65536`).
const UE3_ROT_TO_RAD: f32 = std::f32::consts::TAU / 65536.0;

/// Cooked `Sanctuary_P` `LevelTravelStation_1` (`SanctuaryToIce`) location (**UNVERIFIED** live).
const SANCTUARY_ARRIVAL_STATION_LOC_UU: [f32; 3] = [-4584.7, -10814.2, 2423.1];
/// Cooked `SanctuaryToIce` `Dest_3` base location (**UNVERIFIED** live).
const SANCTUARY_ARRIVAL_DEST_LOC_UU: [f32; 3] = [-4584.7, -10814.2, 2473.1];
/// Cooked `SanctuaryToIce` `ExitPoints[0]` (`_12`) primary arrival spawn (**UNVERIFIED** live).
const SANCTUARY_ARRIVAL_EXIT_12_LOC_UU: [f32; 3] = [-4558.0, -10646.3, 2525.2];
/// Cooked `SanctuaryToIce` `ExitPoints[1]` (`_13`) secondary arrival spawn (**UNVERIFIED** live).
const SANCTUARY_ARRIVAL_EXIT_13_LOC_UU: [f32; 3] = [-4425.9, -10753.4, 2523.9];
/// Cooked `SanctuaryToIce` arrival yaw in UE3 rotator units (`9280`, **UNVERIFIED** live).
const SANCTUARY_ARRIVAL_YAW_ROT: i32 = 9280;

/// Cooked Sanctuary respawn station `Dest_1` location and yaw (`27328`, **UNVERIFIED** live).
const SANCTUARY_RESPAWN_DEST_LOC_UU: [f32; 3] = [-2257.6, -9872.5, 2671.4];
const SANCTUARY_RESPAWN_YAW_ROT: i32 = 27328;

/// Cooked Sanctuary Fast Travel station `Dest_0` location and yaw (`16384`, **UNVERIFIED** live).
const SANCTUARY_FT_DEST_LOC_UU: [f32; 3] = [8194.2, 2782.6, 3678.3];
const SANCTUARY_FT_YAW_ROT: i32 = 16384;

/// Cooked Lt. Davis-archetype guard `WillowAIPawn_36` (`Pawn_ResistanceFighter`, **UNVERIFIED** live).
const SANCTUARY_LT_DAVIS_LOC_UU: [f32; 3] = [-554.7, -6762.9, 2803.7];
/// Cooked `SanctuaryGate` interactive object location (**UNVERIFIED** live).
const SANCTUARY_GATE_IO_LOC_UU: [f32; 3] = [-98.9, -6960.9, 2748.0];
/// Cooked Scooter garage doors (`InterpActor_42` / `InterpActor_43`) open duration (**UNVERIFIED** live).
const SANCTUARY_SCOOTER_GARAGE_DOOR_DURATION_SEC: f32 = 3.0;

/// Mission ID for *Welcome to Sanctuary* (`M_Ep4_WelcomeToSanctuary`, `plot=True`,
/// `XPReward_04_Large`, `CashReward_01_Smallest`; **UNVERIFIED** host stand-in).
const MISSION_WELCOME_TO_SANCTUARY: &str = "welcome_to_sanctuary";
/// Stand-in reward stand-ins matching cooked reward tier labels (**UNVERIFIED** host values).
const WELCOME_TO_SANCTUARY_XP_REWARD: u32 = 450;
const WELCOME_TO_SANCTUARY_CASH_REWARD: u32 = 85;

// Idempotent story flags for the cooked `Sanctuary_Dynamic.upk` arrival trigger chain:
// `WillowTrigger_12` -> `_25` (`DavisMoonshots`) -> `_7` (`Opengate`) -> `_27` (`Welcome`)
// -> `_28` (`Jack`) -> `_15` (`Overhere`) -> `_17` (Crimson Raiders HQ).
const FLAG_SANC_ARRIVAL_TRIGGER_12: &str = "sanctuary_arrival_trigger_12";
const FLAG_SANC_ARRIVAL_DAVIS_MOONSHOTS: &str = "sanctuary_arrival_davis_moonshots";
const FLAG_SANC_ARRIVAL_OPEN_GATE: &str = "sanctuary_arrival_open_gate";
const FLAG_SANC_ARRIVAL_WELCOME: &str = "sanctuary_arrival_welcome";
const FLAG_SANC_ARRIVAL_JACK_BROADCAST: &str = "sanctuary_arrival_jack_broadcast";
const FLAG_SANC_ARRIVAL_OVER_HERE: &str = "sanctuary_arrival_over_here";
const FLAG_SANC_ARRIVAL_HQ_ENTERED: &str = "sanctuary_arrival_hq_entered";
const FLAG_SANC_ARRIVAL_SCOOTER_DOORS_OPEN: &str = "sanctuary_arrival_scooter_doors_open";
const FLAG_SANC_ARRIVAL_FREE_ROAM_READY: &str = "sanctuary_arrival_free_roam_ready";

const DOOR_TAG_SANCTUARY_MAIN_GATE: &str = "sanctuary_gate";
const DOOR_TAG_SANCTUARY_MAIN_GATE_IO: &str = "SanctuaryGate";
const DOOR_TAG_SCOOTER_GARAGE_L: &str = "InterpActor_42";
const DOOR_TAG_SCOOTER_GARAGE_R: &str = "InterpActor_43";
const DOOR_TAG_SCOOTER_GARAGE_ALIAS: &str = "scooter_garage";

/// World-space actor pose (`location_uu` + UE3 `yaw_rad`) discovered dynamically from cooked map
/// packages (**UNVERIFIED** host anchor mapping; zero hardcoded map coordinates).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CookedAnchorPose {
    pub location_uu: [f32; 3],
    pub yaw_rad: f32,
}

impl CookedAnchorPose {
    /// Constructs a new pose with `location_uu` and `yaw_rad`.
    pub const fn new(location_uu: [f32; 3], yaw_rad: f32) -> Self {
        Self { location_uu, yaw_rad }
    }

    /// Returns `Some(sanitized)` iff `location_uu` is finite, clamping non-finite `yaw_rad` to `0.0`.
    pub fn sanitized(self) -> Option<Self> {
        if !is_finite_vec3(self.location_uu) {
            return None;
        }
        Some(Self {
            location_uu: self.location_uu,
            yaw_rad: if self.yaw_rad.is_finite() { self.yaw_rad } else { 0.0 },
        })
    }
}

/// Dynamically discovered runtime world-space NPC poses, Firing Range waypoint, and ambient patrol
/// loops for Sanctuary (`Sanctuary_Dynamic.upk` + `Sanctuary_Combat.upk`; AI-assisted
/// (Antigravity / Gemini 4 Neon); **UNVERIFIED** host anchor mapping; zero hardcoded coordinates).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CookedSanctuaryAnchors {
    /// Placed `WillowAIPawn` matching Marcus (`Pawn_Marcus`).
    pub marcus: Option<CookedAnchorPose>,
    /// Placed `WillowAIPawn` matching Sir Hammerlock (`Pawn_Hammerlock`).
    pub hammerlock: Option<CookedAnchorPose>,
    /// Placed `WillowAIPawn` matching Claptrap (`Pawn_ClapTrap`).
    pub claptrap: Option<CookedAnchorPose>,
    /// Placed `WillowAIPawn` matching Roland (`Pawn_RolandNPC`).
    pub roland: Option<CookedAnchorPose>,
    /// Placed `WillowAIPawn` matching Lilith (`Pawn_LilithNPC`).
    pub lilith: Option<CookedAnchorPose>,
    /// Placed `WillowAIPawn` matching Patricia Tannis (`Pawn_TannisNPC`).
    pub tannis: Option<CookedAnchorPose>,
    /// Placed `WillowAIPawn` matching Dr. Zed (`Pawn_Zed`).
    pub zed: Option<CookedAnchorPose>,
    /// Placed `PopulationOpportunityDen` / `WillowAIPawn` matching Scooter (`Pop_Scooter`).
    pub scooter: Option<CookedAnchorPose>,
    /// Placed `WillowPopulationOpportunityPoint` / `PopulationOpportunityDen` / `WillowAIPawn`
    /// matching Moxxi (`Pop_Moxxi`).
    pub moxxi: Option<CookedAnchorPose>,
    /// Placed `WillowPopulationOpportunityPoint` / `PopulationOpportunityDen` / `WillowAIPawn`
    /// matching Crazy Earl (`CrazyEarl_BlackMarket`).
    pub crazy_earl: Option<CookedAnchorPose>,
    /// Placed `WillowWaypoint_9` Firing Range anchor (`Sanctuary_Dynamic.upk`).
    pub firing_range_anchor: Option<CookedAnchorPose>,
    /// Directed ambient patrol loops (`>= 2` waypoints each) reconstructed from `Sanctuary_Combat`
    /// `WillowAIMoveNode` `NextNodes` / `PreviousNodes` links (`94-95 uu/s`, **UNVERIFIED**).
    pub patrol_loops: Vec<Vec<[f32; 3]>>,
}

impl CookedSanctuaryAnchors {
    /// Returns a copy with any non-finite pose or waypoint removed.
    pub fn sanitized(self) -> Self {
        let patrol_loops = self
            .patrol_loops
            .into_iter()
            .map(|pts| {
                pts.into_iter()
                    .filter(|p| is_finite_vec3(*p))
                    .collect::<Vec<_>>()
            })
            .filter(|pts| pts.len() >= 2)
            .collect();
        Self {
            marcus: self.marcus.and_then(CookedAnchorPose::sanitized),
            hammerlock: self.hammerlock.and_then(CookedAnchorPose::sanitized),
            claptrap: self.claptrap.and_then(CookedAnchorPose::sanitized),
            roland: self.roland.and_then(CookedAnchorPose::sanitized),
            lilith: self.lilith.and_then(CookedAnchorPose::sanitized),
            tannis: self.tannis.and_then(CookedAnchorPose::sanitized),
            zed: self.zed.and_then(CookedAnchorPose::sanitized),
            scooter: self.scooter.and_then(CookedAnchorPose::sanitized),
            moxxi: self.moxxi.and_then(CookedAnchorPose::sanitized),
            crazy_earl: self.crazy_earl.and_then(CookedAnchorPose::sanitized),
            firing_range_anchor: self
                .firing_range_anchor
                .and_then(CookedAnchorPose::sanitized),
            patrol_loops,
        }
    }

    /// Returns `true` when at least one finite NPC pose, Firing Range anchor, or patrol loop is set.
    pub fn has_any(&self) -> bool {
        self.npc_count() > 0
            || self
                .firing_range_anchor
                .is_some_and(|p| is_finite_vec3(p.location_uu))
            || self
                .patrol_loops
                .iter()
                .any(|l| l.iter().filter(|p| is_finite_vec3(**p)).count() >= 2)
    }

    /// Counts how many of the 10 named Sanctuary NPC poses are populated with finite coordinates.
    pub fn npc_count(&self) -> usize {
        [
            self.marcus,
            self.hammerlock,
            self.claptrap,
            self.roland,
            self.lilith,
            self.tannis,
            self.zed,
            self.scooter,
            self.moxxi,
            self.crazy_earl,
        ]
        .into_iter()
        .filter(|opt| opt.is_some_and(|p| is_finite_vec3(p.location_uu)))
        .count()
    }
}

pub(super) struct SanctuaryMoveNodeCandidate {
    pub(super) sort_key: String,
    pub(super) obj_path_lower: String,
    pub(super) location_uu: [f32; 3],
    pub(super) prev_keys: Vec<(String, String)>,
    pub(super) next_keys: Vec<(String, String)>,
}

#[derive(Default)]
pub(super) struct SanctuaryAnchorCandidates {
    pub(super) marcus: Vec<(String, CookedAnchorPose)>,
    pub(super) hammerlock: Vec<(String, CookedAnchorPose)>,
    pub(super) claptrap: Vec<(String, CookedAnchorPose)>,
    pub(super) roland: Vec<(String, CookedAnchorPose)>,
    pub(super) lilith: Vec<(String, CookedAnchorPose)>,
    pub(super) tannis: Vec<(String, CookedAnchorPose)>,
    pub(super) zed: Vec<(String, CookedAnchorPose)>,
    pub(super) scooter: Vec<(String, CookedAnchorPose)>,
    pub(super) moxxi: Vec<(String, CookedAnchorPose)>,
    pub(super) crazy_earl: Vec<(String, CookedAnchorPose)>,
    pub(super) firing_range_anchor: Vec<(String, CookedAnchorPose)>,
    pub(super) move_nodes: Vec<SanctuaryMoveNodeCandidate>,
}

pub(super) fn extract_sanctuary_patrol_loops(mut raw_nodes: Vec<SanctuaryMoveNodeCandidate>) -> Vec<Vec<[f32; 3]>> {
    raw_nodes.sort_by(|a, b| a.sort_key.cmp(&b.sort_key));
    raw_nodes.dedup_by(|a, b| a.sort_key == b.sort_key);
    let n = raw_nodes.len();
    if n < 2 {
        return Vec::new();
    }

    let mut by_sort_key: DetMap<String, usize> = DetMap::new();
    let mut by_obj_path: DetMap<String, usize> = DetMap::new();
    for (idx, node) in raw_nodes.iter().enumerate() {
        by_sort_key.insert(node.sort_key.clone(), idx);
        by_obj_path.entry(node.obj_path_lower.clone()).or_insert(idx);
    }

    let resolve_ref = |(sk, pl): &(String, String)| -> Option<usize> {
        by_sort_key
            .get(sk)
            .copied()
            .or_else(|| by_obj_path.get(pl).copied())
    };

    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut in_degree: Vec<usize> = vec![0; n];
    for (idx, node) in raw_nodes.iter().enumerate() {
        for next_ref in &node.next_keys {
            if let Some(target) = resolve_ref(next_ref)
                && target != idx
                && !adj[idx].contains(&target)
            {
                adj[idx].push(target);
                in_degree[target] += 1;
            }
        }
        for prev_ref in &node.prev_keys {
            if let Some(src) = resolve_ref(prev_ref)
                && src != idx
                && !adj[src].contains(&idx)
            {
                adj[src].push(idx);
                in_degree[idx] += 1;
            }
        }
    }
    for neighbors in &mut adj {
        neighbors.sort_unstable();
    }

    let mut used = vec![false; n];
    let mut loops: Vec<Vec<[f32; 3]>> = Vec::new();

    // Pass 1: Trace directed cycles (`u -> ... -> u`) greedily in deterministic sorted order.
    for start in 0..n {
        if used[start] || adj[start].is_empty() {
            continue;
        }
        let mut chain = vec![start];
        let mut in_chain = vec![false; n];
        in_chain[start] = true;
        let mut cur = start;
        let mut closed = false;
        for _ in 0..n {
            if adj[cur].contains(&start) && chain.len() >= 2 {
                closed = true;
                break;
            }
            let next = adj[cur]
                .iter()
                .copied()
                .find(|&v| !used[v] && !in_chain[v]);
            match next {
                Some(v) => {
                    in_chain[v] = true;
                    chain.push(v);
                    cur = v;
                }
                None => {
                    // Check if we can close a sub-cycle back to an earlier node in `chain`.
                    if let Some(back_pos) = chain
                        .iter()
                        .position(|&earlier| adj[cur].contains(&earlier))
                        && chain.len() - back_pos >= 2
                    {
                        chain.drain(0..back_pos);
                        closed = true;
                    }
                    break;
                }
            }
        }
        if closed && chain.len() >= 2 {
            let mut pts = Vec::with_capacity(chain.len());
            for &u in &chain {
                used[u] = true;
                pts.push(raw_nodes[u].location_uu);
            }
            loops.push(pts);
        }
    }

    // Pass 2: Capture remaining directed chains (`>= 2` waypoints), preferring chain heads.
    let mut start_order: Vec<usize> = (0..n).filter(|&i| !used[i] && !adj[i].is_empty()).collect();
    start_order.sort_by_key(|&i| (in_degree[i], i));
    for start in start_order {
        if used[start] || adj[start].is_empty() {
            continue;
        }
        let mut chain = vec![start];
        used[start] = true;
        let mut cur = start;
        for _ in 0..n {
            let next = adj[cur].iter().copied().find(|&v| !used[v]);
            match next {
                Some(v) => {
                    used[v] = true;
                    chain.push(v);
                    cur = v;
                }
                None => break,
            }
        }
        if chain.len() >= 2 {
            loops.push(chain.into_iter().map(|u| raw_nodes[u].location_uu).collect());
        }
    }

    loops
}

impl SanctuaryAnchorCandidates {
    pub(super) fn finalize(mut self) -> CookedSanctuaryAnchors {
        let pick = |list: &mut Vec<(String, CookedAnchorPose)>| -> Option<CookedAnchorPose> {
            list.sort_by(|a, b| a.0.cmp(&b.0));
            list.first().map(|(_, pose)| *pose)
        };
        let patrol_loops = extract_sanctuary_patrol_loops(self.move_nodes);
        CookedSanctuaryAnchors {
            marcus: pick(&mut self.marcus),
            hammerlock: pick(&mut self.hammerlock),
            claptrap: pick(&mut self.claptrap),
            roland: pick(&mut self.roland),
            lilith: pick(&mut self.lilith),
            tannis: pick(&mut self.tannis),
            zed: pick(&mut self.zed),
            scooter: pick(&mut self.scooter),
            moxxi: pick(&mut self.moxxi),
            crazy_earl: pick(&mut self.crazy_earl),
            firing_range_anchor: pick(&mut self.firing_range_anchor),
            patrol_loops,
        }
        .sanitized()
    }
}

pub(super) fn scan_package_for_sanctuary_anchors(pkg: &Package, out: &mut SanctuaryAnchorCandidates) {
    let pkg_key = pkg.name.to_ascii_lowercase();
    let count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);
    for idx in 1..=count {
        let Ok(exp) = pkg.object(idx) else {
            continue;
        };
        if exp.class == 0 {
            continue;
        }
        let Ok(obj_path) = pkg.path_of(idx) else {
            continue;
        };
        if is_default_subobject_path(&obj_path) {
            continue;
        }
        let Ok(class_path) = pkg.path_of(exp.class) else {
            continue;
        };
        let class_short = class_path.rsplit('.').next().unwrap_or(&class_path);
        let is_ai_pawn = class_short.eq_ignore_ascii_case("WillowAIPawn");
        let is_ai_move_node = class_short.eq_ignore_ascii_case("WillowAIMoveNode");
        let is_waypoint = class_short.eq_ignore_ascii_case("WillowWaypoint");
        let is_pop_anchor = matches!(
            class_short,
            "PopulationOpportunityDen"
                | "WillowPopulationOpportunityDen"
                | "PopulationOpportunityPoint"
                | "WillowPopulationOpportunityPoint"
                | "WillowPopulationPoint"
                | "PopulationPoint"
        );
        if !is_ai_pawn && !is_pop_anchor && !is_ai_move_node && !is_waypoint {
            continue;
        }

        let Some(entries) = (if is_ai_move_node {
            read_move_node_props(pkg, idx)
        } else {
            read_placed_actor_props(pkg, idx)
        }) else {
            continue;
        };
        let Some(location) = anchor_prop_vec3(&entries, "Location") else {
            continue;
        };
        let yaw_rad = anchor_prop_rotator_yaw_rad(&entries, "Rotation");
        let pose = CookedAnchorPose::new(location, yaw_rad);
        let obj_path_lower = obj_path.to_ascii_lowercase();
        let obj_leaf_lower = obj_path_lower.rsplit('.').next().unwrap_or(&obj_path_lower);
        let sort_key = format!("{pkg_key}:{obj_path_lower}");

        if is_waypoint {
            if obj_leaf_lower == "willowwaypoint_9" {
                out.firing_range_anchor.push((sort_key, pose));
            }
            continue;
        }

        if is_ai_move_node {
            let mut prev_keys = Vec::new();
            for prev_ref in anchor_prop_object_refs(&entries, "PreviousNodes") {
                if let Ok(prev_path) = pkg.path_of(prev_ref)
                    && !prev_path.is_empty()
                {
                    let pl = prev_path.to_ascii_lowercase();
                    prev_keys.push((format!("{pkg_key}:{pl}"), pl));
                }
            }
            let mut next_keys = Vec::new();
            for next_ref in anchor_prop_object_refs(&entries, "NextNodes") {
                if let Ok(next_path) = pkg.path_of(next_ref)
                    && !next_path.is_empty()
                {
                    let nl = next_path.to_ascii_lowercase();
                    next_keys.push((format!("{pkg_key}:{nl}"), nl));
                }
            }
            out.move_nodes.push(SanctuaryMoveNodeCandidate {
                sort_key,
                obj_path_lower,
                location_uu: location,
                prev_keys,
                next_keys,
            });
            continue;
        }

        let mut hints = vec![obj_path.clone()];
        if exp.archetype != 0
            && let Ok(arch_path) = pkg.path_of(exp.archetype)
        {
            hints.push(arch_path);
        }
        collect_object_ref_paths(pkg, idx, &entries, &mut hints);
        let hints_lower: Vec<String> = hints.iter().map(|h| h.to_ascii_lowercase()).collect();
        let matches_any = |needle: &str| hints_lower.iter().any(|h| h.contains(needle));

        // Prefer placed `WillowAIPawn` exports (`0:` prefix) over population dens (`1:` prefix)
        // when both exist for the same NPC.
        let ranked_key = format!("{}:{sort_key}", if is_ai_pawn { "0" } else { "1" });

        if is_ai_pawn || is_pop_anchor {
            let prefix = if is_ai_pawn { "pawn_" } else { "pop_" };
            let match_npc = |tag: &str| {
                matches_any(&format!("{prefix}{tag}")) || matches_any(&format!("gd_{tag}"))
            };
            if match_npc("marcus") {
                out.marcus.push((ranked_key.clone(), pose));
            }
            if match_npc("hammerlock") {
                out.hammerlock.push((ranked_key.clone(), pose));
            }
            if match_npc("claptrap") {
                out.claptrap.push((ranked_key.clone(), pose));
            }
            if match_npc("roland") {
                out.roland.push((ranked_key.clone(), pose));
            }
            if match_npc("lilith") {
                out.lilith.push((ranked_key.clone(), pose));
            }
            if match_npc("tannis") {
                out.tannis.push((ranked_key.clone(), pose));
            }
            if (matches_any(&format!("{prefix}zed")) || matches_any("gd_zed."))
                && !matches_any("surgerypatient")
            {
                out.zed.push((ranked_key.clone(), pose));
            }
            if match_npc("scooter") {
                out.scooter.push((ranked_key.clone(), pose));
            }
            if match_npc("moxxi") {
                out.moxxi.push((ranked_key.clone(), pose));
            }
            if matches_any("crazyearl_blackmarket")
                || matches_any("crazyearl")
                || matches_any("crazy_earl")
            {
                out.crazy_earl.push((ranked_key, pose));
            }
        }
    }
}

/// Scans an explicit slice of already-loaded Sanctuary `.upk` packages read-only for cooked NPC
/// poses (`Marcus`, `Hammerlock`, `Claptrap`, `Roland`, `Lilith`, `Tannis`, `Zed`, `Scooter`,
/// `Moxxi`, `Crazy Earl`), `WillowWaypoint_9` Firing Range anchor, and `WillowAIMoveNode` ambient
/// patrol loops (**UNVERIFIED** host extraction; zero hardcoded map coordinates).
pub fn discover_cooked_sanctuary_anchors_in_packages(
    packages: &[&Package],
) -> CookedSanctuaryAnchors {
    let mut candidates = SanctuaryAnchorCandidates::default();
    for pkg in packages {
        scan_package_for_sanctuary_anchors(pkg, &mut candidates);
    }
    candidates.finalize()
}

/// Dynamically scans the loaded [`Scene`]'s persistent and streamed Sanctuary level packages for
/// [`CookedSanctuaryAnchors`] (**UNVERIFIED** host extraction).
pub fn discover_cooked_sanctuary_anchors_from_scene(scene: &Scene) -> CookedSanctuaryAnchors {
    let mut candidates = SanctuaryAnchorCandidates::default();
    visit_scene_level_packages(scene, |pkg| {
        scan_package_for_sanctuary_anchors(pkg, &mut candidates);
    });
    candidates.finalize()
}


pub(super) fn init_sanctuary_hub(
    origin: [f32; 3],
    spawn_yaw_rad: f32,
    save: &mut CampaignSaveState,
    actors: &mut Vec<ManagedStoryActor>,
    cooked_anchors: Option<&CookedSanctuaryAnchors>,
) {
    let face_player_yaw = spawn_yaw_rad + std::f32::consts::PI;
    save.new_game_intro_completed = true;
    save.unlock_fast_travel("Station_Sanctuary");

    let pose_or = |cooked: Option<CookedAnchorPose>, fallback_offset: [f32; 3]| -> ([f32; 3], f32) {
        if let Some(p) = cooked.and_then(CookedAnchorPose::sanitized) {
            (p.location_uu, p.yaw_rad)
        } else {
            (anchor_yaw(origin, spawn_yaw_rad, fallback_offset), face_player_yaw)
        }
    };

    let (marcus_pos, marcus_yaw) = pose_or(
        cooked_anchors.and_then(|a| a.marcus),
        [360.0, 160.0, 0.0],
    );
    let (scooter_pos, scooter_yaw) = pose_or(
        cooked_anchors.and_then(|a| a.scooter),
        [380.0, -140.0, 0.0],
    );
    let (hammerlock_pos, hammerlock_yaw) = pose_or(
        cooked_anchors.and_then(|a| a.hammerlock),
        [480.0, -80.0, 0.0],
    );
    let (claptrap_pos, claptrap_yaw) = pose_or(
        cooked_anchors.and_then(|a| a.claptrap),
        [440.0, 15.0, 0.0],
    );
    let (zed_pos, zed_yaw) = pose_or(
        cooked_anchors.and_then(|a| a.zed),
        [320.0, 260.0, 0.0],
    );
    let (moxxi_pos, moxxi_yaw) = pose_or(
        cooked_anchors.and_then(|a| a.moxxi),
        [520.0, 120.0, 0.0],
    );

    // Friendly Sanctuary hub NPCs: uses exact cooked `Sanctuary_Dynamic` poses when supplied,
    // falling back cleanly to the synthetic plaza cluster when no cooked anchors are provided
    // (`UNVERIFIED` host stand-in).
    actors.push(ManagedStoryActor::friendly(
        "lt_davis",
        StoryActorArchetype::ResistanceFighter,
        SANCTUARY_LT_DAVIS_LOC_UU,
        face_player_yaw,
        8u32,
    ));
    actors.push(ManagedStoryActor::friendly(
        "marcus",
        StoryActorArchetype::Marcus,
        marcus_pos,
        marcus_yaw,
        8u32,
    ));
    actors.push(ManagedStoryActor::friendly(
        "scooter",
        StoryActorArchetype::Scooter,
        scooter_pos,
        scooter_yaw,
        8u32,
    ));
    actors.push(ManagedStoryActor::friendly(
        "sir_hammerlock",
        StoryActorArchetype::SirHammerlock,
        hammerlock_pos,
        hammerlock_yaw,
        8u32,
    ));
    actors.push(ManagedStoryActor::friendly(
        "dr_zed",
        StoryActorArchetype::DrZed,
        zed_pos,
        zed_yaw,
        8u32,
    ));
    actors.push(ManagedStoryActor::friendly(
        "moxxi",
        StoryActorArchetype::Moxxi,
        moxxi_pos,
        moxxi_yaw,
        8u32,
    ));
    if let Some(a) = cooked_anchors {
        if let Some(p) = a.roland.and_then(CookedAnchorPose::sanitized) {
            actors.push(ManagedStoryActor::friendly(
                "roland",
                StoryActorArchetype::Roland,
                p.location_uu,
                p.yaw_rad,
                8u32,
            ));
        }
        if let Some(p) = a.lilith.and_then(CookedAnchorPose::sanitized) {
            actors.push(ManagedStoryActor::friendly(
                "lilith",
                StoryActorArchetype::Lilith,
                p.location_uu,
                p.yaw_rad,
                8u32,
            ));
        }
        if let Some(p) = a.tannis.and_then(CookedAnchorPose::sanitized) {
            actors.push(ManagedStoryActor::friendly(
                "tannis",
                StoryActorArchetype::Tannis,
                p.location_uu,
                p.yaw_rad,
                8u32,
            ));
        }
        if let Some(p) = a.crazy_earl.and_then(CookedAnchorPose::sanitized) {
            actors.push(ManagedStoryActor::friendly(
                "crazy_earl",
                StoryActorArchetype::CrazyEarl,
                p.location_uu,
                p.yaw_rad,
                8u32,
            ));
        }
    }
    let mut claptrap = ManagedStoryActor::friendly(
        "claptrap",
        StoryActorArchetype::Claptrap,
        claptrap_pos,
        claptrap_yaw,
        8u32,
    );
    if let Some(loops) = cooked_anchors.map(|a| &a.patrol_loops)
        && !loops.is_empty()
    {
        // Select the patrol loop whose starting waypoint is nearest to Claptrap (deterministic).
        let best_loop = loops
            .iter()
            .filter(|l| l.len() >= 2)
            .min_by(|a, b| {
                let da = dist_sq_f64(claptrap_pos, a[0]).unwrap_or(f64::INFINITY);
                let db = dist_sq_f64(claptrap_pos, b[0]).unwrap_or(f64::INFINITY);
                da.total_cmp(&db)
            });
        if let Some(patrol) = best_loop {
            claptrap.set_patrol_loop(patrol.clone(), SANCTUARY_AMBIENT_PATROL_SPEED_UU_PER_SEC);
        }
    }
    actors.push(claptrap);

    // Normalize any partial Sanctuary hub tour flags already present on reload (0 writes on clean saves).
    let tour = SanctuaryHubTourState::from_save(save);
    let _ = tour.sync_into_save(save);
}


impl EarlyCampaignController {
    /// Cooked `SanctuaryToIce` primary arrival spawn (`ExitPoints[0]` `_12`, yaw `9280`;
    /// **UNVERIFIED** live).
    pub const fn sanctuary_arrival_spawn() -> ([f32; 3], f32) {
        (
            SANCTUARY_ARRIVAL_EXIT_12_LOC_UU,
            SANCTUARY_ARRIVAL_YAW_ROT as f32 * UE3_ROT_TO_RAD,
        )
    }

    /// Cooked `SanctuaryToIce` station (`LevelTravelStation_1`), base `Dest_3`, and secondary
    /// exit point (`_13`) positions (**UNVERIFIED** live).
    pub const fn sanctuary_arrival_station_anchors() -> ([f32; 3], [f32; 3], [f32; 3]) {
        (
            SANCTUARY_ARRIVAL_STATION_LOC_UU,
            SANCTUARY_ARRIVAL_DEST_LOC_UU,
            SANCTUARY_ARRIVAL_EXIT_13_LOC_UU,
        )
    }

    /// Cooked Sanctuary respawn station `Dest_1` location and yaw (`27328`; **UNVERIFIED** live).
    pub const fn sanctuary_respawn_spawn() -> ([f32; 3], f32) {
        (
            SANCTUARY_RESPAWN_DEST_LOC_UU,
            SANCTUARY_RESPAWN_YAW_ROT as f32 * UE3_ROT_TO_RAD,
        )
    }

    /// Cooked Sanctuary Fast Travel station `Dest_0` location and yaw (`16384`; **UNVERIFIED** live).
    pub const fn sanctuary_fast_travel_spawn() -> ([f32; 3], f32) {
        (
            SANCTUARY_FT_DEST_LOC_UU,
            SANCTUARY_FT_YAW_ROT as f32 * UE3_ROT_TO_RAD,
        )
    }

    /// Cooked Lt. Davis-archetype guard `WillowAIPawn_36` location (**UNVERIFIED** live).
    pub const fn sanctuary_lt_davis_location() -> [f32; 3] {
        SANCTUARY_LT_DAVIS_LOC_UU
    }

    /// Cooked `SanctuaryGate` interactive object location (**UNVERIFIED** live).
    pub const fn sanctuary_gate_io_location() -> [f32; 3] {
        SANCTUARY_GATE_IO_LOC_UU
    }

    /// Cooked Scooter garage door (`InterpActor_42/43`) open duration in seconds (**UNVERIFIED** live).
    pub const fn sanctuary_scooter_garage_door_duration_sec() -> f32 {
        SANCTUARY_SCOOTER_GARAGE_DOOR_DURATION_SEC
    }

    /// Returns `true` once the first-time Sanctuary arrival sequence has handed off cleanly into
    /// free-roam Sanctuary (`WillowTrigger_17` / Crimson Raiders HQ reached).
    pub fn is_sanctuary_free_roam_ready(&self) -> bool {
        self.save.has_story_flag(FLAG_SANC_ARRIVAL_FREE_ROAM_READY)
    }

    /// Returns the ordered `(stage_name, completed)` checklist for the cooked Sanctuary arrival
    /// trigger chain (`Sanctuary_Dynamic.upk`; **UNVERIFIED** live).
    pub fn sanctuary_arrival_stage_summary(&self) -> Vec<(&'static str, bool)> {
        vec![
            (
                "WillowTrigger_12",
                self.save.has_story_flag(FLAG_SANC_ARRIVAL_TRIGGER_12),
            ),
            (
                "DavisMoonshots",
                self.save.has_story_flag(FLAG_SANC_ARRIVAL_DAVIS_MOONSHOTS),
            ),
            (
                "Opengate",
                self.save.has_story_flag(FLAG_SANC_ARRIVAL_OPEN_GATE),
            ),
            (
                "Welcome",
                self.save.has_story_flag(FLAG_SANC_ARRIVAL_WELCOME),
            ),
            (
                "Jack",
                self.save.has_story_flag(FLAG_SANC_ARRIVAL_JACK_BROADCAST),
            ),
            (
                "Overhere",
                self.save.has_story_flag(FLAG_SANC_ARRIVAL_OVER_HERE),
            ),
            (
                "CrimsonRaidersHQ",
                self.save.has_story_flag(FLAG_SANC_ARRIVAL_HQ_ENTERED),
            ),
            (
                "ScooterGarageDoorsOpen",
                self.save.has_story_flag(FLAG_SANC_ARRIVAL_SCOOTER_DOORS_OPEN),
            ),
            (
                "FreeRoamReady",
                self.save.has_story_flag(FLAG_SANC_ARRIVAL_FREE_ROAM_READY),
            ),
        ]
    }

    /// Lists all visible, friendly Sanctuary hub NPC IDs currently spawned on this controller.
    pub fn sanctuary_hub_npcs_available(&self) -> Vec<&str> {
        self.actors
            .iter()
            .filter(|a| !a.hostile && a.visible)
            .map(|a| a.id.as_str())
            .collect()
    }

    /// Advances the cooked `Sanctuary_Dynamic.upk` first-time arrival trigger chain idempotently:
    /// `WillowTrigger_12` -> `_25` (`DavisMoonshots`) -> `_7` (`Opengate`) -> `_27` (`Welcome`)
    /// -> `_28` (`Jack`) -> `_15` (`Overhere`) -> `_17` (Crimson Raiders HQ / *Welcome to Sanctuary*
    /// turn-in + free-roam handoff).
    ///
    /// Returns any door tags unlocked on this transition. Every trigger is guarded by a persistent
    /// story flag so intro triggers and broadcasts NEVER repeat after reloading a save
    /// (**UNVERIFIED** live).
    pub fn advance_sanctuary_arrival_trigger(
        &mut self,
        trigger_name: &str,
        doors: &mut DoorsState,
    ) -> Vec<String> {
        if self.mode != MapMode::SanctuaryHub {
            return Vec::new();
        }
        let mut unlocked_doors = Vec::new();
        let norm = trigger_name.trim().to_ascii_lowercase();
        match norm.as_str() {
            "willowtrigger_12" | "trigger_12" | "arrival" => {
                if self.save.mark_story_flag(FLAG_SANC_ARRIVAL_TRIGGER_12) {
                    self.save.new_game_intro_completed = true;
                    self.save.unlock_fast_travel("Station_Sanctuary");
                    if self.save.mission_status(MISSION_WELCOME_TO_SANCTUARY)
                        == MissionSaveStatus::NotStarted
                    {
                        self.save.start_mission(MISSION_WELCOME_TO_SANCTUARY, true);
                        self.trigger_mission_fanfare(
                            MissionFanfareKind::Accepted,
                            "WELCOME TO SANCTUARY",
                            Some("Report to Lt. Davis at the Sanctuary gate"),
                        );
                    }
                    // UNVERIFIED: Angel Sanctuary arrival briefing cue.
                    self.queue_dialog_with_event(
                        "Angel",
                        "Echo-Angel",
                        "",
                        DialogDelivery {
                            is_echo: true,
                            priority: 87,
                            duration_sec: constants::VO_SANCTUARY_ARRIVAL_ANGEL_DURATION_SEC,
                        },
                        Some(constants::VO_SANCTUARY_ARRIVAL_ANGEL),
                    );
                }
            }
            "willowtrigger_25" | "trigger_25" | "davismoonshots" | "davis_moonshots" => {
                if self.save.mark_story_flag(FLAG_SANC_ARRIVAL_DAVIS_MOONSHOTS) {
                    self.save.new_game_intro_completed = true;
                    self.save.unlock_fast_travel("Station_Sanctuary");
                    self.save.mark_story_flag(FLAG_SANC_ARRIVAL_TRIGGER_12);
                    if let Some(davis) = self.actors.iter_mut().find(|a| a.id == "lt_davis") {
                        davis.talk_timer_sec = constants::VO_SANCTUARY_DAVIS_MOONSHOTS_DURATION_SEC;
                    }
                    // UNVERIFIED: Lt. Davis moonshot alert cue at Sanctuary gate.
                    self.queue_dialog_with_event(
                        "Lt. Davis",
                        "Echo-Generic",
                        "",
                        DialogDelivery {
                            is_echo: false,
                            priority: 86,
                            duration_sec: constants::VO_SANCTUARY_DAVIS_MOONSHOTS_DURATION_SEC,
                        },
                        Some(constants::VO_SANCTUARY_DAVIS_MOONSHOTS),
                    );
                }
            }
            "willowtrigger_7" | "trigger_7" | "opengate" | "open_gate" => {
                if self.save.mark_story_flag(FLAG_SANC_ARRIVAL_OPEN_GATE) {
                    self.save.new_game_intro_completed = true;
                    self.save.unlock_fast_travel("Station_Sanctuary");
                    self.save.mark_story_flag(FLAG_SANC_ARRIVAL_TRIGGER_12);
                    self.save.mark_story_flag(FLAG_SANC_ARRIVAL_DAVIS_MOONSHOTS);
                    for tag in [DOOR_TAG_SANCTUARY_MAIN_GATE, DOOR_TAG_SANCTUARY_MAIN_GATE_IO] {
                        doors.unlock_by_tag(tag);
                        let _ = doors.set_open_by_tag(tag, true);
                        unlocked_doors.push(tag.to_string());
                    }
                    if let Some(davis) = self.actors.iter_mut().find(|a| a.id == "lt_davis") {
                        davis.wave_timer_sec = 1.6;
                        davis.talk_timer_sec = constants::VO_SANCTUARY_DAVIS_OPEN_GATE_DURATION_SEC;
                    }
                    // UNVERIFIED: Lt. Davis opens Sanctuary main gate cue.
                    self.queue_dialog_with_event(
                        "Lt. Davis",
                        "Echo-Generic",
                        "",
                        DialogDelivery {
                            is_echo: false,
                            priority: 87,
                            duration_sec: constants::VO_SANCTUARY_DAVIS_OPEN_GATE_DURATION_SEC,
                        },
                        Some(constants::VO_SANCTUARY_DAVIS_OPEN_GATE),
                    );
                }
            }
            "willowtrigger_27" | "trigger_27" | "welcome" => {
                if self.save.mark_story_flag(FLAG_SANC_ARRIVAL_WELCOME) {
                    self.save.new_game_intro_completed = true;
                    self.save.unlock_fast_travel("Station_Sanctuary");
                    self.save.mark_story_flag(FLAG_SANC_ARRIVAL_TRIGGER_12);
                    self.save.mark_story_flag(FLAG_SANC_ARRIVAL_DAVIS_MOONSHOTS);
                    self.save.mark_story_flag(FLAG_SANC_ARRIVAL_OPEN_GATE);
                    for tag in [DOOR_TAG_SANCTUARY_MAIN_GATE, DOOR_TAG_SANCTUARY_MAIN_GATE_IO] {
                        doors.unlock_by_tag(tag);
                        let _ = doors.set_open_by_tag(tag, true);
                        unlocked_doors.push(tag.to_string());
                    }
                    if self.save.mark_story_flag(FLAG_SANCTUARY_ARRIVAL_VO_PLAYED) {
                        // UNVERIFIED: Angel Sanctuary Plaza arrival cue.
                        self.queue_dialog_with_event(
                            "Angel",
                            "Echo-Angel",
                            "",
                            DialogDelivery {
                                is_echo: true,
                                priority: 88,
                                duration_sec: constants::VO_SANCTUARY_FIRST_ARRIVAL_DURATION_SEC,
                            },
                            Some(VO_SANCTUARY_FIRST_ARRIVAL),
                        );
                    }
                    // UNVERIFIED: Sir Hammerlock Sanctuary Plaza greeting cue.
                    self.queue_dialog_with_event(
                        "Sir Hammerlock",
                        "Echo-SirHammerlock",
                        "",
                        DialogDelivery {
                            is_echo: false,
                            priority: 72,
                            duration_sec: constants::VO_SANCTUARY_HAMMERLOCK_GREET_DURATION_SEC,
                        },
                        Some(VO_SANCTUARY_HAMMERLOCK_GREET),
                    );
                }
            }
            "willowtrigger_28" | "trigger_28" | "jack" | "handsomejack" | "handsome_jack" => {
                if self.save.mark_story_flag(FLAG_SANC_ARRIVAL_JACK_BROADCAST) {
                    self.save.new_game_intro_completed = true;
                    self.save.unlock_fast_travel("Station_Sanctuary");
                    self.save.mark_story_flag(FLAG_SANC_ARRIVAL_TRIGGER_12);
                    self.save.mark_story_flag(FLAG_SANC_ARRIVAL_DAVIS_MOONSHOTS);
                    self.save.mark_story_flag(FLAG_SANC_ARRIVAL_OPEN_GATE);
                    self.save.mark_story_flag(FLAG_SANC_ARRIVAL_WELCOME);
                    self.save.mark_story_flag(FLAG_SANCTUARY_ARRIVAL_VO_PLAYED);
                    for tag in [DOOR_TAG_SANCTUARY_MAIN_GATE, DOOR_TAG_SANCTUARY_MAIN_GATE_IO] {
                        doors.unlock_by_tag(tag);
                        let _ = doors.set_open_by_tag(tag, true);
                        unlocked_doors.push(tag.to_string());
                    }
                    // UNVERIFIED: Handsome Jack Sanctuary ECHO broadcast cue.
                    self.queue_dialog_with_event(
                        "Handsome Jack",
                        "Echo-HandsomeJack",
                        "",
                        DialogDelivery {
                            is_echo: true,
                            priority: 92,
                            duration_sec: constants::VO_SANCTUARY_JACK_BROADCAST_DURATION_SEC,
                        },
                        Some(constants::VO_SANCTUARY_JACK_BROADCAST),
                    );
                }
            }
            "willowtrigger_15" | "trigger_15" | "overhere" | "over_here" => {
                if self.save.mark_story_flag(FLAG_SANC_ARRIVAL_OVER_HERE) {
                    self.save.new_game_intro_completed = true;
                    self.save.unlock_fast_travel("Station_Sanctuary");
                    self.save.mark_story_flag(FLAG_SANC_ARRIVAL_TRIGGER_12);
                    self.save.mark_story_flag(FLAG_SANC_ARRIVAL_DAVIS_MOONSHOTS);
                    self.save.mark_story_flag(FLAG_SANC_ARRIVAL_OPEN_GATE);
                    self.save.mark_story_flag(FLAG_SANC_ARRIVAL_WELCOME);
                    self.save.mark_story_flag(FLAG_SANCTUARY_ARRIVAL_VO_PLAYED);
                    self.save.mark_story_flag(FLAG_SANC_ARRIVAL_JACK_BROADCAST);
                    self.save.mark_story_flag(FLAG_SANC_ARRIVAL_SCOOTER_DOORS_OPEN);
                    for tag in [
                        DOOR_TAG_SANCTUARY_MAIN_GATE,
                        DOOR_TAG_SANCTUARY_MAIN_GATE_IO,
                        DOOR_TAG_SCOOTER_GARAGE_L,
                        DOOR_TAG_SCOOTER_GARAGE_R,
                        DOOR_TAG_SCOOTER_GARAGE_ALIAS,
                    ] {
                        doors.unlock_by_tag(tag);
                        let _ = doors.set_open_by_tag(tag, true);
                        unlocked_doors.push(tag.to_string());
                    }
                    // UNVERIFIED: Scooter garage doors open / Plan B cue.
                    self.queue_dialog_with_event(
                        "Scooter",
                        "Echo-Scooter",
                        "",
                        DialogDelivery {
                            is_echo: false,
                            priority: 85,
                            duration_sec: constants::VO_SANCTUARY_SCOOTER_GREET_DURATION_SEC,
                        },
                        Some(VO_SANCTUARY_SCOOTER_GREET),
                    );
                }
            }
            "willowtrigger_17" | "trigger_17" | "crimsonraidershq" | "crimson_raiders_hq" | "hq" => {
                if self.save.mark_story_flag(FLAG_SANC_ARRIVAL_HQ_ENTERED) {
                    self.save.new_game_intro_completed = true;
                    self.save.unlock_fast_travel("Station_Sanctuary");
                    self.save.mark_story_flag(FLAG_SANC_ARRIVAL_TRIGGER_12);
                    self.save.mark_story_flag(FLAG_SANC_ARRIVAL_DAVIS_MOONSHOTS);
                    self.save.mark_story_flag(FLAG_SANC_ARRIVAL_OPEN_GATE);
                    self.save.mark_story_flag(FLAG_SANC_ARRIVAL_WELCOME);
                    self.save.mark_story_flag(FLAG_SANCTUARY_ARRIVAL_VO_PLAYED);
                    self.save.mark_story_flag(FLAG_SANC_ARRIVAL_JACK_BROADCAST);
                    self.save.mark_story_flag(FLAG_SANC_ARRIVAL_OVER_HERE);
                    self.save.mark_story_flag(FLAG_SANC_ARRIVAL_SCOOTER_DOORS_OPEN);
                    self.save.mark_story_flag(FLAG_SANC_ARRIVAL_FREE_ROAM_READY);
                    // Ensure no Sanctuary arrival or garage doors remain locked on free-roam handoff.
                    for tag in [
                        DOOR_TAG_SANCTUARY_MAIN_GATE,
                        DOOR_TAG_SANCTUARY_MAIN_GATE_IO,
                        DOOR_TAG_SCOOTER_GARAGE_L,
                        DOOR_TAG_SCOOTER_GARAGE_R,
                        DOOR_TAG_SCOOTER_GARAGE_ALIAS,
                    ] {
                        doors.unlock_by_tag(tag);
                        let _ = doors.set_open_by_tag(tag, true);
                        unlocked_doors.push(tag.to_string());
                    }
                    if self.save.mission_status(MISSION_ROAD_TO_SANCTUARY)
                        != MissionSaveStatus::Completed
                        && self.save.has_story_flag(FLAG_SANCTUARY_POWER_CORE_INSTALLED)
                    {
                        self.save.complete_mission(MISSION_ROAD_TO_SANCTUARY);
                    }
                    if self.save.mission_status(MISSION_WELCOME_TO_SANCTUARY)
                        != MissionSaveStatus::Completed
                    {
                        self.save.complete_mission(MISSION_WELCOME_TO_SANCTUARY);
                        self.trigger_mission_fanfare(
                            MissionFanfareKind::Completed,
                            "WELCOME TO SANCTUARY",
                            Some(&format!(
                                "+{} XP  +${}",
                                WELCOME_TO_SANCTUARY_XP_REWARD, WELCOME_TO_SANCTUARY_CASH_REWARD
                            )),
                        );
                    }
                    // UNVERIFIED: Roland Crimson Raiders HQ briefing cue.
                    self.queue_dialog_with_event(
                        "Roland",
                        "Echo-Roland",
                        "",
                        DialogDelivery {
                            is_echo: true,
                            priority: 90,
                            duration_sec: constants::VO_SANCTUARY_ROLAND_HQ_DURATION_SEC,
                        },
                        Some(constants::VO_SANCTUARY_ROLAND_HQ),
                    );
                    // UNVERIFIED: Sanctuary hub free-roam handoff cue.
                    self.queue_dialog_with_event(
                        "Marcus",
                        "Echo-Generic",
                        "",
                        DialogDelivery {
                            is_echo: false,
                            priority: 65,
                            duration_sec: constants::VO_SANCTUARY_MARCUS_GREET_DURATION_SEC,
                        },
                        Some(VO_SANCTUARY_MARCUS_GREET),
                    );
                }
            }
            _ => {}
        }
        unlocked_doors
    }

    /// Returns the canonical slice of verified cooked Wwise VO event names wired for Chapter 4
    /// (`Sanctuary_P`; host trigger timings remain **UNVERIFIED** against the running game).
    pub const fn sanctuary_cooked_vo_events() -> &'static [&'static str] {
        constants::SANCTUARY_COOKED_VO_EVENTS
    }

    /// Triggers a one-shot Sanctuary (`Sanctuary_P`) hub NPC intro VO cue idempotently via
    /// persistent story flags so repeated ticks or save/reloads never spam duplicate lines
    /// (**UNVERIFIED** host trigger timing).
    ///
    /// Supported NPC IDs: `"lt_davis"`, `"roland"`, `"scooter"`, `"dr_zed"`, `"tannis"`,
    /// `"marcus"`, `"moxxi"`, `"crazy_earl"`, `"lilith"`, `"sir_hammerlock"`, `"claptrap"`.
    pub fn trigger_sanctuary_npc_intro_vo(&mut self, npc_id: &str) -> bool {
        if self.mode != MapMode::SanctuaryHub {
            return false;
        }
        let norm = npc_id.trim().to_ascii_lowercase();
        let (flag, speaker, portrait, subtitle, delivery, event_name) = match norm.as_str() {
            "lt_davis" | "davis" => (
                "sanctuary_npc_intro_vo_lt_davis",
                "Lt. Davis",
                "Echo-Generic",
                "", // UNVERIFIED: Sanctuary Lt. Davis intro cue.
                DialogDelivery {
                    is_echo: false,
                    priority: 76,
                    duration_sec: constants::VO_SANCTUARY_DAVIS_OPEN_GATE_DURATION_SEC,
                },
                constants::VO_SANCTUARY_DAVIS_OPEN_GATE,
            ),
            "roland" | "hq" => (
                "sanctuary_npc_intro_vo_roland",
                "Roland",
                "Echo-Roland",
                "", // UNVERIFIED: Sanctuary Roland HQ intro cue.
                DialogDelivery {
                    is_echo: true,
                    priority: 82,
                    duration_sec: constants::VO_SANCTUARY_ROLAND_HQ_DURATION_SEC,
                },
                constants::VO_SANCTUARY_ROLAND_HQ,
            ),
            "scooter" | "plan_b" => (
                "sanctuary_npc_intro_vo_scooter",
                "Scooter",
                "Echo-Scooter",
                "", // UNVERIFIED: Sanctuary Scooter garage intro cue.
                DialogDelivery {
                    is_echo: false,
                    priority: 78,
                    duration_sec: constants::VO_SANCTUARY_SCOOTER_PLAN_B_DURATION_SEC,
                },
                constants::VO_SANCTUARY_SCOOTER_PLAN_B,
            ),
            "dr_zed" | "zed" => (
                "sanctuary_npc_intro_vo_dr_zed",
                "Dr. Zed",
                "Echo-Generic",
                "", // UNVERIFIED: Sanctuary Dr. Zed clinic intro cue.
                DialogDelivery {
                    is_echo: false,
                    priority: 75,
                    duration_sec: constants::VO_SANCTUARY_ZED_GREET_DURATION_SEC,
                },
                constants::VO_SANCTUARY_ZED_GREET,
            ),
            "tannis" | "patricia_tannis" => (
                "sanctuary_npc_intro_vo_tannis",
                "Patricia Tannis",
                "Echo-Generic",
                "", // UNVERIFIED: Sanctuary Tannis HQ intro cue.
                DialogDelivery {
                    is_echo: false,
                    priority: 75,
                    duration_sec: constants::VO_SANCTUARY_TANNIS_GREET_DURATION_SEC,
                },
                constants::VO_SANCTUARY_TANNIS_GREET,
            ),
            "marcus" => (
                "sanctuary_npc_intro_vo_marcus",
                "Marcus",
                "Echo-Generic",
                "", // UNVERIFIED: Sanctuary Marcus munitions intro cue.
                DialogDelivery {
                    is_echo: false,
                    priority: 75,
                    duration_sec: constants::VO_SANCTUARY_MARCUS_INTRO_DURATION_SEC,
                },
                constants::VO_SANCTUARY_MARCUS_INTRO,
            ),
            "moxxi" => (
                "sanctuary_npc_intro_vo_moxxi",
                "Moxxi",
                "Echo-Generic",
                "", // UNVERIFIED: Sanctuary Moxxi bar intro cue.
                DialogDelivery {
                    is_echo: false,
                    priority: 75,
                    duration_sec: constants::VO_SANCTUARY_MOXXI_GREET_DURATION_SEC,
                },
                constants::VO_SANCTUARY_MOXXI_GREET,
            ),
            "crazy_earl" | "earl" => (
                "sanctuary_npc_intro_vo_crazy_earl",
                "Crazy Earl",
                "Echo-Generic",
                "", // UNVERIFIED: Sanctuary Crazy Earl Black Market intro cue.
                DialogDelivery {
                    is_echo: false,
                    priority: 74,
                    duration_sec: constants::VO_SANCTUARY_EARL_GREET_DURATION_SEC,
                },
                constants::VO_SANCTUARY_EARL_GREET,
            ),
            "lilith" => (
                "sanctuary_npc_intro_vo_lilith",
                "Lilith",
                "Echo-Generic",
                "", // UNVERIFIED: Sanctuary Lilith intro cue.
                DialogDelivery {
                    is_echo: false,
                    priority: 76,
                    duration_sec: constants::VO_SANCTUARY_LILITH_GREET_DURATION_SEC,
                },
                constants::VO_SANCTUARY_LILITH_GREET,
            ),
            "sir_hammerlock" | "hammerlock" => (
                "sanctuary_npc_intro_vo_hammerlock",
                "Sir Hammerlock",
                "Echo-SirHammerlock",
                "", // UNVERIFIED: Sanctuary Sir Hammerlock intro cue.
                DialogDelivery {
                    is_echo: false,
                    priority: 74,
                    duration_sec: constants::VO_SANCTUARY_HAMMERLOCK_GREET_DURATION_SEC,
                },
                VO_SANCTUARY_HAMMERLOCK_GREET,
            ),
            "claptrap" => (
                "sanctuary_npc_intro_vo_claptrap",
                "Claptrap",
                "Echo-Claptrap",
                "", // UNVERIFIED: Sanctuary Claptrap intro cue.
                DialogDelivery {
                    is_echo: false,
                    priority: 74,
                    duration_sec: constants::VO_SANCTUARY_CLAPTRAP_GREET_DURATION_SEC,
                },
                VO_SANCTUARY_CLAPTRAP_GREET,
            ),
            _ => return false,
        };
        if !self.save.mark_story_flag(flag) {
            return false;
        }
        self.queue_dialog_with_event(speaker, portrait, subtitle, delivery, Some(event_name));
        true
    }

    /// Overrides Sanctuary (`Sanctuary_P` / `Sanctuary_Dynamic` + `Sanctuary_Combat`) NPC poses
    /// and ambient patrol loops with dynamically discovered [`CookedSanctuaryAnchors`], falling
    /// back cleanly to the spawn-relative plaza cluster for any missing pose (AI-assisted
    /// (Antigravity / Gemini 4 Neon); **UNVERIFIED** host placement).
    pub fn with_cooked_sanctuary_anchors(mut self, anchors: CookedSanctuaryAnchors) -> Self {
        let sanitized = anchors.sanitized();
        self.cooked_sanctuary_anchors = sanitized;
        if self.mode != MapMode::SanctuaryHub {
            return self;
        }
        let mut rebuilt_actors = Vec::new();
        init_sanctuary_hub(
            self.spawn_origin_uu,
            self.spawn_yaw_rad,
            &mut self.save,
            &mut rebuilt_actors,
            Some(&self.cooked_sanctuary_anchors),
        );
        self.actors = rebuilt_actors;
        self
    }

    /// Borrows the active Sanctuary cooked landmark anchors attached to this controller.
    pub fn cooked_sanctuary_anchors(&self) -> &CookedSanctuaryAnchors {
        &self.cooked_sanctuary_anchors
    }

    /// Exports bounded 3D floating mission marker descriptors for Sanctuary (`Sanctuary_P`)
    /// covering Roland, Marcus, Dr. Zed, Moxxi, Scooter, Lilith, Tannis, Claptrap, and the
    /// Sanctuary Bounty Board, matching Wave 14's [`crate::overlay::WorldMissionMarker`] contract
    /// (**UNVERIFIED** host HUD anchors; zero verbatim Gearbox dialogue).
    pub fn sanctuary_world_mission_markers(
        &self,
        player_pos_uu: [f32; 3],
        bob_phase_sec: f32,
    ) -> Vec<crate::overlay::WorldMissionMarker> {
        if self.mode != MapMode::SanctuaryHub {
            return Vec::new();
        }
        let origin = if is_finite_vec3(player_pos_uu) {
            player_pos_uu
        } else {
            self.spawn_origin_uu
        };
        let phase = if bob_phase_sec.is_finite() {
            bob_phase_sec
        } else {
            0.0
        };
        let mut out = Vec::new();
        let mut push_marker = |pos: [f32; 3],
                               kind: crate::overlay::WorldMissionMarkerKind,
                               label: &str| {
            if out.len() >= crate::overlay::MAX_WORLD_MISSION_MARKERS || !is_finite_vec3(pos) {
                return;
            }
            let dist = dist_sq_f64(origin, pos).map(sqrt_f64).unwrap_or(0.0) as f32;
            let safe_dist = if dist.is_finite() && dist >= 0.0 {
                dist
            } else {
                0.0
            };
            out.push(crate::overlay::WorldMissionMarker::new(
                [pos[0], pos[1], pos[2] + 95.0],
                kind,
                safe_dist,
                Some(label.to_string()),
                phase,
            ));
        };

        let free_roam = self.is_sanctuary_free_roam_ready();
        let gate_open = self.save.has_story_flag(FLAG_SANC_ARRIVAL_OPEN_GATE);
        let hq_entered = self.save.has_story_flag(FLAG_SANC_ARRIVAL_HQ_ENTERED);
        let hub_pos = |id: &str, cooked: Option<CookedAnchorPose>, fallback: [f32; 3]| -> [f32; 3] {
            self.actors
                .iter()
                .find(|a| a.id == id)
                .map(|a| a.feet_pos_uu)
                .or_else(|| cooked.and_then(CookedAnchorPose::sanitized).map(|p| p.location_uu))
                .filter(|p| is_finite_vec3(*p))
                .unwrap_or_else(|| anchor_yaw(self.spawn_origin_uu, self.spawn_yaw_rad, fallback))
        };

        let roland_kind = if hq_entered && !free_roam {
            crate::overlay::WorldMissionMarkerKind::ReadyTurnIn
        } else if !free_roam {
            crate::overlay::WorldMissionMarkerKind::ActiveObjective
        } else {
            crate::overlay::WorldMissionMarkerKind::AvailableGiver
        };
        push_marker(
            hub_pos("roland", self.cooked_sanctuary_anchors.roland, [640.0, 40.0, 0.0]),
            roland_kind,
            "Roland",
        );
        push_marker(
            hub_pos("marcus", self.cooked_sanctuary_anchors.marcus, [360.0, 160.0, 0.0]),
            if free_roam {
                crate::overlay::WorldMissionMarkerKind::AvailableGiver
            } else {
                crate::overlay::WorldMissionMarkerKind::OptionalObjective
            },
            "Marcus",
        );
        push_marker(
            hub_pos("dr_zed", self.cooked_sanctuary_anchors.zed, [320.0, 260.0, 0.0]),
            if gate_open || free_roam {
                crate::overlay::WorldMissionMarkerKind::AvailableGiver
            } else {
                crate::overlay::WorldMissionMarkerKind::OptionalObjective
            },
            "Dr. Zed",
        );
        push_marker(
            hub_pos("moxxi", self.cooked_sanctuary_anchors.moxxi, [520.0, 120.0, 0.0]),
            crate::overlay::WorldMissionMarkerKind::OptionalObjective,
            "Moxxi",
        );
        push_marker(
            hub_pos("scooter", self.cooked_sanctuary_anchors.scooter, [380.0, -140.0, 0.0]),
            if self.save.has_story_flag(FLAG_SANC_ARRIVAL_SCOOTER_DOORS_OPEN) {
                crate::overlay::WorldMissionMarkerKind::ActiveObjective
            } else {
                crate::overlay::WorldMissionMarkerKind::OptionalObjective
            },
            "Scooter",
        );
        push_marker(
            hub_pos("lilith", self.cooked_sanctuary_anchors.lilith, [600.0, -60.0, 0.0]),
            crate::overlay::WorldMissionMarkerKind::OptionalObjective,
            "Lilith",
        );
        push_marker(
            hub_pos("tannis", self.cooked_sanctuary_anchors.tannis, [680.0, 100.0, 0.0]),
            crate::overlay::WorldMissionMarkerKind::OptionalObjective,
            "Tannis",
        );
        push_marker(
            hub_pos("claptrap", self.cooked_sanctuary_anchors.claptrap, [440.0, 15.0, 0.0]),
            crate::overlay::WorldMissionMarkerKind::OptionalObjective,
            "Claptrap",
        );
        // Prefer a cooked/resolved Bounty Board interactable or actor position before falling
        // back to the UNVERIFIED spawn-relative offset.
        let bounty_board_pos = self
            .interactables
            .items()
            .iter()
            .find(|it| {
                let id_low = it.id.to_ascii_lowercase();
                let name_low = it.display_name.to_ascii_lowercase();
                (id_low.contains("bounty_board")
                    || id_low.contains("bountyboard")
                    || name_low.contains("bounty board"))
                    && is_finite_vec3(it.position_uu)
            })
            .map(|it| it.position_uu)
            .or_else(|| {
                self.actors
                    .iter()
                    .find(|a| {
                        let id_low = a.id.to_ascii_lowercase();
                        let name_low = a.display_name.to_ascii_lowercase();
                        (id_low.contains("bounty_board")
                            || id_low.contains("bountyboard")
                            || name_low.contains("bounty board"))
                            && is_finite_vec3(a.feet_pos_uu)
                    })
                    .map(|a| a.feet_pos_uu)
            })
            .unwrap_or_else(|| anchor_yaw(self.spawn_origin_uu, self.spawn_yaw_rad, [410.0, -40.0, 0.0]));
        push_marker(
            bounty_board_pos,
            if free_roam {
                crate::overlay::WorldMissionMarkerKind::AvailableGiver
            } else {
                crate::overlay::WorldMissionMarkerKind::OptionalObjective
            },
            "Sanctuary Bounty Board",
        );

        out
    }

    /// Dispatches bounded 3D floating mission marker descriptors for whichever First-Hour chapter
    /// is currently active (`Glacial_P` -> `SouthernShelf_P` -> `Ice_P` -> `Sanctuary_P`).
    pub fn active_chapter_world_mission_markers(
        &self,
        player_pos_uu: [f32; 3],
        bob_phase_sec: f32,
    ) -> Vec<crate::overlay::WorldMissionMarker> {
        match self.mode {
            MapMode::Chapter1Glacial => self.chapter1_world_mission_markers(player_pos_uu, bob_phase_sec),
            MapMode::Chapter2SouthernShelf => {
                self.chapter2_world_mission_markers(player_pos_uu, bob_phase_sec)
            }
            MapMode::Chapter3ThreeHornsDivide => {
                self.chapter3_world_mission_markers(player_pos_uu, bob_phase_sec)
            }
            MapMode::SanctuaryHub => self.sanctuary_world_mission_markers(player_pos_uu, bob_phase_sec),
            MapMode::Unknown => Vec::new(),
        }
    }

    /// Idempotent Sanctuary (`Sanctuary_P`) reload & anti-softlock invariant repair.
    /// Ensures monotonic arrival trigger flags, unlocked main gate & Scooter garage doors,
    /// fast travel unlock, and finite actor positions. Returns repair count (`0` when clean).
    pub fn sanitize_sanctuary_for_reload(&mut self, doors: &mut DoorsState) -> usize {
        if self.mode != MapMode::SanctuaryHub {
            return 0;
        }
        let mut repairs = 0usize;
        let fallback_origin = if is_finite_vec3(self.spawn_origin_uu) {
            self.spawn_origin_uu
        } else {
            [0.0, 0.0, 0.0]
        };

        for actor in &mut self.actors {
            if !is_finite_vec3(actor.feet_pos_uu) {
                actor.feet_pos_uu = fallback_origin;
                repairs += 1;
            }
        }

        if !self.save.new_game_intro_completed {
            self.save.new_game_intro_completed = true;
            repairs += 1;
        }
        self.save.unlock_fast_travel("Station_Sanctuary");

        let free_roam = self.save.has_story_flag(FLAG_SANC_ARRIVAL_FREE_ROAM_READY)
            || self.save.has_story_flag(FLAG_SANC_ARRIVAL_HQ_ENTERED);
        let over_here = free_roam
            || self.save.has_story_flag(FLAG_SANC_ARRIVAL_OVER_HERE)
            || self.save.has_story_flag(FLAG_SANC_ARRIVAL_SCOOTER_DOORS_OPEN);
        let jack = over_here || self.save.has_story_flag(FLAG_SANC_ARRIVAL_JACK_BROADCAST);
        let welcome = jack || self.save.has_story_flag(FLAG_SANC_ARRIVAL_WELCOME);
        let open_gate = welcome || self.save.has_story_flag(FLAG_SANC_ARRIVAL_OPEN_GATE);
        let moonshots = open_gate || self.save.has_story_flag(FLAG_SANC_ARRIVAL_DAVIS_MOONSHOTS);
        let trigger_12 = moonshots || self.save.has_story_flag(FLAG_SANC_ARRIVAL_TRIGGER_12);

        if trigger_12 && self.save.mark_story_flag(FLAG_SANC_ARRIVAL_TRIGGER_12) {
            repairs += 1;
        }
        if moonshots && self.save.mark_story_flag(FLAG_SANC_ARRIVAL_DAVIS_MOONSHOTS) {
            repairs += 1;
        }
        if open_gate {
            if self.save.mark_story_flag(FLAG_SANC_ARRIVAL_OPEN_GATE) {
                repairs += 1;
            }
            for tag in [DOOR_TAG_SANCTUARY_MAIN_GATE, DOOR_TAG_SANCTUARY_MAIN_GATE_IO] {
                doors.unlock_by_tag(tag);
                let _ = doors.set_open_by_tag(tag, true);
            }
        }
        if welcome {
            if self.save.mark_story_flag(FLAG_SANC_ARRIVAL_WELCOME) {
                repairs += 1;
            }
            if self.save.mark_story_flag(FLAG_SANCTUARY_ARRIVAL_VO_PLAYED) {
                repairs += 1;
            }
        }
        if jack && self.save.mark_story_flag(FLAG_SANC_ARRIVAL_JACK_BROADCAST) {
            repairs += 1;
        }
        if over_here {
            if self.save.mark_story_flag(FLAG_SANC_ARRIVAL_OVER_HERE) {
                repairs += 1;
            }
            if self.save.mark_story_flag(FLAG_SANC_ARRIVAL_SCOOTER_DOORS_OPEN) {
                repairs += 1;
            }
            for tag in [
                DOOR_TAG_SCOOTER_GARAGE_L,
                DOOR_TAG_SCOOTER_GARAGE_R,
                DOOR_TAG_SCOOTER_GARAGE_ALIAS,
            ] {
                doors.unlock_by_tag(tag);
                let _ = doors.set_open_by_tag(tag, true);
            }
        }
        if free_roam {
            if self.save.mark_story_flag(FLAG_SANC_ARRIVAL_HQ_ENTERED) {
                repairs += 1;
            }
            if self.save.mark_story_flag(FLAG_SANC_ARRIVAL_FREE_ROAM_READY) {
                repairs += 1;
            }
            if self.save.mission_status(MISSION_WELCOME_TO_SANCTUARY)
                != MissionSaveStatus::Completed
            {
                self.save.complete_mission(MISSION_WELCOME_TO_SANCTUARY);
                repairs += 1;
            }
            if self.save.has_story_flag(FLAG_SANCTUARY_POWER_CORE_INSTALLED)
                && self.save.mission_status(MISSION_ROAD_TO_SANCTUARY)
                    != MissionSaveStatus::Completed
            {
                self.save.complete_mission(MISSION_ROAD_TO_SANCTUARY);
                repairs += 1;
            }
        }

        repairs += SanctuaryHubTourState::from_save(&self.save).sync_into_save(&mut self.save);

        repairs
    }

    /// Dispatches idempotent reload & anti-softlock invariant repair for whichever First-Hour
    /// chapter is currently active (`Glacial_P` -> `SouthernShelf_P` -> `Ice_P` -> `Sanctuary_P`).
    pub fn sanitize_for_reload(&mut self, doors: &mut DoorsState) -> usize {
        match self.mode {
            MapMode::Chapter1Glacial => self.sanitize_chapter1_for_reload(doors),
            MapMode::Chapter2SouthernShelf => self.sanitize_chapter2_for_reload(doors),
            MapMode::Chapter3ThreeHornsDivide => self.sanitize_chapter3_for_reload(doors),
            MapMode::SanctuaryHub => self.sanitize_sanctuary_for_reload(doors),
            MapMode::Unknown => 0,
        }
    }

    /// Computes the canonical next First-Hour campaign chapter transition (`Glacial_P` ->
    /// `SouthernShelf_P` -> `Ice_P` -> `Sanctuary_P`), returning `None` in `Sanctuary_P`.
    pub fn first_hour_next_chapter(&self) -> Option<CampaignChapter> {
        match self.mode {
            MapMode::Chapter1Glacial => Some(CampaignChapter::SouthernShelf),
            MapMode::Chapter2SouthernShelf => Some(CampaignChapter::ThreeHornsDivide),
            MapMode::Chapter3ThreeHornsDivide => Some(CampaignChapter::Sanctuary),
            MapMode::SanctuaryHub | MapMode::Unknown => None,
        }
    }

    /// Validates whether the active First-Hour chapter meets all mandatory completion gates to
    /// transition cleanly to the next map (`Ok(next_chapter)`) or returns deterministic blocker
    /// labels (`Err(blockers)`; **UNVERIFIED** host progression rules).
    pub fn validate_first_hour_transition_readiness(
        &self,
    ) -> Result<Option<CampaignChapter>, Vec<&'static str>> {
        let mut blockers = Vec::new();
        match self.mode {
            MapMode::Chapter1Glacial => {
                if !self.save.has_story_flag(FLAG_GOT_FIRST_GUN)
                    && !self.save.has_story_flag(FLAG_FIRST_GUN_LOOTED)
                {
                    blockers.push("first_gun_not_looted");
                }
                if !self.save.is_boss_defeated(BOSS_ID_KNUCKLE_DRAGGER)
                    && !self.save.has_story_flag(FLAG_KNUCKLE_DRAGGER_DEFEATED)
                {
                    blockers.push("knuckle_dragger_not_defeated");
                }
                if !self.save.has_story_flag(FLAG_CLAPTRAP_EYE_RETURNED)
                    && self.save.mission_status(MISSION_BLINDSIDED) != MissionSaveStatus::Completed
                {
                    blockers.push("claptrap_eye_not_returned");
                }
                if !self.save.has_story_flag(FLAG_GLACIAL_EXIT_UNLOCKED) {
                    blockers.push("glacial_exit_locked");
                }
            }
            MapMode::Chapter2SouthernShelf => {
                if !self.save.has_story_flag(FLAG_LIARS_BERG_POWER_ON) {
                    blockers.push("liars_berg_fuse_not_destroyed");
                }
                if !self.save.is_boss_defeated(BOSS_ID_BOOM_BEWM)
                    && !self.save.has_story_flag(FLAG_BOOM_BEWM_DEFEATED)
                {
                    blockers.push("boom_bewm_not_defeated");
                }
                if !self.chapter2_ship_exit_unlocked() {
                    blockers.push("captain_flynt_not_defeated");
                }
            }
            MapMode::Chapter3ThreeHornsDivide => {
                if !self.save.has_story_flag(FLAG_CATCH_A_RIDE_ACTIVATED) {
                    blockers.push("catch_a_ride_not_activated");
                }
                if !self.has_chapter3_power_core_collected() {
                    blockers.push("power_core_not_collected");
                }
                if !self.is_chapter3_gate_powered() {
                    blockers.push("sanctuary_gate_not_powered");
                }
            }
            MapMode::SanctuaryHub => {
                if !self.is_sanctuary_free_roam_ready() {
                    blockers.push("sanctuary_arrival_incomplete");
                }
            }
            MapMode::Unknown => {
                blockers.push("unknown_chapter_mode");
            }
        }
        if blockers.is_empty() {
            Ok(self.first_hour_next_chapter())
        } else {
            Err(blockers)
        }
    }

    /// Returns `true` when the active First-Hour chapter has satisfied all mandatory handoff
    /// invariants checked by [`Self::validate_first_hour_transition_readiness`].
    pub fn is_first_hour_chapter_ready_for_handoff(&self) -> bool {
        self.validate_first_hour_transition_readiness().is_ok()
    }

    /// Returns a deterministic checklist of First-Hour chapter handoff readiness flags
    /// (`Glacial_P` -> `SouthernShelf_P` -> `Ice_P` -> `Sanctuary_P`; **UNVERIFIED**).
    pub fn first_hour_chapter_progress_summary(&self) -> Vec<(&'static str, bool)> {
        vec![
            (
                "glacial_complete",
                self.save.has_story_flag(FLAG_GLACIAL_EXIT_UNLOCKED)
                    || self.save.mission_status(MISSION_BLINDSIDED) == MissionSaveStatus::Completed,
            ),
            (
                "southern_shelf_complete",
                self.save.has_story_flag(FLAG_SOUTHERN_SHELF_EXIT_UNLOCKED)
                    || self.save.is_boss_defeated(BOSS_ID_CAPTAIN_FLYNT)
                    || self.save.has_story_flag(FLAG_CAPTAIN_FLYNT_DEFEATED),
            ),
            (
                "three_horns_complete",
                self.save.has_story_flag(FLAG_ICE_SANCTUARY_GATE_UNLOCKED)
                    || self.save.has_story_flag(FLAG_SANCTUARY_POWER_CORE_INSTALLED)
                    || self.save.mission_status(MISSION_ROAD_TO_SANCTUARY)
                        == MissionSaveStatus::Completed,
            ),
            (
                "sanctuary_free_roam_ready",
                self.is_sanctuary_free_roam_ready(),
            ),
        ]
    }

    /// Returns deterministic unlock states for the 5 key First-Hour optional side missions
    /// (`UNVERIFIED` host unlock predicates).
    pub fn first_hour_side_mission_unlocks(&self) -> Vec<(&'static str, bool)> {
        let hammerlock_met = self.save.has_story_flag(FLAG_HAMMERLOCK_MET);
        let berg_power_on = self.save.has_story_flag(FLAG_LIARS_BERG_POWER_ON);
        let ss_exit = self.save.has_story_flag(FLAG_SOUTHERN_SHELF_EXIT_UNLOCKED)
            || self.save.is_boss_defeated(BOSS_ID_CAPTAIN_FLYNT);
        let gate_open = self.save.has_story_flag(FLAG_SANC_ARRIVAL_OPEN_GATE);
        let free_roam = self.is_sanctuary_free_roam_ready();
        vec![
            ("Symbiosis", hammerlock_met || free_roam),
            ("Shielded Favors", hammerlock_met),
            ("Handsome Jack Here!", berg_power_on || ss_exit || free_roam),
            ("Do No Harm", gate_open || free_roam),
            ("Rock, Paper, Genocide", free_roam),
        ]
    }

    /// Completes one First-Hour Sanctuary hub onboarding tour beat idempotently (accepting
    /// snake_case or PascalCase tokens). Returns `true` only on the first completion
    /// (**UNVERIFIED** stand-in progression).
    pub fn complete_sanctuary_hub_tour_beat(&mut self, beat: &str) -> bool {
        if self.mode != MapMode::SanctuaryHub {
            return false;
        }
        let Some(parsed) = SanctuaryHubTourBeat::parse(beat) else {
            return false;
        };
        let mut tour = SanctuaryHubTourState::from_save(&self.save);
        if !tour.complete_beat(parsed) {
            return false;
        }
        tour.sync_into_save(&mut self.save);
        true
    }

    /// Returns `true` if the named Sanctuary hub tour beat has been completed (**UNVERIFIED**).
    pub fn is_sanctuary_hub_tour_beat_completed(&self, beat: &str) -> bool {
        if self.mode != MapMode::SanctuaryHub {
            return false;
        }
        let Some(parsed) = SanctuaryHubTourBeat::parse(beat) else {
            return false;
        };
        SanctuaryHubTourState::from_save(&self.save).is_beat_completed(parsed)
    }

    /// Returns how many of the 6 Sanctuary hub onboarding tour beats are complete (`0..=6`).
    pub fn sanctuary_hub_tour_completed_count(&self) -> usize {
        if self.mode != MapMode::SanctuaryHub {
            return 0;
        }
        SanctuaryHubTourState::from_save(&self.save).completed_count()
    }

    /// Returns `true` once all 6 Sanctuary hub onboarding tour beats are completed (**UNVERIFIED**).
    pub fn is_sanctuary_hub_tour_complete(&self) -> bool {
        self.mode == MapMode::SanctuaryHub
            && SanctuaryHubTourState::from_save(&self.save).is_complete()
    }

    /// Returns the slug of the next incomplete Sanctuary hub tour beat, or `None` when complete
    /// (or outside Sanctuary).
    pub fn sanctuary_hub_tour_next_beat(&self) -> Option<&'static str> {
        if self.mode != MapMode::SanctuaryHub {
            return None;
        }
        SanctuaryHubTourState::from_save(&self.save)
            .next_pending_beat()
            .map(|b| b.as_str())
    }

    /// Returns a clean-room own-words objective summary for the next pending Sanctuary hub tour
    /// beat, or a completion string once all 6 beats are finished (**UNVERIFIED**).
    pub fn sanctuary_hub_tour_objective_summary(&self) -> &'static str {
        if self.mode != MapMode::SanctuaryHub {
            return "Sanctuary hub tour unavailable outside Sanctuary";
        }
        SanctuaryHubTourState::from_save(&self.save).next_objective_summary()
    }

    /// Returns the ordered `(beat_slug, completed)` checklist for all 6 Sanctuary hub onboarding
    /// beats (**UNVERIFIED**).
    pub fn sanctuary_hub_tour_checklist(&self) -> Vec<(&'static str, bool)> {
        if self.mode != MapMode::SanctuaryHub {
            return Vec::new();
        }
        SanctuaryHubTourState::from_save(&self.save).checklist()
    }

    /// Returns a read-only snapshot `(completed_count, total_count, is_complete, next_beat_slug,
    /// next_objective_summary)` of [`SanctuaryHubTourState`] while in `Sanctuary_P`, or `None` on
    /// all other maps (**UNVERIFIED** host stand-in).
    pub fn sanctuary_hub_tour_snapshot(
        &self,
    ) -> Option<(usize, usize, bool, Option<&'static str>, &'static str)> {
        if self.mode != MapMode::SanctuaryHub {
            return None;
        }
        let tour = SanctuaryHubTourState::from_save(&self.save);
        Some((
            tour.completed_count(),
            tour.total_count(),
            tour.is_complete(),
            tour.next_pending_beat().map(|b| b.as_str()),
            tour.next_objective_summary(),
        ))
    }

    /// Per-tick Sanctuary hub tour invariant sync (strict no-op outside `Sanctuary_P`; zero
    /// writes on clean saves; **UNVERIFIED** host stand-in).
    pub(super) fn tick_sanctuary_hub_tour(&mut self) {
        if self.mode != MapMode::SanctuaryHub {
            return;
        }
        let tour = SanctuaryHubTourState::from_save(&self.save);
        let _ = tour.sync_into_save(&mut self.save);
    }

}

/// Maps a Sanctuary NPC actor ID to its corresponding [`SanctuaryHubTourBeat`], if any
/// (**UNVERIFIED** host stand-in).
pub(super) fn sanctuary_hub_tour_beat_for_npc(npc_id: &str) -> Option<SanctuaryHubTourBeat> {
    match npc_id.trim().to_ascii_lowercase().as_str() {
        "roland" => Some(SanctuaryHubTourBeat::CrimsonHqBriefing),
        "marcus" => Some(SanctuaryHubTourBeat::MarcusTargetPractice),
        "dr_zed" | "zed" => Some(SanctuaryHubTourBeat::ZedMedIntro),
        "scooter" => Some(SanctuaryHubTourBeat::ScooterGarageVisit),
        "crazy_earl" | "earl" => Some(SanctuaryHubTourBeat::EarlEridiumShop),
        "moxxi" => Some(SanctuaryHubTourBeat::MoxxiLoungeVisit),
        _ => None,
    }
}

// ------------------------------------------------------------------------------------------------
// Wave 23B: Sanctuary Hub Onboarding Tour State Machine (`UNVERIFIED` clean-room stand-in)
// ------------------------------------------------------------------------------------------------

const FLAG_SANC_TOUR_CRIMSON_HQ_BRIEFING: &str = "ep4_tour_crimson_hq_briefing";
const FLAG_SANC_TOUR_MARCUS_TARGET_PRACTICE: &str = "ep4_tour_marcus_target_practice";
const FLAG_SANC_TOUR_ZED_MED_INTRO: &str = "ep4_tour_zed_med_intro";
const FLAG_SANC_TOUR_SCOOTER_GARAGE_VISIT: &str = "ep4_tour_scooter_garage_visit";
const FLAG_SANC_TOUR_EARL_ERIDIUM_SHOP: &str = "ep4_tour_earl_eridium_shop";
const FLAG_SANC_TOUR_MOXXI_LOUNGE_VISIT: &str = "ep4_tour_moxxi_lounge_visit";

/// First-Hour Sanctuary hub onboarding tour beats (clean-room own-words labels; **`UNVERIFIED`**).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SanctuaryHubTourBeat {
    CrimsonHqBriefing,
    MarcusTargetPractice,
    ZedMedIntro,
    ScooterGarageVisit,
    EarlEridiumShop,
    MoxxiLoungeVisit,
}

impl SanctuaryHubTourBeat {
    /// Canonical ordered list of all six Sanctuary hub onboarding tour beats.
    pub const ALL: [Self; 6] = [
        Self::CrimsonHqBriefing,
        Self::MarcusTargetPractice,
        Self::ZedMedIntro,
        Self::ScooterGarageVisit,
        Self::EarlEridiumShop,
        Self::MoxxiLoungeVisit,
    ];

    /// Returns the canonical snake_case identifier for this beat.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CrimsonHqBriefing => "crimson_hq_briefing",
            Self::MarcusTargetPractice => "marcus_target_practice",
            Self::ZedMedIntro => "zed_med_intro",
            Self::ScooterGarageVisit => "scooter_garage_visit",
            Self::EarlEridiumShop => "earl_eridium_shop",
            Self::MoxxiLoungeVisit => "moxxi_lounge_visit",
        }
    }

    /// Returns a clean-room display label (**UNVERIFIED**).
    #[allow(dead_code)]
    pub const fn label(self) -> &'static str {
        match self {
            Self::CrimsonHqBriefing => "Headquarters Briefing",
            Self::MarcusTargetPractice => "Firing Range Check-In",
            Self::ZedMedIntro => "Clinic Introduction",
            Self::ScooterGarageVisit => "Garage Visit",
            Self::EarlEridiumShop => "Black Market Door",
            Self::MoxxiLoungeVisit => "Lounge Visit",
        }
    }

    /// Returns a clean-room own-words objective hint (**UNVERIFIED**).
    pub const fn objective_hint(self) -> &'static str {
        match self {
            Self::CrimsonHqBriefing => "Meet the command team inside headquarters",
            Self::MarcusTargetPractice => "Visit the munitions counter and test the range",
            Self::ZedMedIntro => "Check in at the town clinic",
            Self::ScooterGarageVisit => "Stop by the vehicle workshop garage",
            Self::EarlEridiumShop => "Locate the rare-mineral black market window",
            Self::MoxxiLoungeVisit => "Drop into the town lounge",
        }
    }

    /// Returns the primary NPC actor ID associated with this beat.
    #[allow(dead_code)]
    pub const fn npc_id(self) -> &'static str {
        match self {
            Self::CrimsonHqBriefing => "roland",
            Self::MarcusTargetPractice => "marcus",
            Self::ZedMedIntro => "dr_zed",
            Self::ScooterGarageVisit => "scooter",
            Self::EarlEridiumShop => "crazy_earl",
            Self::MoxxiLoungeVisit => "moxxi",
        }
    }

    /// Returns the persistent story flag key recording completion of this beat.
    pub const fn story_flag(self) -> &'static str {
        match self {
            Self::CrimsonHqBriefing => FLAG_SANC_TOUR_CRIMSON_HQ_BRIEFING,
            Self::MarcusTargetPractice => FLAG_SANC_TOUR_MARCUS_TARGET_PRACTICE,
            Self::ZedMedIntro => FLAG_SANC_TOUR_ZED_MED_INTRO,
            Self::ScooterGarageVisit => FLAG_SANC_TOUR_SCOOTER_GARAGE_VISIT,
            Self::EarlEridiumShop => FLAG_SANC_TOUR_EARL_ERIDIUM_SHOP,
            Self::MoxxiLoungeVisit => FLAG_SANC_TOUR_MOXXI_LOUNGE_VISIT,
        }
    }

    /// Parses a hub tour beat token (snake_case or PascalCase, case-insensitive).
    pub fn parse(token: &str) -> Option<Self> {
        let norm: String = token
            .trim()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .flat_map(|c| c.to_lowercase())
            .collect();
        match norm.as_str() {
            "crimsonhqbriefing" => Some(Self::CrimsonHqBriefing),
            "marcustargetpractice" => Some(Self::MarcusTargetPractice),
            "zedmedintro" => Some(Self::ZedMedIntro),
            "scootergaragevisit" => Some(Self::ScooterGarageVisit),
            "earleridiumshop" => Some(Self::EarlEridiumShop),
            "moxxiloungevisit" => Some(Self::MoxxiLoungeVisit),
            _ => None,
        }
    }
}

/// Idempotent tracker for the six First-Hour Sanctuary hub onboarding tour beats
/// (clean-room own-words state; **`UNVERIFIED`**).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SanctuaryHubTourState {
    pub crimson_hq_briefing: bool,
    pub marcus_target_practice: bool,
    pub zed_med_intro: bool,
    pub scooter_garage_visit: bool,
    pub earl_eridium_shop: bool,
    pub moxxi_lounge_visit: bool,
}

impl SanctuaryHubTourState {
    /// Creates an initial tour state with all six beats pending.
    #[allow(dead_code)]
    pub const fn new() -> Self {
        Self {
            crimson_hq_briefing: false,
            marcus_target_practice: false,
            zed_med_intro: false,
            scooter_garage_visit: false,
            earl_eridium_shop: false,
            moxxi_lounge_visit: false,
        }
    }

    /// Marks `beat` complete idempotently, returning `true` only on the first completion.
    pub fn complete_beat(&mut self, beat: SanctuaryHubTourBeat) -> bool {
        let slot = match beat {
            SanctuaryHubTourBeat::CrimsonHqBriefing => &mut self.crimson_hq_briefing,
            SanctuaryHubTourBeat::MarcusTargetPractice => &mut self.marcus_target_practice,
            SanctuaryHubTourBeat::ZedMedIntro => &mut self.zed_med_intro,
            SanctuaryHubTourBeat::ScooterGarageVisit => &mut self.scooter_garage_visit,
            SanctuaryHubTourBeat::EarlEridiumShop => &mut self.earl_eridium_shop,
            SanctuaryHubTourBeat::MoxxiLoungeVisit => &mut self.moxxi_lounge_visit,
        };
        if *slot {
            return false;
        }
        *slot = true;
        true
    }

    /// Returns `true` if `beat` has been completed.
    pub const fn is_beat_completed(&self, beat: SanctuaryHubTourBeat) -> bool {
        match beat {
            SanctuaryHubTourBeat::CrimsonHqBriefing => self.crimson_hq_briefing,
            SanctuaryHubTourBeat::MarcusTargetPractice => self.marcus_target_practice,
            SanctuaryHubTourBeat::ZedMedIntro => self.zed_med_intro,
            SanctuaryHubTourBeat::ScooterGarageVisit => self.scooter_garage_visit,
            SanctuaryHubTourBeat::EarlEridiumShop => self.earl_eridium_shop,
            SanctuaryHubTourBeat::MoxxiLoungeVisit => self.moxxi_lounge_visit,
        }
    }

    /// Returns how many beats are currently completed (`0..=6`).
    pub const fn completed_count(&self) -> usize {
        (self.crimson_hq_briefing as usize)
            + (self.marcus_target_practice as usize)
            + (self.zed_med_intro as usize)
            + (self.scooter_garage_visit as usize)
            + (self.earl_eridium_shop as usize)
            + (self.moxxi_lounge_visit as usize)
    }

    /// Returns the total number of onboarding tour beats (`6`).
    pub const fn total_count(&self) -> usize {
        SanctuaryHubTourBeat::ALL.len()
    }

    /// Returns `true` when all six beats are complete.
    pub const fn is_complete(&self) -> bool {
        self.completed_count() == self.total_count()
    }

    /// Returns the first incomplete beat in canonical order, or `None` once all are done.
    pub fn next_pending_beat(&self) -> Option<SanctuaryHubTourBeat> {
        SanctuaryHubTourBeat::ALL
            .into_iter()
            .find(|&beat| !self.is_beat_completed(beat))
    }

    /// Returns a concise clean-room summary of the next pending beat, or completion text.
    pub fn next_objective_summary(&self) -> &'static str {
        match self.next_pending_beat() {
            Some(beat) => beat.objective_hint(),
            None => "Sanctuary hub onboarding complete",
        }
    }

    /// Returns the ordered `(beat_slug, completed)` checklist.
    pub fn checklist(&self) -> Vec<(&'static str, bool)> {
        SanctuaryHubTourBeat::ALL
            .into_iter()
            .map(|beat| (beat.as_str(), self.is_beat_completed(beat)))
            .collect()
    }

    /// Reconstructs tour state from `CampaignSaveState` story flags.
    pub fn from_save(save: &CampaignSaveState) -> Self {
        Self {
            crimson_hq_briefing: save.has_story_flag(FLAG_SANC_TOUR_CRIMSON_HQ_BRIEFING),
            marcus_target_practice: save.has_story_flag(FLAG_SANC_TOUR_MARCUS_TARGET_PRACTICE),
            zed_med_intro: save.has_story_flag(FLAG_SANC_TOUR_ZED_MED_INTRO),
            scooter_garage_visit: save.has_story_flag(FLAG_SANC_TOUR_SCOOTER_GARAGE_VISIT),
            earl_eridium_shop: save.has_story_flag(FLAG_SANC_TOUR_EARL_ERIDIUM_SHOP),
            moxxi_lounge_visit: save.has_story_flag(FLAG_SANC_TOUR_MOXXI_LOUNGE_VISIT),
        }
    }

    /// Persists completed tour beat flags idempotently into `save`.
    pub fn sync_into_save(&self, save: &mut CampaignSaveState) -> usize {
        let mut added = 0usize;
        for beat in SanctuaryHubTourBeat::ALL {
            if self.is_beat_completed(beat) && save.mark_story_flag(beat.story_flag()) {
                added += 1;
            }
        }
        added
    }
}

#[cfg(test)]
mod wave23_sanctuary_unit_tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn sanctuary_hub_tour_is_send_sync_and_idempotent() {
        assert_send_sync::<SanctuaryHubTourBeat>();
        assert_send_sync::<SanctuaryHubTourState>();

        let mut tour = SanctuaryHubTourState::new();
        assert_eq!(tour.completed_count(), 0);
        assert_eq!(tour.total_count(), 6);
        assert!(!tour.is_complete());
        assert_eq!(
            tour.next_pending_beat(),
            Some(SanctuaryHubTourBeat::CrimsonHqBriefing)
        );
        assert!(tour.complete_beat(SanctuaryHubTourBeat::MarcusTargetPractice));
        assert!(!tour.complete_beat(SanctuaryHubTourBeat::MarcusTargetPractice));
        assert_eq!(tour.completed_count(), 1);
        assert_eq!(
            tour.next_pending_beat(),
            Some(SanctuaryHubTourBeat::CrimsonHqBriefing)
        );
        for beat in SanctuaryHubTourBeat::ALL {
            let _ = tour.complete_beat(beat);
        }
        assert!(tour.is_complete());
        assert_eq!(tour.next_pending_beat(), None);
        assert_eq!(
            tour.next_objective_summary(),
            "Sanctuary hub onboarding complete"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wave42_sanctuary_bounty_board_prefers_resolved_interactable_and_actor_over_fallback() {
        let origin = [10.0_f32, 20.0, 30.0];
        let mut ctrl = EarlyCampaignController::for_map_with_yaw(
            "Sanctuary_P",
            origin,
            0.0,
            CampaignSaveState::default(),
            LevelTravelPortalSet::empty(),
        );
        let fallback_expected = [origin[0] + 410.0, origin[1] - 40.0, origin[2] + 95.0];
        let base_markers = ctrl.sanctuary_world_mission_markers(origin, 0.0);
        assert_eq!(
            base_markers
                .iter()
                .find(|m| m.label.as_deref() == Some("Sanctuary Bounty Board"))
                .expect("fallback Sanctuary Bounty Board marker")
                .world_pos,
            fallback_expected
        );

        // Non-finite Bounty Board interactable is skipped cleanly.
        ctrl.interactables.push(StoryInteractable::power_switch(
            "sanctuary_bounty_board_inf",
            "Sanctuary Bounty Board",
            [f32::INFINITY, 0.0, 0.0],
            None,
        ));
        assert_eq!(
            ctrl.sanctuary_world_mission_markers(origin, 0.0)
                .iter()
                .find(|m| m.label.as_deref() == Some("Sanctuary Bounty Board"))
                .unwrap()
                .world_pos,
            fallback_expected
        );

        // Finite resolved Bounty Board interactable overrides the UNVERIFIED offset.
        let cooked_pos = [-3120.0_f32, -8450.0, 2910.0];
        ctrl.interactables.push(StoryInteractable::power_switch(
            "sanctuary_bounty_board",
            "Sanctuary Bounty Board",
            cooked_pos,
            None,
        ));
        assert_eq!(
            ctrl.sanctuary_world_mission_markers(origin, 0.0)
                .iter()
                .find(|m| m.label.as_deref() == Some("Sanctuary Bounty Board"))
                .unwrap()
                .world_pos,
            [cooked_pos[0], cooked_pos[1], cooked_pos[2] + 95.0]
        );
    }
}
