//! Real-install parity verification for Wave 5 Lane `W5-4-STORY-CHOREOGRAPHY-OPENING-CLAPTRAP`.
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! Reads the user's locally installed `Glacial_P.upk` / `Glacial_Dynamic.upk` at runtime with ZERO
//! hardcoded map coordinates, verbatim dialogue, or embedded game payloads (`AGENTS.md` Rule 1).
//! Run manually with:
//! `cargo test -p ow-host --test glacial_opening_parity_real_install -- --ignored --nocapture`

use std::path::PathBuf;

use ow_assets::story_cast::{StoryActorArchetype, StoryAnimRole, load_story_cast_for_map};
use ow_object::prefix::PropertyPrefix;
use ow_package::package::Package;
use ow_package::props::{self, NoArrayTypes, PropValue};

use ow_host::early_campaign::{
    discover_cooked_chapter1_anchors_in_packages, reconstruct_move_node_path,
};

fn discover_cooked_dir() -> Option<PathBuf> {
    let candidates = [
        std::env::var_os("OW_GAME_DIR").map(PathBuf::from),
        std::env::var_os("OPENWILLOW_BL2").map(PathBuf::from),
        std::env::var_os("OW_BL2_ROOT").map(PathBuf::from),
        Some(PathBuf::from(
            r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2",
        )),
    ];
    for root in candidates.into_iter().flatten() {
        let cooked = if root
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("CookedPCConsole"))
        {
            root
        } else {
            root.join("WillowGame").join("CookedPCConsole")
        };
        if cooked.join("Glacial_Dynamic.upk").is_file() {
            return Some(cooked);
        }
    }
    None
}

fn read_actor_location(pkg: &Package, export_idx: i32) -> Option<[f32; 3]> {
    for prefix in [PropertyPrefix::PlacedActor, PropertyPrefix::Ordinary] {
        let Ok(stream) = props::read_tagged(pkg, export_idx, prefix.bytes(), &NoArrayTypes) else {
            continue;
        };
        if let Some(PropValue::Struct { fields, .. }) = stream
            .entries
            .iter()
            .find(|e| e.name == "Location")
            .map(|e| &e.value)
        {
            let axis = |k: &str| match fields.iter().find(|f| f.name == k).map(|f| &f.value) {
                Some(PropValue::Float(v)) if v.is_finite() => Some(*v),
                _ => None,
            };
            if let (Some(x), Some(y), Some(z)) = (axis("X"), axis("Y"), axis("Z")) {
                return Some([x, y, z]);
            }
        }
    }
    None
}

fn open_upk(path: &std::path::Path) -> Package {
    let raw = std::fs::read(path).expect("read upk bytes");
    let name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Package")
        .to_string();
    Package::from_bytes(path.to_path_buf(), name, &raw).expect("decode upk package")
}

fn find_export_location_by_leaf(pkg: &Package, leaf_name: &str) -> Option<(String, [f32; 3])> {
    for idx in 1..=(pkg.exports.len() as i32) {
        let Ok(path) = pkg.path_of(idx) else {
            continue;
        };
        let leaf = path.rsplit('.').next().unwrap_or(&path);
        if leaf.eq_ignore_ascii_case(leaf_name)
            && let Some(loc) = read_actor_location(pkg, idx)
        {
            return Some((path, loc));
        }
    }
    None
}

fn xy_dist(a: [f32; 3], b: [f32; 3]) -> f64 {
    let dx = f64::from(a[0]) - f64::from(b[0]);
    let dy = f64::from(a[1]) - f64::from(b[1]);
    ow_core::num::sqrt_f64(dx * dx + dy * dy)
}

#[test]
#[ignore = "requires local installed Borderlands 2 packages (OW_GAME_DIR / OPENWILLOW_BL2 / Steam default)"]
fn glacial_opening_move_nodes_doors_and_clips_real_install_parity() {
    let Some(cooked) = discover_cooked_dir() else {
        eprintln!("Skipping real-install test: Borderlands 2 CookedPCConsole not found.");
        return;
    };

    let dynamic_path = cooked.join("Glacial_Dynamic.upk");
    let persistent_path = cooked.join("Glacial_P.upk");
    let dynamic_pkg = open_upk(&dynamic_path);
    let persistent_pkg = open_upk(&persistent_path);

    // 1. Dynamically extract Chapter 1 anchors & `WillowAIMoveNode` graph (`NextNodes` + `PreviousNodes`).
    let anchors = discover_cooked_chapter1_anchors_in_packages(&[&persistent_pkg, &dynamic_pkg]);
    let nodes = anchors.move_nodes_slice();
    let total_next_links: usize = nodes.iter().map(|n| n.next_indices_slice().len()).sum();
    let total_prev_links: usize = nodes.iter().map(|n| n.prev_indices_slice().len()).sum();
    eprintln!(
        "Glacial_Dynamic move graph: {} nodes, {} forward NextNodes links, {} PreviousNodes links",
        nodes.len(),
        total_next_links,
        total_prev_links
    );
    assert!(
        nodes.len() >= 80,
        "expected >= 80 WillowAIMoveNode/WillowWaypoint exports in Glacial_Dynamic.upk, got {}",
        nodes.len()
    );
    assert!(
        total_next_links > 30,
        "AIMoveNodeLink NextNodes struct decoding must recover > 30 forward links, got {total_next_links}"
    );

    // 2. Dynamically verify key cooked landmarks resolve without hardcoded coordinates.
    let (stage_path, stage_pos) = find_export_location_by_leaf(&dynamic_pkg, "WillowAIMoveNode_18")
        .expect("WillowAIMoveNode_18 intro stage mark must resolve");
    let (front_path, front_door_pos) = find_export_location_by_leaf(&dynamic_pkg, "InterpActor_15")
        .expect("InterpActor_15 front door must resolve");
    let (rear_path, rear_exit_pos) = find_export_location_by_leaf(&dynamic_pkg, "InterpActor_18")
        .expect("InterpActor_18 rear exit must resolve");
    let cabinet_pos = anchors
        .pistol_cabinet
        .expect("Ep1_WeaponLocker pistol cabinet anchor must resolve");
    let (_, player_start_pos) =
        find_export_location_by_leaf(&persistent_pkg, "WillowCoopPlayerStart_1")
            .or_else(|| find_export_location_by_leaf(&dynamic_pkg, "WillowCoopPlayerStart_1"))
            .unwrap_or_else(|| (stage_path.clone(), stage_pos));
    let spawn_stage_uu = xy_dist(player_start_pos, stage_pos);
    eprintln!(
        "Resolved landmarks: stage={stage_path}, front={front_path}, rear={rear_path}, spawn->stage={spawn_stage_uu:?} uu"
    );
    assert!(
        xy_dist(player_start_pos, stage_pos) <= 600.0,
        "WillowAIMoveNode_18 stage mark must sit within 600 uu of spawn"
    );
    assert!(
        xy_dist(front_door_pos, rear_exit_pos) > 1_000.0,
        "front and rear shelter doors must be distinct placed actors"
    );

    // 3. Reconstruct Claptrap's spawn -> Front Door and spawn -> Shelter paths and assert ZERO
    //    multi-thousand-uu air-bridge jumps across the frozen pond (every hop <= 2,500 uu)!
    let path_to_front = reconstruct_move_node_path(nodes, stage_pos, front_door_pos);
    let path_to_shelter = reconstruct_move_node_path(nodes, stage_pos, cabinet_pos);
    eprintln!(
        "Spawn -> Front Door path: {} waypoints; Spawn -> Shelter path: {} waypoints",
        path_to_front.len(),
        path_to_shelter.len()
    );
    assert!(
        path_to_front.len() >= 6,
        "spawn -> Front Door path must traverse the grounded snow/road chain, got {} waypoints",
        path_to_front.len()
    );
    assert!(
        path_to_shelter.len() >= 10,
        "spawn -> Shelter path must traverse the full grounded chain into Claptrap's Place, got {} waypoints",
        path_to_shelter.len()
    );

    for (label, path) in [
        ("spawn->front_door", &path_to_front),
        ("spawn->shelter", &path_to_shelter),
    ] {
        let mut prev = stage_pos;
        let mut max_hop = 0.0_f64;
        for (i, &wp) in path.iter().enumerate() {
            let hop = xy_dist(prev, wp);
            if hop > max_hop {
                max_hop = hop;
            }
            assert!(
                hop <= 2_500.0,
                "{label} hop {i} exceeded 2,500 uu ({hop:?} uu) — air-bridge shortcut leaked!"
            );
            prev = wp;
        }
        eprintln!("{label} max consecutive horizontal hop = {max_hop:?} uu (<= 2500.0 uu OK)");
    }

    // 4. Verify cooked `Claptrap` & `BossKnuckleDragger` animation clips resolve to exact roles!
    let cast = load_story_cast_for_map(
        &cooked,
        "Glacial_P",
        &[
            StoryActorArchetype::Claptrap,
            StoryActorArchetype::BossKnuckleDragger,
        ],
    );
    let claptrap = cast
        .get(&StoryActorArchetype::Claptrap)
        .expect("Claptrap story cast asset loaded");
    let kd = cast
        .get(&StoryActorArchetype::BossKnuckleDragger)
        .expect("Knuckle Dragger story cast asset loaded");

    assert_eq!(
        claptrap
            .clips
            .get(&StoryAnimRole::IntroDig)
            .map(|c| c.name.as_str()),
        Some("ClaptrapIntro"),
        "Claptrap IntroDig must bind ClaptrapIntro"
    );
    assert_eq!(
        claptrap
            .clips
            .get(&StoryAnimRole::IntroSpeech)
            .map(|c| c.name.as_str()),
        Some("Claptrap_Introduction"),
        "Claptrap IntroSpeech must bind Claptrap_Introduction"
    );
    assert!(
        claptrap.clips.contains_key(&StoryAnimRole::DoorEnter),
        "Claptrap must bind DoorEnter"
    );
    assert_eq!(
        claptrap
            .clips
            .get(&StoryAnimRole::EyeRipVictim)
            .map(|c| c.name.as_str()),
        Some("Titlecard_Knuckledragger_Claptrap"),
        "Claptrap EyeRipVictim must bind Titlecard_Knuckledragger_Claptrap"
    );
    assert!(
        claptrap.clips.contains_key(&StoryAnimRole::BlindIdle),
        "Claptrap must bind BlindIdle"
    );
    assert!(
        claptrap.clips.contains_key(&StoryAnimRole::BlindMove),
        "Claptrap must bind BlindMove"
    );
    assert_eq!(
        kd.clips
            .get(&StoryAnimRole::EyeRip)
            .map(|c| c.name.as_str()),
        Some("Titlecard_Knuckledragger"),
        "Knuckle Dragger EyeRip must bind Titlecard_Knuckledragger"
    );
    assert_eq!(
        kd.clips
            .get(&StoryAnimRole::TitleCard)
            .map(|c| c.name.as_str()),
        Some("Shot_1"),
        "Knuckle Dragger Arena Boss TitleCard must bind Shot_1 (InterpData_1)"
    );
}
