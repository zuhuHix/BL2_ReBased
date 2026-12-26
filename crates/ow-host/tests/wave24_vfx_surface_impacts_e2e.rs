//! Wave 24 #2 synthetic E2E tests for surface-typed bullet impacts, per-element muzzle flashes,
//! and first-hour boss telegraph / counterplay VFX spawners in `ow_host::vfx`:
//! - `spawn_surface_bullet_impact` (`Snow`, `Ice`, `Metal`, `Rock`, `Flesh`, `Shield`, `Wood`)
//! - `spawn_elemental_muzzle_flash` (`Physical`, `Fire`, `Shock`, `Corrosive`, `Slag`, `Explosive`)
//! - `spawn_boss_mortar_telegraph_ring`, `spawn_flynt_fire_nova_ring`, `spawn_boulder_midair_shatter`
//!
//! Verifies all 7 surface kinds, all 6 elements, all 3 boss/counterplay spawners, strict global
//! particle cap obedience under spam, zero-normal/zero-dir and NaN/Inf guards, finite packed vertex
//! buffers, clean expiration, and `Send + Sync` bounds.
//!
//! AI-assisted (Antigravity / Gemini Helium). Synthetic fixtures only (`AGENTS.md` rule 9).

use ow_host::vfx::{
    ImpactSurfaceKind, MAX_ACID_CLOUDS, MAX_BURST_RINGS, MAX_COMBAT_ALPHA_PARTICLES,
    MAX_HEALING_ORBS, MAX_MUZZLE_FLASHES, MAX_SPARKS, MAX_STATUS_PARTICLES, MAX_TENDRILS,
    MAX_TRACERS, MAX_VFX_QUADS, VFX_VERTEX_BYTES, VfxElement, VfxState,
    build_combat_alpha_vfx_vertices, build_vfx_vertices,
};

fn assert_send_sync<T: Send + Sync>() {}

fn assert_all_vertex_floats_finite(bytes: &[u8]) {
    assert_eq!(bytes.len() % 4, 0, "packed vertex buffer must be 4-byte aligned");
    for (idx, chunk) in bytes.chunks_exact(4).enumerate() {
        let val = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        assert!(val.is_finite(), "vertex float #{idx} must be finite, got {val}");
    }
}

fn extract_vertex_rgbs(bytes: &[u8]) -> Vec<[f32; 3]> {
    assert_eq!(bytes.len() % VFX_VERTEX_BYTES, 0, "buffer must be a multiple of VFX_VERTEX_BYTES");
    bytes
        .chunks_exact(VFX_VERTEX_BYTES)
        .map(|v| {
            let r = f32::from_le_bytes([v[20], v[21], v[22], v[23]]);
            let g = f32::from_le_bytes([v[24], v[25], v[26], v[27]]);
            let b = f32::from_le_bytes([v[28], v[29], v[30], v[31]]);
            [r, g, b]
        })
        .collect()
}

fn mean_rgb(rgbs: &[[f32; 3]]) -> [f32; 3] {
    assert!(!rgbs.is_empty(), "expected at least one vertex RGB sample");
    let mut sum = [0.0f64; 3];
    for c in rgbs {
        sum[0] += f64::from(c[0]);
        sum[1] += f64::from(c[1]);
        sum[2] += f64::from(c[2]);
    }
    let n = rgbs.len() as f64;
    [(sum[0] / n) as f32, (sum[1] / n) as f32, (sum[2] / n) as f32]
}

fn assert_caps_respected(state: &VfxState) {
    let snap = state.budget_snapshot();
    assert!(snap.tracers <= MAX_TRACERS, "tracers exceeded cap: {}", snap.tracers);
    assert!(
        snap.muzzle_flashes <= MAX_MUZZLE_FLASHES,
        "muzzle_flashes exceeded cap: {}",
        snap.muzzle_flashes
    );
    assert!(snap.sparks <= MAX_SPARKS, "sparks exceeded cap: {}", snap.sparks);
    assert!(snap.burst_rings <= MAX_BURST_RINGS, "burst_rings exceeded cap: {}", snap.burst_rings);
    assert!(snap.tendrils <= MAX_TENDRILS, "tendrils exceeded cap: {}", snap.tendrils);
    assert!(snap.acid_clouds <= MAX_ACID_CLOUDS, "acid_clouds exceeded cap: {}", snap.acid_clouds);
    assert!(
        snap.healing_orbs <= MAX_HEALING_ORBS,
        "healing_orbs exceeded cap: {}",
        snap.healing_orbs
    );
    assert!(
        snap.status_particles <= MAX_STATUS_PARTICLES,
        "status_particles exceeded cap: {}",
        snap.status_particles
    );
    assert!(
        snap.combat_alpha_particles <= MAX_COMBAT_ALPHA_PARTICLES,
        "combat_alpha_particles exceeded cap: {}",
        snap.combat_alpha_particles
    );
    assert_eq!(snap.max_vfx_quads, MAX_VFX_QUADS);
}

#[test]
fn wave24_vfx_types_are_send_and_sync() {
    assert_send_sync::<VfxState>();
    assert_send_sync::<ImpactSurfaceKind>();
    assert_send_sync::<VfxElement>();
    assert_eq!(VfxElement::Physical, VfxElement::Kinetic);
    assert_ne!(ImpactSurfaceKind::Rock, ImpactSurfaceKind::Stone);
}

#[test]
fn wave24_all_seven_surface_bullet_impacts_emit_distinct_bounded_bursts() {
    let surfaces = [
        ImpactSurfaceKind::Snow,
        ImpactSurfaceKind::Ice,
        ImpactSurfaceKind::Metal,
        ImpactSurfaceKind::Rock,
        ImpactSurfaceKind::Flesh,
        ImpactSurfaceKind::Shield,
        ImpactSurfaceKind::Wood,
    ];

    let mut spark_means: Vec<(ImpactSurfaceKind, [f32; 3])> = Vec::new();
    let mut alpha_means: Vec<(ImpactSurfaceKind, [f32; 3])> = Vec::new();

    for surface in surfaces {
        let mut state = VfxState::with_preallocated_budgets();

        // Reject NaN/Inf position or normal.
        assert!(!state.spawn_surface_bullet_impact([f32::NAN, 0.0, 0.0], [0.0, 0.0, 1.0], surface));
        assert!(
            !state.spawn_surface_bullet_impact([0.0, f32::INFINITY, 0.0], [0.0, 0.0, 1.0], surface)
        );
        assert!(
            !state.spawn_surface_bullet_impact([0.0, 0.0, 0.0], [0.0, f32::NEG_INFINITY, 0.0], surface)
        );
        assert!(state.is_empty(), "rejected calls must not mutate state for {surface:?}");

        // Zero-length normal must fall back safely to +Z.
        assert!(state.spawn_surface_bullet_impact([100.0, 40.0, 60.0], [0.0, 0.0, 0.0], surface));
        let snap = state.budget_snapshot();
        assert_caps_respected(&state);

        if surface == ImpactSurfaceKind::Shield {
            assert!(snap.burst_rings >= 1, "shield impact must emit hexagonal ripple ring");
            assert!(snap.tendrils >= 2, "shield impact must emit crackling shock arcs");
            assert!(snap.sparks >= 8, "shield impact must emit electric sparks");
        } else {
            assert!(
                snap.combat_alpha_particles >= 2,
                "{surface:?} impact must emit alpha debris/mist/spray particles"
            );
            assert!(snap.sparks >= 3, "{surface:?} impact must emit bounded spark/glint accents");
        }

        let (bytes, quads) =
            build_vfx_vertices([0.0, -280.0, 140.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], &state)
                .expect("build_vfx_vertices");
        assert!(quads > 0 && quads <= MAX_VFX_QUADS);
        assert_all_vertex_floats_finite(&bytes);
        spark_means.push((surface, mean_rgb(&extract_vertex_rgbs(&bytes))));

        if snap.combat_alpha_particles > 0 {
            let (alpha_bytes, alpha_quads) = build_combat_alpha_vfx_vertices(
                [0.0, -280.0, 140.0],
                [1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0],
                &state,
            )
            .expect("build_combat_alpha_vfx_vertices");
            assert!(alpha_quads > 0 && alpha_quads <= MAX_VFX_QUADS);
            assert_all_vertex_floats_finite(&alpha_bytes);
            alpha_means.push((surface, mean_rgb(&extract_vertex_rgbs(&alpha_bytes))));
        }

        // Clean expiration.
        state.step(2.0);
        assert!(state.is_empty(), "{surface:?} bullet impact must expire cleanly");
    }

    let find_spark = |k: ImpactSurfaceKind| {
        spark_means.iter().find(|(s, _)| *s == k).expect("spark profile").1
    };
    let find_alpha = |k: ImpactSurfaceKind| {
        alpha_means.iter().find(|(s, _)| *s == k).expect("alpha profile").1
    };

    let snow_alpha = find_alpha(ImpactSurfaceKind::Snow);
    let ice_spark = find_spark(ImpactSurfaceKind::Ice);
    let metal_spark = find_spark(ImpactSurfaceKind::Metal);
    let rock_alpha = find_alpha(ImpactSurfaceKind::Rock);
    let flesh_alpha = find_alpha(ImpactSurfaceKind::Flesh);
    let shield_spark = find_spark(ImpactSurfaceKind::Shield);
    let wood_alpha = find_alpha(ImpactSurfaceKind::Wood);

    assert!(snow_alpha[2] >= snow_alpha[0], "snow spray must be cool white-cyan: {snow_alpha:?}");
    assert!(
        ice_spark[2] > ice_spark[1] && ice_spark[1] > ice_spark[0],
        "ice glints must be cyan-blue dominant: {ice_spark:?}"
    );
    assert!(
        metal_spark[0] > metal_spark[1] && metal_spark[1] > metal_spark[2] && metal_spark[0] > 3.0,
        "metal sparks must be bright orange-amber: {metal_spark:?}"
    );
    assert!(
        flesh_alpha[0] > flesh_alpha[1] * 8.0 && flesh_alpha[0] > flesh_alpha[2] * 8.0,
        "flesh spray must be crimson-dominant: {flesh_alpha:?}"
    );
    assert!(
        shield_spark[2] > shield_spark[1] && shield_spark[1] > shield_spark[0] * 2.0,
        "shield ripple must be electric cyan: {shield_spark:?}"
    );
    assert!(
        wood_alpha[0] > wood_alpha[1] && wood_alpha[1] > wood_alpha[2],
        "wood sawdust/splinters must be warm ochre-brown: {wood_alpha:?}"
    );
    assert!(
        (rock_alpha[0] - rock_alpha[2]).abs() < 0.25,
        "rock debris puffs must be neutral granite-grey: {rock_alpha:?}"
    );
    assert!(
        metal_spark[0] > find_spark(ImpactSurfaceKind::Rock)[0] + 1.5,
        "metal sparks must be much brighter than rock grit"
    );
}

#[test]
fn wave24_all_six_elemental_muzzle_flashes_are_distinct_and_guarded() {
    let elements = [
        VfxElement::Physical,
        VfxElement::Fire,
        VfxElement::Shock,
        VfxElement::Corrosive,
        VfxElement::Slag,
        VfxElement::Explosive,
    ];

    let mut means: Vec<(VfxElement, [f32; 3])> = Vec::new();

    for elem in elements {
        let mut state = VfxState::with_preallocated_budgets();

        // Reject NaN/Inf pos or dir.
        assert!(!state.spawn_elemental_muzzle_flash([f32::NAN, 0.0, 0.0], [1.0, 0.0, 0.0], elem));
        assert!(!state.spawn_elemental_muzzle_flash([0.0, 0.0, 0.0], [f32::INFINITY, 0.0, 0.0], elem));
        assert!(
            !state.spawn_elemental_muzzle_flash([0.0, 0.0, f32::NEG_INFINITY], [0.0, 1.0, 0.0], elem)
        );
        assert!(state.is_empty());

        // Zero-length dir must fall back safely to +X.
        assert!(state.spawn_elemental_muzzle_flash([40.0, 10.0, 80.0], [0.0, 0.0, 0.0], elem));
        let snap = state.budget_snapshot();
        assert_eq!(snap.muzzle_flashes, 1, "{elem:?} must emit primary muzzle flash");
        assert_eq!(snap.tracers, 1, "{elem:?} must emit short forward muzzle tracer");
        assert!(snap.sparks >= 4, "{elem:?} must emit directional discharge sparks");
        if elem == VfxElement::Shock {
            assert!(snap.tendrils >= 3, "shock muzzle flash must emit crackling arcs");
        }
        if elem == VfxElement::Corrosive || elem == VfxElement::Explosive || elem == VfxElement::Physical {
            assert!(snap.combat_alpha_particles >= 2, "{elem:?} must emit alpha droplets/smoke");
        }

        let (bytes, quads) =
            build_vfx_vertices([-120.0, -240.0, 120.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], &state)
                .expect("build_vfx_vertices");
        assert!(quads > 0 && quads <= MAX_VFX_QUADS);
        assert_all_vertex_floats_finite(&bytes);
        means.push((elem, mean_rgb(&extract_vertex_rgbs(&bytes))));

        // Ensure normalized non-unit directions also work cleanly.
        assert!(state.spawn_elemental_muzzle_flash([40.0, 10.0, 80.0], [0.0, 50.0, 0.0], elem));
        assert_caps_respected(&state);

        state.step(1.5);
        assert!(state.is_empty(), "{elem:?} muzzle flash must expire cleanly");
    }

    let find = |e: VfxElement| means.iter().find(|(k, _)| *k == e).expect("elem profile").1;
    let physical = find(VfxElement::Physical);
    let fire = find(VfxElement::Fire);
    let shock = find(VfxElement::Shock);
    let corrosive = find(VfxElement::Corrosive);
    let slag = find(VfxElement::Slag);
    let explosive = find(VfxElement::Explosive);

    assert!(physical[0] > physical[1] && physical[1] > physical[2], "Physical must be warm amber: {physical:?}");
    assert!(fire[0] > fire[1] * 1.8 && fire[1] > fire[2], "Fire must be blazing orange-red: {fire:?}");
    assert!(shock[2] > shock[1] && shock[1] > shock[0], "Shock must be cyan-blue: {shock:?}");
    assert!(
        corrosive[1] > corrosive[0] && corrosive[1] > corrosive[2] * 2.0,
        "Corrosive must be lime-green: {corrosive:?}"
    );
    assert!(
        slag[2] > slag[1] * 2.0 && slag[0] > slag[1] * 1.5,
        "Slag must be violet-magenta: {slag:?}"
    );
    assert!(
        explosive[0] > explosive[1] && explosive[1] > explosive[2] * 2.0,
        "Explosive must be golden-amber: {explosive:?}"
    );
}

#[test]
fn wave24_boss_telegraph_flynt_nova_and_boulder_shatter_spawners() {
    // 1. Boom & Bewm mortar telegraph ring.
    let mut mortar = VfxState::with_preallocated_budgets();
    assert!(!mortar.spawn_boss_mortar_telegraph_ring([f32::NAN, 0.0, 0.0], 200.0, 0.5));
    assert!(!mortar.spawn_boss_mortar_telegraph_ring([0.0, 0.0, 0.0], 0.0, 0.5));
    assert!(!mortar.spawn_boss_mortar_telegraph_ring([0.0, 0.0, 0.0], -50.0, 0.5));
    assert!(!mortar.spawn_boss_mortar_telegraph_ring([0.0, 0.0, 0.0], 200.0, f32::NAN));
    assert!(!mortar.spawn_boss_mortar_telegraph_ring([0.0, 0.0, 0.0], 200.0, f32::INFINITY));
    assert!(mortar.is_empty());

    assert!(mortar.spawn_boss_mortar_telegraph_ring([0.0, 0.0, 20.0], 220.0, 0.1));
    let low_snap = mortar.budget_snapshot();
    assert_eq!(low_snap.burst_rings, 2, "telegraph needs outer warning + inward reticle rings");
    assert!(low_snap.sparks >= 5);
    let (low_bytes, _) =
        build_vfx_vertices([0.0, -400.0, 260.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], &mortar)
            .expect("mortar low vertices");
    assert_all_vertex_floats_finite(&low_bytes);
    let low_mean = mean_rgb(&extract_vertex_rgbs(&low_bytes));
    mortar.clear();

    assert!(mortar.spawn_boss_mortar_telegraph_ring([0.0, 0.0, 20.0], 220.0, 1.5));
    let high_snap = mortar.budget_snapshot();
    assert_eq!(high_snap.burst_rings, 2);
    assert!(high_snap.sparks >= 9, "urgent telegraph should emit denser perimeter sparks");
    let (high_bytes, _) =
        build_vfx_vertices([0.0, -400.0, 260.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], &mortar)
            .expect("mortar high vertices");
    assert_all_vertex_floats_finite(&high_bytes);
    let high_mean = mean_rgb(&extract_vertex_rgbs(&high_bytes));
    assert!(
        high_mean[0] / high_mean[1] > low_mean[0] / low_mean[1],
        "urgent mortar telegraph ({high_mean:?}) must shift redder than early warning ({low_mean:?})"
    );
    mortar.step(2.0);
    assert!(mortar.is_empty(), "mortar telegraph ring must expire cleanly");

    // 2. Captain Flynt sweeping fire nova ring.
    let mut flynt = VfxState::with_preallocated_budgets();
    assert!(!flynt.spawn_flynt_fire_nova_ring([f32::NAN, 0.0, 0.0], 260.0, 1.0));
    assert!(!flynt.spawn_flynt_fire_nova_ring([0.0, 0.0, 0.0], 0.0, 1.0));
    assert!(!flynt.spawn_flynt_fire_nova_ring([0.0, 0.0, 0.0], 260.0, 0.0));
    assert!(!flynt.spawn_flynt_fire_nova_ring([0.0, 0.0, 0.0], 260.0, -1.0));
    assert!(!flynt.spawn_flynt_fire_nova_ring([0.0, 0.0, 0.0], 260.0, f32::INFINITY));
    assert!(flynt.is_empty());

    assert!(flynt.spawn_flynt_fire_nova_ring([0.0, 0.0, 30.0], 300.0, 1.25));
    let f_snap = flynt.budget_snapshot();
    assert_eq!(f_snap.muzzle_flashes, 1);
    assert_eq!(f_snap.burst_rings, 2);
    assert!(f_snap.sparks >= 20);
    assert!(f_snap.combat_alpha_particles >= 6);
    let (f_bytes, f_quads) =
        build_vfx_vertices([0.0, -450.0, 260.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], &flynt)
            .expect("flynt nova vertices");
    assert!(f_quads > 0 && f_quads <= MAX_VFX_QUADS);
    assert_all_vertex_floats_finite(&f_bytes);
    let f_mean = mean_rgb(&extract_vertex_rgbs(&f_bytes));
    assert!(
        f_mean[0] > f_mean[1] && f_mean[1] > f_mean[2],
        "Flynt fire nova must be blazing orange (R > G > B): {f_mean:?}"
    );
    flynt.step(2.0);
    assert!(flynt.is_empty(), "Flynt fire nova must expire cleanly");

    // 3. Bullymong boulder midair shatter counterplay burst.
    let mut boulder = VfxState::with_preallocated_budgets();
    assert!(!boulder.spawn_boulder_midair_shatter([f32::NAN, 0.0, 0.0], [1.0, 0.0, 0.0], 1.0));
    assert!(!boulder.spawn_boulder_midair_shatter([0.0, 0.0, 100.0], [0.0, f32::INFINITY, 0.0], 1.0));
    assert!(!boulder.spawn_boulder_midair_shatter([0.0, 0.0, 100.0], [1.0, 0.0, 0.0], 0.0));
    assert!(!boulder.spawn_boulder_midair_shatter([0.0, 0.0, 100.0], [1.0, 0.0, 0.0], -0.5));
    assert!(!boulder.spawn_boulder_midair_shatter([0.0, 0.0, 100.0], [1.0, 0.0, 0.0], f32::NAN));
    assert!(boulder.is_empty());

    // Zero incoming direction must safely fall back to +X.
    assert!(boulder.spawn_boulder_midair_shatter([0.0, 0.0, 160.0], [0.0, 0.0, 0.0], 1.4));
    let b_snap = boulder.budget_snapshot();
    assert_eq!(b_snap.muzzle_flashes, 1);
    assert_eq!(b_snap.burst_rings, 1);
    assert!(b_snap.combat_alpha_particles >= 17, "boulder shatter must emit chunks + dust");
    assert!(b_snap.sparks >= 8);
    let (b_bytes, b_quads) =
        build_vfx_vertices([0.0, -360.0, 220.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], &boulder)
            .expect("boulder shatter vertices");
    let (b_alpha, b_alpha_quads) = build_combat_alpha_vfx_vertices(
        [0.0, -360.0, 220.0],
        [1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        &boulder,
    )
    .expect("boulder shatter alpha vertices");
    assert!(b_quads > 0 && b_alpha_quads > 0);
    assert_all_vertex_floats_finite(&b_bytes);
    assert_all_vertex_floats_finite(&b_alpha);
    boulder.step(2.0);
    assert!(boulder.is_empty(), "boulder midair shatter must expire cleanly");
}

#[test]
fn wave24_spam_storm_strictly_obeys_global_particle_caps() {
    let mut state = VfxState::with_preallocated_budgets();
    let surfaces = [
        ImpactSurfaceKind::Snow,
        ImpactSurfaceKind::Ice,
        ImpactSurfaceKind::Metal,
        ImpactSurfaceKind::Rock,
        ImpactSurfaceKind::Flesh,
        ImpactSurfaceKind::Shield,
        ImpactSurfaceKind::Wood,
    ];
    let elems = [
        VfxElement::Physical,
        VfxElement::Fire,
        VfxElement::Shock,
        VfxElement::Corrosive,
        VfxElement::Slag,
        VfxElement::Explosive,
    ];

    for i in 0..180usize {
        let x = (i as f32) * 10.0;
        let surf = surfaces[i % surfaces.len()];
        let elem = elems[i % elems.len()];
        assert!(state.spawn_surface_bullet_impact([x, 0.0, 60.0], [0.0, 0.0, 1.0], surf));
        assert!(state.spawn_elemental_muzzle_flash([x, 20.0, 80.0], [1.0, 0.2, 0.0], elem));
        assert!(state.spawn_boss_mortar_telegraph_ring([x, 40.0, 10.0], 240.0, (i as f32) / 180.0));
        assert!(state.spawn_flynt_fire_nova_ring([x, 60.0, 20.0], 280.0, 1.2));
        assert!(state.spawn_boulder_midair_shatter([x, 80.0, 160.0], [-1.0, 0.0, -0.3], 1.1));
        assert_caps_respected(&state);
    }

    let (bytes, quads) =
        build_vfx_vertices([900.0, -500.0, 320.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], &state)
            .expect("storm build_vfx_vertices");
    let (alpha_bytes, alpha_quads) = build_combat_alpha_vfx_vertices(
        [900.0, -500.0, 320.0],
        [1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        &state,
    )
    .expect("storm build_combat_alpha_vfx_vertices");
    assert!(quads <= MAX_VFX_QUADS, "quads {quads} exceeded MAX_VFX_QUADS {MAX_VFX_QUADS}");
    assert!(
        alpha_quads <= MAX_VFX_QUADS,
        "alpha quads {alpha_quads} exceeded MAX_VFX_QUADS {MAX_VFX_QUADS}"
    );
    assert_all_vertex_floats_finite(&bytes);
    assert_all_vertex_floats_finite(&alpha_bytes);
}
