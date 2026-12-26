//! Wave 38 Loot Drop 3D Meshes, Gear Assembly Visuals & Inventory Thumbnails Hardening Suite.
//!
//! Pure-CPU synthetic CI tests (zero `wgpu`, zero raw trig, zero N6 float formatters, zero
//! forbidden literals) plus 1 `#[ignore = "requires local BL2 install"]` real-install CPU-only
//! loot-mesh, static-pickup catalog, and gear-visual lookup audit.
//!
//! AI-assisted (Antigravity / Gemini Helium).
//!
//! Synthetic tests use invented fixtures only (`AGENTS.md` Rule 9). Host-tuned framing and cache
//! caps remain labelled `UNVERIFIED` (`AGENTS.md` Rule 7).

use std::path::PathBuf;

use ow_assets::gestalt_mesh::{
    AssembledGestaltMesh, DecodedGestaltDef, GestaltBounds, GestaltPartBounds, GestaltPartInfo,
    filter_gestalt_mesh,
};
use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkeletalMesh, SkinSection, SkinVertex};
use ow_assets::skeletal_lods::NativeSkeletalMesh;
use ow_core::DetMap;
use ow_host::anim::gpu::SkinnedMaterialSpec;
use ow_host::anim::pose::Skeleton;
use ow_host::frame::Mat4;
use ow_host::gear_visuals::{
    ARTIFACT_FALLBACK_MATERIAL, ARTIFACT_GESTALT_DEF, CASH_PICKUP_FALLBACK_MESH, CASH_PICKUP_MESH,
    DeployedSkillKind, DeployedSkillVisualOptions, GRENADE_GESTALT_DEF, GearVisualSpec,
    SHIELD_FALLBACK_MATERIAL, SHIELD_GESTALT_DEF, SIREN_CLASSMOD_FALLBACK_MATERIAL,
    SIREN_CLASSMOD_MESH, STARTUP_PACKAGE, build_deployed_skill_render_parts_with_options,
    deployed_skill_bounds, native_skeletal_to_assembled,
};
use ow_host::interact::{LootContainerKind, LootContainerMeshHint};
use ow_host::inventory::GearSlotKind;
use ow_host::loadout::{GestaltParts, LoadoutSlot, WeaponFamily};
use ow_host::loot::{LootBeamVisual, LootPickup3dKind, LootPickupKind, LootWorldState};
use ow_host::loot_meshes::{
    ContainerActorTransform, ContainerComponentTransform, CookedContainerTransformTable,
    LootBeamRarityTier, MAX_VISIBLE_LOOT_CONTAINERS, MAX_VISIBLE_WORLD_PICKUPS,
    MAX_WORLD_PICKUP_FAILED_KEYS, MAX_WORLD_PICKUP_GEAR_BASE_CACHE,
    MAX_WORLD_PICKUP_TEMPLATE_CACHE, PrewarmedStaticPickupCatalog, classify_pickup_beam_fx_profile,
    compose_attached_actor_affine, compose_container_world_affine, compute_pickup_beam_anchor,
    derive_cavity_backing, derive_led_indicators, eval_loot_beam_base_pool_mask,
    eval_loot_beam_crown_mask, eval_loot_beam_spire_mask,
    load_container_socket_poses_for_cooked_dir, load_loot_container_templates,
    load_static_pickup_catalog_from_packages, loot_container_led_state,
    loot_container_name_supports_status_led, loot_container_supports_cavity_backing,
    loot_container_supports_status_led, mesh_ground_lift_z_uu, mesh_local_aabb,
    pickup_hover_spin_offset, sanitize_open_fraction, static_pickup_catalog_specs,
    transformed_aabb_world, world_pickup_matrix, world_pickup_matrix_from_basis,
};
use ow_host::inventory_thumbs::{
    AssembledPartTemplate, DEFAULT_BASE_MESH_CACHE_CAPACITY, DEFAULT_BUDGET_CPU_FALLBACKS_PER_FRAME,
    DEFAULT_BUDGET_THUMBS_PER_FRAME, DEFAULT_PART_TEMPLATE_CACHE_CAPACITY,
    DEFAULT_SCRATCH_POOL_CAPACITY, DEFAULT_THUMB_CACHE_CAPACITY, GEAR_ICON_HEIGHT, GEAR_ICON_WIDTH,
    ItemVisualSignature, MAX_CARD_OCCLUDERS, PartTemplateCache, PartTemplateKey, ThumbKey,
    ThumbLruCache, ThumbnailBatchRequest, ThumbnailRenderBudget, WEAPON_THUMB_HEIGHT,
    WEAPON_THUMB_WIDTH, WeaponThumbPose, compute_gear_thumb_framing, compute_weapon_thumb_framing,
    compute_weapon_thumb_framing_with_lighting, normalize_card_occluders, render_batch_budgeted,
    render_gear_icon_rgba, render_weapon_fallback_rgba,
};
use ow_host::viewmodel::WeaponVisualSlot;
use ow_host::weapon::WeaponStats;
use ow_package::package::Package;

const ALL_BL2_WEAPON_MANUFACTURERS: [&str; 8] = [
    "Jakobs", "Maliwan", "Dahl", "Hyperion", "Torgue", "Vladof", "Bandit", "Tediore",
];

const ALL_SHIELD_ARCHETYPE_MANUFACTURERS: [&str; 8] = [
    "Anshin",   // Adaptive
    "Pangolin", // Turtle
    "Hyperion", // Amp
    "Vladof",   // Absorb
    "Bandit",   // Roid / Maylay
    "Maliwan",  // Nova / Spike
    "Dahl",     // Booster
    "Tediore",  // Standard
];

const ALL_RARITIES: [&str; 8] = [
    "Common",
    "Uncommon",
    "Rare",
    "Epic",
    "E-Tech",
    "Legendary",
    "Seraph",
    "Pearlescent",
];

fn synth_weapon_slot(
    manufacturer: &str,
    family: WeaponFamily,
    rarity: &str,
    rarity_color: [f32; 3],
) -> LoadoutSlot {
    let mut stats = WeaponStats::new(25.0, 0.25, Some(1.0), Some(4000.0));
    stats.clip_size = Some(12);
    stats.initial_clip = Some(12);
    let mut slot = LoadoutSlot::new(
        format!("Synth {manufacturer} {}", family.label()),
        manufacturer,
        family,
        rarity,
        10,
        stats,
        GestaltParts::default(),
    );
    slot.rarity_color = rarity_color;
    slot.gestalt_def_path = Some(format!("Synth.{family:?}_GestaltDef"));
    slot.gestalt_fragments = vec![format!("Body_{manufacturer}"), format!("Barrel_{family:?}")];
    slot.skin_material_path = Some(format!("Synth.Mat_{manufacturer}_{rarity}"));
    slot
}

fn synth_weapon_visual(family: WeaponFamily, len_y: f32, width_x: f32, height_z: f32) -> WeaponVisualSlot {
    let hx = width_x * 0.5;
    let hy = len_y * 0.5;
    let hz = height_z * 0.5;
    let pts = [
        [-hx, -hy, -hz * 0.3],
        [hx, -hy, -hz * 0.3],
        [hx, -hy, hz * 0.5],
        [-hx, -hy, hz * 0.5],
        [-hx, hy, -hz * 0.3],
        [hx, hy, -hz * 0.3],
        [hx, hy, hz * 0.5],
        [-hx, hy, hz * 0.5],
        [0.0, 0.0, hz],
        [0.0, hy * 0.3, -hz],
    ];
    let vertices: Vec<SkinVertex> = pts
        .iter()
        .enumerate()
        .map(|(i, &p)| SkinVertex::new(p, [0.5, 0.5], i, vec![Influence::new(0, 1.0)]))
        .collect();
    let indices = vec![
        0, 1, 2, 0, 2, 3, 4, 6, 5, 4, 7, 6, 0, 4, 5, 0, 5, 1, 2, 6, 7, 2, 7, 3, 2, 6, 8, 0, 4, 9,
    ];
    let mesh = SkeletalMesh::new(
        vec![Bone::new("Root", None, BoneTransform::IDENTITY)],
        vertices,
        indices,
        vec![SkinSection::new(0, 0, 10)],
        vec!["None".to_string()],
    );
    let base = NativeSkeletalMesh::new(
        mesh,
        vec![[0.0, 1.0, 0.0]; pts.len()],
        vec!["None".to_string()],
        Vec::new(),
        [0.0, 0.0, 0.0],
        [hx, hy, hz],
    );
    let def = DecodedGestaltDef::new(
        1,
        None,
        vec![GestaltPartInfo::new("Body", 0, 0, 10)],
        vec![GestaltPartBounds::new(
            "Body",
            GestaltBounds::new([0.0, 0.0, 0.0], [hx, hy, hz], hx + hy + hz),
        )],
        Vec::new(),
    );
    let assembled = filter_gestalt_mesh(&base, &def, &["Body"]).expect("synthetic gestalt");
    WeaponVisualSlot::from_assembled(
        format!("Synth {family:?}"),
        family,
        assembled,
        vec![SkinnedMaterialSpec::default()],
    )
    .expect("synthetic visual slot")
}

fn synth_box_skeletal_mesh(min: [f32; 3], max: [f32; 3]) -> SkeletalMesh {
    let corners = [
        [min[0], min[1], min[2]],
        [max[0], min[1], min[2]],
        [max[0], max[1], min[2]],
        [min[0], max[1], min[2]],
        [min[0], min[1], max[2]],
        [max[0], min[1], max[2]],
        [max[0], max[1], max[2]],
        [min[0], max[1], max[2]],
    ];
    let vertices: Vec<SkinVertex> = corners
        .iter()
        .enumerate()
        .map(|(i, &p)| SkinVertex::new(p, [0.25, 0.75], i, vec![Influence::new(0, 1.0)]))
        .collect();
    let indices = vec![
        0, 2, 1, 0, 3, 2, 4, 5, 6, 4, 6, 7, 0, 1, 5, 0, 5, 4, 2, 3, 7, 2, 7, 6, 0, 4, 7, 0, 7, 3,
        1, 2, 6, 1, 6, 5,
    ];
    SkeletalMesh::new(
        vec![Bone::new("Root", None, BoneTransform::IDENTITY)],
        vertices,
        indices,
        vec![SkinSection::new(0, 0, 12)],
        vec!["SynthMat".to_string()],
    )
}

fn synth_assembled_mesh(min: [f32; 3], max: [f32; 3]) -> AssembledGestaltMesh {
    let mesh = synth_box_skeletal_mesh(min, max);
    let normals = vec![[0.0, 0.0, 1.0]; mesh.vertices.len()];
    let center = [
        0.5 * (min[0] + max[0]),
        0.5 * (min[1] + max[1]),
        0.5 * (min[2] + max[2]),
    ];
    let extent = [
        (max[0] - min[0]).abs() * 0.5,
        (max[1] - min[1]).abs() * 0.5,
        (max[2] - min[2]).abs() * 0.5,
    ];
    let native = NativeSkeletalMesh::new(
        mesh,
        normals,
        vec!["SynthMat".to_string()],
        Vec::new(),
        center,
        extent,
    );
    native_skeletal_to_assembled(&native).expect("synthetic assembled box")
}

fn has_opaque_pixels(rgba: &[u8]) -> bool {
    rgba.chunks_exact(4).any(|px| px[3] > 200)
}

fn synth_beam(label: &str, color_rgb: [f32; 3], height: f32, radius: f32) -> LootBeamVisual {
    let mut world = LootWorldState::empty();
    world.spawn_pickup([0.0, 0.0, 10.0], LootPickupKind::Cash { amount: 10 }, None);
    let mut beam = world.loot_beams()[0].clone();
    beam.position = [0.0, 0.0, 10.0];
    beam.color_rgb = color_rgb;
    beam.height = height;
    beam.radius = radius;
    beam.rarity_label = label.to_string();
    beam
}

#[test]
fn wave38_all_8_manufacturers_and_6_weapon_classes_thumb_descriptors_and_framing() {
    let expected_weapon_bytes = (WEAPON_THUMB_WIDTH * WEAPON_THUMB_HEIGHT * 4) as usize;
    let mut distinct_sigs = DetMap::<u64, usize>::new();

    for &family in &WeaponFamily::ALL {
        let pose = WeaponThumbPose::for_family(family);
        assert!(pose.cam_yaw_deg.is_finite() && pose.cam_yaw_deg > 90.0 && pose.cam_yaw_deg < 130.0);
        assert!(pose.cam_pitch_deg.is_finite() && pose.cam_pitch_deg < 0.0 && pose.cam_pitch_deg > -45.0);
        assert!(pose.nose_up_deg.is_finite() && (0.0..=10.0).contains(&pose.nose_up_deg));
        assert!(pose.fill_x.is_finite() && (0.5..=0.96).contains(&pose.fill_x));
        assert!(pose.fill_y.is_finite() && (0.5..=0.92).contains(&pose.fill_y));

        let visual = synth_weapon_visual(family, 60.0, 12.0, 18.0);
        let (framing, lighting) =
            compute_weapon_thumb_framing_with_lighting(&visual, WEAPON_THUMB_WIDTH, WEAPON_THUMB_HEIGHT)
                .expect("finite weapon framing");
        assert!(framing.placement.is_finite());
        assert!(framing.view_proj.is_finite());
        assert!(framing.eye.iter().all(|c| c.is_finite()));
        assert!(framing.aabb_min.iter().all(|c| c.is_finite()));
        assert!(framing.aabb_max.iter().all(|c| c.is_finite()));
        assert!(framing.ndc_min[0] >= -1.0 && framing.ndc_max[0] <= 1.0);
        assert!(framing.ndc_min[1] >= -1.0 && framing.ndc_max[1] <= 1.0);
        assert!(lighting.sun_direction.iter().all(|c| c.is_finite()));

        let fb_rgba = render_weapon_fallback_rgba(family, [0.95, 0.52, 0.12]);
        assert_eq!(fb_rgba.len(), expected_weapon_bytes);
        assert!(has_opaque_pixels(&fb_rgba), "fallback icon empty for {family:?}");

        for (m_idx, &maker) in ALL_BL2_WEAPON_MANUFACTURERS.iter().enumerate() {
            let rarity = ALL_RARITIES[m_idx % ALL_RARITIES.len()];
            let slot = synth_weapon_slot(maker, family, rarity, [0.9, 0.5, 0.15]);
            let key_a = ThumbKey::for_weapon(100 + m_idx as u64, &slot);
            let key_b = ThumbKey::for_weapon(200 + m_idx as u64, &slot);
            let sig_a = key_a.visual_signature();
            let sig_b = key_b.visual_signature();
            assert_eq!(sig_a, sig_b, "signature must ignore item_id for {maker} {family:?}");
            assert_eq!(sig_a.fingerprint(), sig_b.fingerprint());
            assert!(key_a.part_template_key().is_some());
            *distinct_sigs.entry(sig_a.fingerprint()).or_insert(0) += 1;

            let beam = synth_beam(rarity, [0.95, 0.55, 0.10], 120.0, 3.0);
            let profile = classify_pickup_beam_fx_profile(
                &LootPickup3dKind::Weapon {
                    slot: Box::new(slot),
                },
                &beam,
            );
            assert!(profile.base_pool_radius_uu.is_finite() && profile.base_pool_radius_uu > 0.0);
            assert!(profile.spire_half_width_uu.is_finite() && profile.spire_half_width_uu > 0.0);
            assert!(profile.height_scale.is_finite() && profile.height_scale > 0.0);
        }
    }
    assert_eq!(
        distinct_sigs.len(),
        WeaponFamily::ALL.len() * ALL_BL2_WEAPON_MANUFACTURERS.len(),
        "every (manufacturer, family) pair should yield a distinct visual signature"
    );
}

#[test]
fn wave38_shields_grenades_classmods_relics_and_static_pickups_coverage() {
    let expected_gear_bytes = (GEAR_ICON_WIDTH * GEAR_ICON_HEIGHT * 4) as usize;

    // 1. All 8 shield manufacturers covering BL2 shield archetypes (Adaptive, Turtle, Amp, Absorb,
    //    Roid/Maylay, Nova/Spike, Booster, Standard) plus starter shields.
    for (idx, &maker) in ALL_SHIELD_ARCHETYPE_MANUFACTURERS.iter().enumerate() {
        let rarity = ALL_RARITIES[idx % ALL_RARITIES.len()];
        let spec = GearVisualSpec::default_for_gear(GearSlotKind::Shield, maker, rarity);
        assert!(spec.is_gestalt(), "shield {maker} must be Gestalt");
        assert!(spec.has_3d_asset());
        assert_eq!(spec.gestalt_def_path.as_deref(), Some(SHIELD_GESTALT_DEF));
        assert_eq!(spec.fallback_material_path(), Some(SHIELD_FALLBACK_MATERIAL));
        assert!(spec.gestalt_fragments.len() >= 4);
    }
    assert!(GearVisualSpec::starter_anshin_shield().is_gestalt());
    assert!(GearVisualSpec::starter_pangolin_shield().is_gestalt());

    // 2. Grenade mods across all manufacturers + 5 delivery modes represented via fragment/starter specs.
    for &maker in ["Torgue", "Hyperion", "Vladof", "Dahl", "Tediore", "Bandit", "Maliwan"].iter() {
        let spec = GearVisualSpec::default_for_gear(GearSlotKind::GrenadeMod, maker, "Rare");
        assert!(spec.is_gestalt(), "grenade {maker} must be Gestalt");
        assert_eq!(spec.gestalt_def_path.as_deref(), Some(GRENADE_GESTALT_DEF));
        assert!(spec.fallback_material_path().is_some());
    }
    let delivery_specs = [
        ("Lobbed", GearVisualSpec::starter_maliwan_grenade()),
        ("Longbow", GearVisualSpec::starter_torgue_grenade()),
        (
            "Homing",
            GearVisualSpec::default_for_gear(GearSlotKind::GrenadeMod, "Tediore", "Epic"),
        ),
        (
            "BouncingBetty",
            GearVisualSpec::default_for_gear(GearSlotKind::GrenadeMod, "Dahl", "Rare"),
        ),
        (
            "Rubberized",
            GearVisualSpec {
                gestalt_def_path: Some(GRENADE_GESTALT_DEF.to_string()),
                gestalt_mesh_path: None,
                gestalt_fragments: vec!["Grenade_Bandit".to_string(), "Grenade_Rubberized".to_string()],
                skeletal_mesh_path: None,
                material_path: None,
            },
        ),
    ];
    for (mode, spec) in delivery_specs {
        assert!(spec.is_gestalt(), "grenade delivery mode {mode} must be valid Gestalt");
        assert!(spec.has_3d_asset());
    }

    // 3. Maya Class Mods & Relics across manufacturers + fallback handling.
    let maya_com = GearVisualSpec::starter_siren_class_mod();
    assert!(maya_com.is_skeletal());
    assert_eq!(maya_com.skeletal_mesh_path.as_deref(), Some(SIREN_CLASSMOD_MESH));
    assert_eq!(maya_com.fallback_material_path(), Some(SIREN_CLASSMOD_FALLBACK_MATERIAL));
    for &maker in &["Maliwan", "Anshin", "UnknownBrand"] {
        let com = GearVisualSpec::default_for_gear(GearSlotKind::ClassMod, maker, "Legendary");
        assert!(com.is_skeletal());
        assert_eq!(com.skeletal_mesh_path.as_deref(), Some(SIREN_CLASSMOD_MESH));
        assert_eq!(com.fallback_material_path(), Some(SIREN_CLASSMOD_FALLBACK_MATERIAL));
    }
    let relic = GearVisualSpec::starter_proficiency_relic();
    assert!(relic.is_gestalt());
    assert_eq!(relic.gestalt_def_path.as_deref(), Some(ARTIFACT_GESTALT_DEF));
    assert_eq!(relic.fallback_material_path(), Some(ARTIFACT_FALLBACK_MATERIAL));

    // 4. All 4 gear slot icon rasterizers & 3D gear thumbnail framing.
    for &kind in &GearSlotKind::ALL {
        let rgba = render_gear_icon_rgba(kind, [0.22, 0.72, 1.0]);
        assert_eq!(rgba.len(), expected_gear_bytes);
        assert!(has_opaque_pixels(&rgba), "gear icon empty for {kind:?}");

        let vis = synth_weapon_visual(WeaponFamily::Pistol, 30.0, 14.0, 32.0);
        let (framing, lighting) = compute_gear_thumb_framing(kind, &vis, GEAR_ICON_WIDTH, GEAR_ICON_HEIGHT)
            .expect("finite gear framing");
        assert!(framing.view_proj.is_finite());
        assert!(framing.eye.iter().all(|c| c.is_finite()));
        assert!(framing.ndc_min[0] >= -1.0 && framing.ndc_max[0] <= 1.0);
        assert!(framing.ndc_min[1] >= -1.0 && framing.ndc_max[1] <= 1.0);
        assert!(lighting.sun_direction.iter().all(|c| c.is_finite()));
    }

    // 5. All 11 canonical static world pickups (6 ammo boxes + grenade + health + cash + eridium bar/container).
    let catalog_specs = static_pickup_catalog_specs();
    assert_eq!(catalog_specs.len(), 11);
    for spec in &catalog_specs {
        assert!(spec.is_static_mesh(), "expected static mesh pickup: {spec:?}");
        assert!(spec.has_3d_asset());
    }
    assert_eq!(
        GearVisualSpec::cash_pickup().skeletal_mesh_path.as_deref(),
        Some(CASH_PICKUP_MESH)
    );
    assert_eq!(
        GearVisualSpec::cash_pickup_fallback().skeletal_mesh_path.as_deref(),
        Some(CASH_PICKUP_FALLBACK_MESH)
    );

    // 6. Deployed action skill 3D descriptors stay finite across all 5 kinds + full kit.
    for &kind in &DeployedSkillKind::ALL {
        let opts = if matches!(kind, DeployedSkillKind::SabreTurret) {
            DeployedSkillVisualOptions::sabre_full_kit()
        } else {
            DeployedSkillVisualOptions::default()
        };
        let parts = build_deployed_skill_render_parts_with_options(
            kind,
            [100.0, -50.0, 12.0],
            f32::NAN,
            f32::INFINITY,
            -1.0,
            f32::NAN,
            opts,
        );
        assert!(!parts.is_empty());
        assert!(parts.iter().all(|p| p.is_finite()));
        assert!(deployed_skill_bounds(&parts).is_some());
        assert!(
            build_deployed_skill_render_parts_with_options(
                kind,
                [f32::NAN, 0.0, 0.0],
                0.0,
                0.0,
                0.0,
                0.0,
                opts,
            )
            .is_empty()
        );
    }
}

#[test]
fn wave38_nan_inf_degenerate_bounds_and_missing_parts_resilience() {
    // 1. Whitespace-only fragments must NOT count as valid Gestalt gear.
    let blank_frags = GearVisualSpec {
        gestalt_def_path: Some(SHIELD_GESTALT_DEF.to_string()),
        gestalt_mesh_path: None,
        gestalt_fragments: vec!["".to_string(), "   ".to_string()],
        skeletal_mesh_path: None,
        material_path: None,
    };
    assert!(!blank_frags.is_gestalt());
    assert!(!blank_frags.has_3d_asset());
    assert!(!GearVisualSpec::default().has_3d_asset());

    // 2. Non-finite vertices and empty meshes rejected cleanly without panicking.
    let bad_mesh = SkeletalMesh::new(
        vec![Bone::new("Root", None, BoneTransform::IDENTITY)],
        vec![SkinVertex::new(
            [f32::NAN, 0.0, 0.0],
            [0.0, 0.0],
            0,
            vec![Influence::new(0, 1.0)],
        )],
        vec![0, 0, 0],
        vec![SkinSection::new(0, 0, 1)],
        vec!["Mat".to_string()],
    );
    assert!(mesh_local_aabb(&bad_mesh).is_none());
    let bad_native = NativeSkeletalMesh::new(
        bad_mesh,
        vec![[0.0, 0.0, 1.0]],
        vec!["Mat".to_string()],
        Vec::new(),
        [0.0; 3],
        [1.0; 3],
    );
    assert!(native_skeletal_to_assembled(&bad_native).is_err());

    // 3. Degenerate single-point weapon framing stays finite; zero dimensions rejected.
    let point_mesh = synth_weapon_visual(WeaponFamily::SniperRifle, 0.0, 0.0, 0.0);
    assert!(compute_weapon_thumb_framing(&point_mesh, 0, 112).is_err());
    assert!(compute_weapon_thumb_framing(&point_mesh, 256, 0).is_err());
    let pf = compute_weapon_thumb_framing(&point_mesh, WEAPON_THUMB_WIDTH, WEAPON_THUMB_HEIGHT)
        .expect("single-point degenerate framing stays finite");
    assert!(pf.view_proj.is_finite());
    assert!(pf.eye.iter().all(|c| c.is_finite()));

    // 4. Icon rasterizers sanitize NaN/Inf/negative rarity colors cleanly.
    let bad_rgb = [f32::NAN, f32::INFINITY, -3.5];
    assert_eq!(
        render_gear_icon_rgba(GearSlotKind::Shield, bad_rgb).len(),
        (GEAR_ICON_WIDTH * GEAR_ICON_HEIGHT * 4) as usize
    );
    assert_eq!(
        render_weapon_fallback_rgba(WeaponFamily::Launcher, bad_rgb).len(),
        (WEAPON_THUMB_WIDTH * WEAPON_THUMB_HEIGHT * 4) as usize
    );

    // 5. Loot transforms, AABB, beam anchor, hover/spin, and LED/cavity helpers resist NaN/Inf.
    assert!(world_pickup_matrix([f32::NAN, 0.0, 0.0], 0.0, 0.0, 1.0).is_none());
    assert!(world_pickup_matrix([0.0, 0.0, 0.0], f32::INFINITY, 0.0, 1.0).is_none());
    assert!(world_pickup_matrix([0.0, 0.0, 0.0], 0.0, 0.0, 0.0).is_none());
    assert!(world_pickup_matrix([0.0, 0.0, 0.0], 0.0, 0.0, -2.0).is_none());
    assert!(world_pickup_matrix_from_basis([0.0; 3], [[0.0; 3]; 3], 1.0).is_none());
    assert!(
        world_pickup_matrix_from_basis(
            [0.0; 3],
            [[f32::NAN, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            1.0
        )
        .is_none()
    );
    let box_mesh = synth_box_skeletal_mesh([-5.0, -4.0, -2.5], [5.0, 4.0, 6.0]);
    assert!((mesh_ground_lift_z_uu(&box_mesh) - 2.5).abs() < 1e-4);
    let aabb = mesh_local_aabb(&box_mesh).expect("finite box aabb");
    let mat = world_pickup_matrix([10.0, 20.0, 30.0], 45.0, 0.0, 1.0).expect("valid mat");
    let waabb = transformed_aabb_world(&aabb, &mat).expect("world aabb");
    assert!(waabb.is_finite());
    assert!(transformed_aabb_world(&aabb, &Mat4 { cols: [[f32::NAN; 4]; 4] }).is_none());
    let anchor = compute_pickup_beam_anchor([f32::NAN, 1.0, 2.0], [f32::NAN, f32::INFINITY, f32::NAN], Some(&waabb));
    assert!(anchor.iter().all(|c| c.is_finite()));
    assert!(anchor[2] >= waabb.max[2]);

    assert_eq!(sanitize_open_fraction(f32::NAN), 0.0);
    assert_eq!(sanitize_open_fraction(-5.0), 0.0);
    assert_eq!(sanitize_open_fraction(2.0), 1.0);
    assert!(!loot_container_led_state(f32::NAN).is_opened());
    assert!(loot_container_led_state(0.5).is_opened());
    assert!(loot_container_supports_status_led(
        LootContainerMeshHint::HyperionChest,
        LootContainerKind::RedWeaponChest
    ));
    assert!(!loot_container_supports_status_led(
        LootContainerMeshHint::BullymongPile,
        LootContainerKind::TrashPile
    ));
    assert!(!loot_container_name_supports_status_led("Skel_BullymongPile"));
    assert!(loot_container_name_supports_status_led("Skel_HyperionChest"));
    assert!(loot_container_supports_cavity_backing(LootContainerMeshHint::DahlAmmo));

    let leds = derive_led_indicators(LootContainerMeshHint::HyperionChest, &box_mesh, &[]);
    assert!(!leds.is_empty());
    assert!(leds.iter().all(|spec| spec.is_finite_and_bounded(&aabb)));
    let skel = Skeleton::new(&box_mesh).expect("box skeleton");
    let cavity = derive_cavity_backing(LootContainerMeshHint::HyperionChest, &box_mesh, &skel, &[])
        .expect("cavity backing");
    assert!(cavity.is_finite_and_inside(&aabb));

    // Container actor/component transform checks.
    assert!(ContainerActorTransform::from_pos_yaw([f32::NAN, 0.0, 0.0], 0.0).is_none());
    let actor = ContainerActorTransform::from_pos_yaw([10.0, 20.0, 30.0], 0.5).expect("actor");
    let comp = ContainerComponentTransform::default();
    let world_aff = compose_container_world_affine(&actor, &comp, 0.15).expect("world affine");
    assert!(world_aff.is_finite());
    assert!(compose_attached_actor_affine(&actor, &world_aff).is_some());
    let mut table = CookedContainerTransformTable::new();
    table.insert_actor_transform(actor);
    assert_eq!(table.actor_count(), 1);
    assert!(table.resolve_world_affine(LootContainerMeshHint::HyperionChest, [10.0, 20.0, 30.0], 0.5, 0.15).is_some());

    // Hover/spin and beam FX masks remain finite for NaN/Inf inputs.
    let static_eridium = LootPickup3dKind::StaticPickup {
        spec: GearVisualSpec::eridium_bar(),
        rarity_color: [0.6, 0.2, 0.9],
    };
    let hs_bad = pickup_hover_spin_offset(&static_eridium, f32::NAN, 42);
    assert_eq!(hs_bad.hover_z_uu, 0.0);
    assert_eq!(hs_bad.spin_yaw_deg, 0.0);
    let hs_ok = pickup_hover_spin_offset(&static_eridium, 1.25, 42);
    assert!(hs_ok.hover_z_uu.is_finite() && hs_ok.hover_z_uu >= 0.0);
    assert!(hs_ok.spin_yaw_deg.is_finite() && (0.0..360.0).contains(&hs_ok.spin_yaw_deg));
    assert_eq!(eval_loot_beam_crown_mask(f32::NAN, 0.0, true), 0.0);
    assert_eq!(eval_loot_beam_spire_mask(0.0, f32::INFINITY), 0.0);
    assert_eq!(eval_loot_beam_base_pool_mask(f32::NEG_INFINITY, 0.0), 0.0);

    let leg_beam = synth_beam("Legendary", [1.0, 0.5, 0.0], 150.0, 3.0);
    let leg_prof = classify_pickup_beam_fx_profile(&static_eridium, &leg_beam);
    // StaticPickup with explicit "Legendary" label still classifies cleanly without panicking.
    assert!(leg_prof.base_pool_radius_uu.is_finite());
    let pearl_prof = classify_pickup_beam_fx_profile(
        &LootPickup3dKind::Gear {
            kind: GearSlotKind::Shield,
            spec: GearVisualSpec::starter_anshin_shield(),
            rarity_color: [0.0, 1.0, 1.0],
        },
        &synth_beam("Pearlescent", [0.0, 1.0, 1.0], 150.0, 3.0),
    );
    assert_eq!(pearl_prof.rarity_tier, LootBeamRarityTier::Pearlescent);
    assert!(pearl_prof.crown_double_glint);

    // Occluder sanitizer drops non-finite/empty rectangles and caps to MAX_CARD_OCCLUDERS.
    let (n_occ, occs) = normalize_card_occluders(&[
        [f32::NAN, 0.0, 10.0, 10.0],
        [5.0, 5.0, 5.0, 20.0],
        [10.0, 20.0, 50.0, 80.0],
        [100.0, 200.0, 160.0, 240.0],
        [300.0, 300.0, 400.0, 400.0],
    ]);
    assert_eq!(n_occ as usize, MAX_CARD_OCCLUDERS);
    assert_eq!(occs[0], [10.0, 20.0, 50.0, 80.0]);
    assert_eq!(occs[1], [100.0, 200.0, 160.0, 240.0]);
}

#[test]
fn wave38_cache_caps_eviction_determinism_and_budgeting() {
    // All host-tuned cache caps must be strictly positive & bounded.
    assert!(MAX_VISIBLE_LOOT_CONTAINERS > 0 && MAX_VISIBLE_LOOT_CONTAINERS <= 256);
    assert!(MAX_VISIBLE_WORLD_PICKUPS > 0 && MAX_VISIBLE_WORLD_PICKUPS <= 256);
    assert!(MAX_WORLD_PICKUP_TEMPLATE_CACHE >= MAX_VISIBLE_WORLD_PICKUPS);
    assert!(MAX_WORLD_PICKUP_FAILED_KEYS >= MAX_VISIBLE_WORLD_PICKUPS);
    assert!(MAX_WORLD_PICKUP_GEAR_BASE_CACHE >= 16);
    assert!(DEFAULT_THUMB_CACHE_CAPACITY >= 64);
    assert!(DEFAULT_SCRATCH_POOL_CAPACITY >= 2);
    assert!(DEFAULT_BASE_MESH_CACHE_CAPACITY >= 16);
    assert!(DEFAULT_PART_TEMPLATE_CACHE_CAPACITY >= 32);
    assert!(DEFAULT_BUDGET_THUMBS_PER_FRAME >= 1);
    assert!(DEFAULT_BUDGET_CPU_FALLBACKS_PER_FRAME >= 1);

    // Deterministic LRU eviction ordering.
    let mut lru: ThumbLruCache<u32, u32> = ThumbLruCache::new(3);
    assert!(lru.insert(1, 10).is_none());
    assert!(lru.insert(2, 20).is_none());
    assert!(lru.insert(3, 30).is_none());
    assert_eq!(lru.get(&1), Some(&10)); // touch 1 -> oldest is now 2
    assert_eq!(lru.lru_keys_oldest_first(), vec![2, 3, 1]);
    let evicted = lru.insert(4, 40);
    assert_eq!(evicted, Some((2, 20)));
    assert_eq!(lru.len(), 3);
    assert_eq!(lru.hits(), 1);
    assert_eq!(lru.evictions(), 1);

    // PartTemplateCache reuse + bounded eviction + custom size framing.
    let mut pt_cache = PartTemplateCache::new(2);
    let slot_a = synth_weapon_slot("Jakobs", WeaponFamily::Pistol, "Common", [0.8, 0.8, 0.8]);
    let mut slot_b = slot_a.clone();
    slot_b.skin_material_path = Some("Synth.OtherSkin".to_string());
    let key_a = PartTemplateKey::for_weapon(&slot_a);
    let key_b = PartTemplateKey::for_weapon(&slot_b);
    assert_eq!(key_a, key_b, "PartTemplateKey must ignore skin material");

    let assembled = synth_assembled_mesh([-4.0, -20.0, -6.0], [4.0, 20.0, 8.0]);
    let tpl_a = AssembledPartTemplate::from_assembled_parts(
        key_a.clone(),
        assembled.clone(),
        vec![Mat4::IDENTITY],
    )
    .expect("part template");
    pt_cache.insert(key_a.clone(), tpl_a);
    let hit = pt_cache.get(&key_b).expect("reused template across skins");
    assert_eq!(pt_cache.hits(), 1);
    let (custom_f, _) = hit.framing_for_size(128, 56).expect("custom framing");
    assert!(custom_f.view_proj.is_finite());

    let k2 = PartTemplateKey::for_gear(GearSlotKind::Shield, &GearVisualSpec::starter_anshin_shield());
    let k3 = PartTemplateKey::for_gear(GearSlotKind::Relic, &GearVisualSpec::starter_proficiency_relic());
    for k in [k2, k3] {
        let tpl = AssembledPartTemplate::from_assembled_parts(
            k.clone(),
            assembled.clone(),
            vec![Mat4::IDENTITY],
        )
        .expect("gear template");
        pt_cache.insert(k, tpl);
    }
    assert_eq!(pt_cache.len(), 2);
    assert_eq!(pt_cache.evictions(), 1);

    // Budgeted rendering caps work per frame and completes deterministically.
    let mut budget_cache: ThumbLruCache<u32, u32> = ThumbLruCache::new(8);
    let mut budget = ThumbnailRenderBudget::new(2);
    let requests: Vec<ThumbnailBatchRequest<u32>> = [10u32, 11, 12, 13, 14]
        .into_iter()
        .enumerate()
        .map(|(i, k)| ThumbnailBatchRequest::visible(k, i))
        .collect();
    let r1 = render_batch_budgeted(&mut budget_cache, &mut budget, &requests, |k| {
        Ok::<_, String>(k * 10)
    });
    assert_eq!(r1.rendered_this_frame, 2);
    assert_eq!(r1.deferred_remaining, 3);
    assert!(!r1.is_complete());
    budget.reset_frame();
    let r2 = render_batch_budgeted(&mut budget_cache, &mut budget, &requests, |k| {
        Ok::<_, String>(k * 10)
    });
    assert_eq!(r2.rendered_this_frame, 2);
    assert_eq!(r2.cache_hits, 2);
    assert_eq!(r2.deferred_remaining, 1);
    budget.reset_frame();
    let r3 = render_batch_budgeted(&mut budget_cache, &mut budget, &requests, |k| {
        Ok::<_, String>(k * 10)
    });
    assert_eq!(r3.rendered_this_frame, 1);
    assert_eq!(r3.cache_hits, 4);
    assert!(r3.is_complete());
    assert_eq!(budget_cache.len(), 5);

    // Cross-ID signature reuse check.
    let sig_a = ItemVisualSignature::for_weapon(&slot_a);
    let sig_b = ItemVisualSignature::for_weapon(&slot_b);
    assert_ne!(sig_a, sig_b, "ItemVisualSignature must distinguish skins");

    // PrewarmedStaticPickupCatalog accepts valid synthetic assembled pickup.
    let mut prewarm = PrewarmedStaticPickupCatalog::new();
    assert!(prewarm.insert_assembled(
        GearVisualSpec::health_vial(),
        assembled,
        vec![SkinnedMaterialSpec::default()],
    ));
    assert_eq!(prewarm.len(), 1);
}

fn discover_bl2_cooked_dir() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    for key in ["BL2_ROOT", "OW_BL2_ROOT", "BL2_GAME_DIR", "OPENWILLOW_BL2"] {
        if let Some(val) = std::env::var_os(key) {
            if !val.is_empty() {
                candidates.push(PathBuf::from(val));
            }
        }
    }
    candidates.push(PathBuf::from(
        r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2",
    ));
    candidates.push(PathBuf::from(
        "/mnt/games/SteamLibrary/steamapps/common/Borderlands 2",
    ));
    for root in candidates {
        if let Ok(cooked) = ow_core::install::cooked_or_join(&root) {
            if cooked.join(STARTUP_PACKAGE).is_file() {
                return Some(cooked);
            }
        }
    }
    None
}

fn startup_has_export(pkg: &Package, path: &str) -> bool {
    let target = path.rsplit_once(':').map_or(path, |(_, tail)| tail);
    let leaf = target.rsplit('.').next().unwrap_or(target);
    for idx in 1..=pkg.exports.len() {
        let Ok(exp) = i32::try_from(idx) else { break };
        let Ok(exp_path) = pkg.path_of(exp) else { continue };
        if exp_path.eq_ignore_ascii_case(target) {
            return true;
        }
        let exp_leaf = exp_path.rsplit('.').next().unwrap_or(&exp_path);
        if exp_leaf.eq_ignore_ascii_case(leaf) {
            return true;
        }
    }
    false
}

#[test]
#[ignore = "requires local BL2 install"]
fn wave38_real_install_loot_mesh_and_gear_visual_lookup_audit() {
    let Some(cooked) = discover_bl2_cooked_dir() else {
        println!("wave38_audit: skipped (BL2 install not found)");
        return;
    };
    let startup_path = cooked.join(STARTUP_PACKAGE);
    let startup = Package::load(&startup_path).expect("load Startup.upk");
    let catalog = load_static_pickup_catalog_from_packages(&[&startup], Some(&cooked));
    let expected_specs = static_pickup_catalog_specs();
    let static_hits = expected_specs.iter().filter(|s| catalog.contains(s)).count();

    let gear_assets = [
        ("ShieldDef", SHIELD_GESTALT_DEF),
        ("GrenadeDef", GRENADE_GESTALT_DEF),
        ("SirenClassMod", SIREN_CLASSMOD_MESH),
        ("ArtifactDef", ARTIFACT_GESTALT_DEF),
    ];
    let gear_hits = gear_assets
        .iter()
        .filter(|(_, p)| startup_has_export(&startup, p))
        .count();
    let cash_hit = startup_has_export(&startup, CASH_PICKUP_MESH)
        || startup_has_export(&startup, CASH_PICKUP_FALLBACK_MESH);

    let mut maps_checked = 0usize;
    let mut total_templates = 0usize;
    let mut total_socket_entries = 0usize;
    for map_stem in ["Glacial_P", "SouthernShelf_P", "Ice_P", "Sanctuary_P"] {
        let upk = cooked.join(format!("{map_stem}.upk"));
        if !upk.is_file() {
            continue;
        }
        maps_checked += 1;
        let paths = vec![upk.clone()];
        let templates = load_loot_container_templates(&cooked, &paths);
        let sockets = load_container_socket_poses_for_cooked_dir(&cooked, &[upk]);
        total_templates += templates.len();
        total_socket_entries += sockets.len();
        println!(
            "wave38_audit: map={map_stem} templates={} socket_hints={}",
            templates.len(),
            sockets.len()
        );
    }
    println!(
        "wave38_audit: static_pickups={static_hits}/{} gear_assets={gear_hits}/{} cash_mesh={cash_hit} maps_checked={maps_checked} total_templates={total_templates} total_socket_hints={total_socket_entries}",
        expected_specs.len(),
        gear_assets.len()
    );
    assert!(static_hits >= 9, "expected at least 9/11 static pickups in Startup.upk");
    assert_eq!(gear_hits, gear_assets.len(), "expected all 4 gear visual root exports in Startup.upk");
    assert!(cash_hit, "expected CashPickup or Money_02 fallback in Startup.upk");
    assert!(maps_checked >= 1, "expected at least one vertical-slice map package");
    assert!(total_templates > 0, "expected decoded loot container templates");
}
