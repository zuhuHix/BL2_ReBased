//! `Sanctuary_P` cooked anchors, initializer & arrival helpers.
//! Split from `early_campaign.rs` (AI-assisted (Antigravity / Gemini Helium)).

use super::*;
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

    // Friendly Sanctuary hub NPCs: uses exact cooked `Sanctuary_Dynamic` poses when supplied,
    // falling back cleanly to the synthetic plaza cluster when no cooked anchors are provided
    // (`UNVERIFIED` host stand-in).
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
}


impl EarlyCampaignController {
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

}
