//! Wave 20 #2 synthetic E2E tests for Maya Phaselock Capstone VFX & Elemental Barrel / Pile /
//! Suicide-Psycho VFX spawners in `ow_host::vfx`:
//! - `spawn_phaselock_orb_fx`, `spawn_converge_singularity_fx`, `spawn_helios_fireball_fx`,
//!   `spawn_ruin_tri_element_fx`, `spawn_sweet_release_orb_fx`, `spawn_cloud_kill_acid_fx`
//! - `spawn_barrel_leak_jet_fx`, `spawn_barrel_detonation_fx`, `spawn_pile_smash_debris_fx`,
//!   `spawn_suicide_psycho_fuse_fx`
//!
//! Verifies all 10 spawners, strict pool-cap obedience under spam, NaN/Inf/non-positive scale &
//! radius guards, finite vertex emission, clean expiration, and distinct per-element color profiles.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Synthetic fixtures only (`AGENTS.md` rule 9).

use ow_host::vfx::{
    MAX_ACID_CLOUDS, MAX_BURST_RINGS, MAX_COMBAT_ALPHA_PARTICLES, MAX_HEALING_ORBS,
    MAX_MUZZLE_FLASHES, MAX_SPARKS, MAX_STATUS_PARTICLES, MAX_TENDRILS, MAX_TRACERS, MAX_VFX_QUADS,
    VFX_VERTEX_BYTES, VfxElement, VfxState, build_combat_alpha_vfx_vertices, build_vfx_vertices,
};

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
fn wave20_phaselock_orb_and_converge_singularity_guards_and_vertices() {
    let mut state = VfxState::with_preallocated_budgets();

    // Non-finite / non-positive guards on spawn_phaselock_orb_fx.
    assert!(!state.spawn_phaselock_orb_fx([f32::NAN, 0.0, 0.0], 1.0));
    assert!(!state.spawn_phaselock_orb_fx([0.0, f32::INFINITY, 0.0], 1.0));
    assert!(!state.spawn_phaselock_orb_fx([0.0, 0.0, 100.0], 0.0));
    assert!(!state.spawn_phaselock_orb_fx([0.0, 0.0, 100.0], -1.5));
    assert!(!state.spawn_phaselock_orb_fx([0.0, 0.0, 100.0], f32::NAN));
    assert!(!state.spawn_phaselock_orb_fx([0.0, 0.0, 100.0], f32::INFINITY));
    assert!(state.is_empty());

    assert!(state.spawn_phaselock_orb_fx([100.0, 200.0, 140.0], 1.25));
    let snap = state.budget_snapshot();
    assert!(snap.burst_rings >= 2, "phaselock orb must emit cyan/magenta rings");
    assert!(snap.tendrils >= 4, "phaselock orb must emit orbiting Siren tendrils");
    assert!(snap.sparks >= 11, "phaselock orb must emit core flare + rising rune sparks");
    assert_caps_respected(&state);

    let (bytes, quads) =
        build_vfx_vertices([0.0, -300.0, 180.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], &state)
            .expect("build_vfx_vertices");
    assert!(quads > 0 && quads <= MAX_VFX_QUADS);
    assert_all_vertex_floats_finite(&bytes);

    state.step(2.0);
    assert!(state.is_empty(), "phaselock orb VFX must expire cleanly");

    // Non-finite / non-positive guards on spawn_converge_singularity_fx.
    assert!(!state.spawn_converge_singularity_fx([f32::NEG_INFINITY, 0.0, 0.0], 220.0));
    assert!(!state.spawn_converge_singularity_fx([0.0, 0.0, 80.0], 0.0));
    assert!(!state.spawn_converge_singularity_fx([0.0, 0.0, 80.0], -60.0));
    assert!(!state.spawn_converge_singularity_fx([0.0, 0.0, 80.0], f32::NAN));
    assert!(!state.spawn_converge_singularity_fx([0.0, 0.0, 80.0], f32::INFINITY));
    assert!(state.is_empty());

    assert!(state.spawn_converge_singularity_fx([0.0, 0.0, 120.0], 300.0));
    let snap_conv = state.budget_snapshot();
    assert!(snap_conv.burst_rings >= 2, "converge must emit imploding singularity rings");
    assert!(snap_conv.tendrils >= 6, "converge must emit inward pull streaks");
    assert!(snap_conv.sparks >= 8, "converge must emit inward sparks + core flare");

    let (conv_bytes, conv_quads) =
        build_vfx_vertices([0.0, -320.0, 160.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], &state)
            .expect("build_vfx_vertices");
    assert!(conv_quads > 0 && conv_quads <= MAX_VFX_QUADS);
    assert_all_vertex_floats_finite(&conv_bytes);

    state.step(2.0);
    assert!(state.is_empty(), "converge singularity VFX must expire cleanly");
}

#[test]
fn wave20_helios_and_ruin_tri_element_emit_distinct_signatures() {
    let mut helios = VfxState::with_preallocated_budgets();
    assert!(!helios.spawn_helios_fireball_fx([f32::NAN, 0.0, 0.0], 1.0));
    assert!(!helios.spawn_helios_fireball_fx([0.0, 0.0, 0.0], 0.0));
    assert!(!helios.spawn_helios_fireball_fx([0.0, 0.0, 0.0], -0.5));
    assert!(!helios.spawn_helios_fireball_fx([0.0, 0.0, 0.0], f32::INFINITY));
    assert!(helios.is_empty());

    assert!(helios.spawn_helios_fireball_fx([0.0, 0.0, 90.0], 1.4));
    let h_snap = helios.budget_snapshot();
    assert!(h_snap.muzzle_flashes >= 1);
    assert!(h_snap.burst_rings >= 2);
    assert!(h_snap.sparks >= 20);
    assert!(h_snap.combat_alpha_particles >= 8);

    let (h_bytes, h_quads) =
        build_vfx_vertices([0.0, -300.0, 150.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], &helios)
            .expect("helios vertices");
    let (h_alpha, h_alpha_quads) = build_combat_alpha_vfx_vertices(
        [0.0, -300.0, 150.0],
        [1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        &helios,
    )
    .expect("helios alpha vertices");
    assert!(h_quads > 0 && h_alpha_quads > 0);
    assert_all_vertex_floats_finite(&h_bytes);
    assert_all_vertex_floats_finite(&h_alpha);

    let h_mean = mean_rgb(&extract_vertex_rgbs(&h_bytes));
    assert!(
        h_mean[0] > h_mean[1] && h_mean[1] > h_mean[2],
        "helios fireball must be fiery orange (R > G > B), got {h_mean:?}"
    );
    helios.step(3.0);
    assert!(helios.is_empty(), "helios fireball VFX must expire cleanly");

    // Ruin simultaneous Slag violet + Shock cyan + Corrosive acid green tri-elemental burst.
    let mut ruin = VfxState::with_preallocated_budgets();
    assert!(!ruin.spawn_ruin_tri_element_fx([0.0, f32::NAN, 0.0], 1.0));
    assert!(!ruin.spawn_ruin_tri_element_fx([0.0, 0.0, 0.0], 0.0));
    assert!(!ruin.spawn_ruin_tri_element_fx([0.0, 0.0, 0.0], -2.0));
    assert!(!ruin.spawn_ruin_tri_element_fx([0.0, 0.0, 0.0], f32::INFINITY));
    assert!(ruin.is_empty());

    assert!(ruin.spawn_ruin_tri_element_fx([0.0, 0.0, 110.0], 1.5));
    let r_snap = ruin.budget_snapshot();
    assert_eq!(r_snap.burst_rings, 3, "ruin tri-element must emit 3 elemental rings");
    assert_eq!(r_snap.tendrils, 6, "ruin tri-element must emit 6 elemental arcs");
    assert_eq!(r_snap.sparks, 12, "ruin tri-element must emit 12 elemental shards/sparks");

    let (r_bytes, r_quads) =
        build_vfx_vertices([0.0, -320.0, 160.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], &ruin)
            .expect("ruin vertices");
    assert!(r_quads > 0 && r_quads <= MAX_VFX_QUADS);
    assert_all_vertex_floats_finite(&r_bytes);

    let rgbs = extract_vertex_rgbs(&r_bytes);
    let has_slag = rgbs.iter().any(|c| c[0] > 1.2 && c[2] > 2.0 && c[1] < 0.8);
    let has_shock = rgbs.iter().any(|c| c[2] > 2.0 && c[1] > 1.2 && c[0] < 0.8);
    let has_corrosive = rgbs.iter().any(|c| c[1] > 2.0 && c[0] < 1.3 && c[2] < 0.6);
    assert!(has_slag, "ruin tri-element must contain Slag violet vertices");
    assert!(has_shock, "ruin tri-element must contain Shock cyan vertices");
    assert!(has_corrosive, "ruin tri-element must contain Corrosive green vertices");

    ruin.step(2.0);
    assert!(ruin.is_empty(), "ruin tri-element VFX must expire cleanly");
}

#[test]
fn wave20_sweet_release_and_cloud_kill_guards_and_profiles() {
    let mut sr = VfxState::with_preallocated_budgets();
    assert!(!sr.spawn_sweet_release_orb_fx([f32::NAN, 0.0, 0.0], None));
    assert!(!sr.spawn_sweet_release_orb_fx([0.0, 0.0, 40.0], Some([0.0, f32::INFINITY, 0.0])));
    assert!(sr.is_empty());

    assert!(sr.spawn_sweet_release_orb_fx([0.0, 0.0, 60.0], None));
    assert!(sr.spawn_sweet_release_orb_fx([40.0, 20.0, 60.0], Some([180.0, -40.0, 90.0])));
    let sr_snap = sr.budget_snapshot();
    assert!(sr_snap.healing_orbs >= 6, "sweet release must spawn homing healing orbs");
    assert!(sr_snap.sparks >= 16, "sweet release must spawn emerald-cyan healing motes");
    assert!(sr_snap.burst_rings >= 2);
    assert_caps_respected(&sr);

    let (sr_bytes, sr_quads) =
        build_vfx_vertices([0.0, -300.0, 150.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], &sr)
            .expect("sweet release vertices");
    assert!(sr_quads > 0 && sr_quads <= MAX_VFX_QUADS);
    assert_all_vertex_floats_finite(&sr_bytes);
    let sr_mean = mean_rgb(&extract_vertex_rgbs(&sr_bytes));
    assert!(
        sr_mean[1] > sr_mean[0] * 2.0 && sr_mean[2] > sr_mean[0] * 1.5,
        "sweet release must be glowing emerald-cyan (G & B >> R), got {sr_mean:?}"
    );
    sr.step(3.0);
    assert!(sr.is_empty(), "sweet release VFX must expire cleanly");

    // Cloud Kill bubbling lingering corrosive acid cloud.
    let mut ck = VfxState::with_preallocated_budgets();
    assert!(!ck.spawn_cloud_kill_acid_fx([f32::NAN, 0.0, 0.0], 140.0));
    assert!(!ck.spawn_cloud_kill_acid_fx([0.0, 0.0, 0.0], 0.0));
    assert!(!ck.spawn_cloud_kill_acid_fx([0.0, 0.0, 0.0], -30.0));
    assert!(!ck.spawn_cloud_kill_acid_fx([0.0, 0.0, 0.0], f32::INFINITY));
    assert!(ck.is_empty());

    assert!(ck.spawn_cloud_kill_acid_fx([0.0, 0.0, 32.0], 160.0));
    let ck_snap = ck.budget_snapshot();
    assert_eq!(ck_snap.acid_clouds, 1, "cloud kill must spawn lingering acid cloud");
    assert!(ck_snap.burst_rings >= 1);
    assert!(ck_snap.combat_alpha_particles >= 14, "cloud kill must emit acid drips + vapor mist");
    assert!(ck_snap.status_particles >= 1);

    let (ck_bytes, ck_quads) =
        build_vfx_vertices([0.0, -300.0, 150.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], &ck)
            .expect("cloud kill vertices");
    let (ck_alpha, ck_alpha_quads) = build_combat_alpha_vfx_vertices(
        [0.0, -300.0, 150.0],
        [1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        &ck,
    )
    .expect("cloud kill alpha vertices");
    assert!(ck_quads > 0 && ck_alpha_quads > 0);
    assert_all_vertex_floats_finite(&ck_bytes);
    assert_all_vertex_floats_finite(&ck_alpha);
    let ck_mean = mean_rgb(&extract_vertex_rgbs(&ck_bytes));
    assert!(
        ck_mean[1] > ck_mean[0] * 1.5 && ck_mean[1] > ck_mean[2] * 2.0,
        "cloud kill must be corrosive acid green (G >> R, B), got {ck_mean:?}"
    );
    ck.step(6.0);
    assert!(ck.is_empty(), "cloud kill acid VFX must expire cleanly after linger duration");
}

#[test]
fn wave20_barrel_leak_and_detonation_per_element_profiles_and_guards() {
    let elements = [
        VfxElement::Fire,
        VfxElement::Shock,
        VfxElement::Corrosive,
        VfxElement::Slag,
        VfxElement::Explosive,
        VfxElement::Kinetic,
    ];

    let mut leak_means: Vec<(VfxElement, [f32; 3])> = Vec::new();
    let mut det_means: Vec<(VfxElement, [f32; 3])> = Vec::new();

    for elem in elements {
        // Leak jet guards & zero-dir fallback.
        let mut leak = VfxState::with_preallocated_budgets();
        assert!(!leak.spawn_barrel_leak_jet_fx([f32::NAN, 0.0, 0.0], [1.0, 0.0, 0.0], elem));
        assert!(!leak.spawn_barrel_leak_jet_fx([0.0, 0.0, 0.0], [0.0, f32::INFINITY, 0.0], elem));
        assert!(leak.is_empty());

        assert!(leak.spawn_barrel_leak_jet_fx([0.0, 0.0, 48.0], [0.0, 0.0, 0.0], elem));
        assert!(leak.spawn_barrel_leak_jet_fx([10.0, 0.0, 48.0], [1.0, 0.2, 0.5], elem));
        let l_snap = leak.budget_snapshot();
        assert!(l_snap.tracers >= 2);
        assert!(l_snap.sparks >= 16);
        assert!(l_snap.combat_alpha_particles >= 12);
        if elem == VfxElement::Shock {
            assert!(l_snap.tendrils >= 4, "shock barrel leak must emit crackling arcs");
        }
        let (l_bytes, l_quads) =
            build_vfx_vertices([0.0, -300.0, 140.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], &leak)
                .expect("leak vertices");
        assert!(l_quads > 0 && l_quads <= MAX_VFX_QUADS);
        assert_all_vertex_floats_finite(&l_bytes);
        leak_means.push((elem, mean_rgb(&extract_vertex_rgbs(&l_bytes))));
        leak.step(2.0);
        assert!(leak.is_empty(), "barrel leak jet ({elem:?}) must expire cleanly");

        // Detonation guards & per-element accents.
        let mut det = VfxState::with_preallocated_budgets();
        assert!(!det.spawn_barrel_detonation_fx([f32::NAN, 0.0, 0.0], 220.0, elem));
        assert!(!det.spawn_barrel_detonation_fx([0.0, 0.0, 0.0], 0.0, elem));
        assert!(!det.spawn_barrel_detonation_fx([0.0, 0.0, 0.0], -120.0, elem));
        assert!(!det.spawn_barrel_detonation_fx([0.0, 0.0, 0.0], f32::INFINITY, elem));
        assert!(det.is_empty());

        assert!(det.spawn_barrel_detonation_fx([0.0, 0.0, 48.0], 260.0, elem));
        let d_snap = det.budget_snapshot();
        assert!(d_snap.muzzle_flashes >= 1);
        assert!(d_snap.burst_rings >= 2);
        assert!(d_snap.sparks >= 16);
        assert!(d_snap.combat_alpha_particles >= 10);
        if elem == VfxElement::Shock {
            assert!(d_snap.tendrils >= 6, "shock barrel detonation must emit shock arcs");
        }
        if elem == VfxElement::Corrosive {
            assert!(d_snap.acid_clouds >= 1, "corrosive barrel detonation must leave acid puddle");
        }
        let (d_bytes, d_quads) =
            build_vfx_vertices([0.0, -320.0, 160.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], &det)
                .expect("detonation vertices");
        assert!(d_quads > 0 && d_quads <= MAX_VFX_QUADS);
        assert_all_vertex_floats_finite(&d_bytes);
        det_means.push((elem, mean_rgb(&extract_vertex_rgbs(&d_bytes))));
        det.step(4.0);
        assert!(det.is_empty(), "barrel detonation ({elem:?}) must expire cleanly");
    }

    // Verify Fire / Shock / Corrosive / Slag have clearly distinct dominant channels.
    for profiles in [&leak_means, &det_means] {
        let find = |e: VfxElement| profiles.iter().find(|(k, _)| *k == e).expect("elem profile").1;
        let fire = find(VfxElement::Fire);
        let shock = find(VfxElement::Shock);
        let corrosive = find(VfxElement::Corrosive);
        let slag = find(VfxElement::Slag);

        assert!(fire[0] > fire[1] && fire[1] > fire[2], "Fire profile must be red-orange: {fire:?}");
        assert!(shock[2] > shock[1] && shock[1] > shock[0], "Shock profile must be cyan-blue: {shock:?}");
        assert!(
            corrosive[1] > corrosive[0] && corrosive[1] > corrosive[2],
            "Corrosive profile must be green-dominant: {corrosive:?}"
        );
        assert!(
            slag[2] > slag[1] && slag[0] > slag[1],
            "Slag profile must be violet (R & B > G): {slag:?}"
        );
    }
}

#[test]
fn wave20_pile_smash_debris_and_suicide_psycho_fuse_fx() {
    let mut pile_means: Vec<[f32; 3]> = Vec::new();
    for pile_kind in [0u8, 1u8, 2u8, 255u8] {
        let mut state = VfxState::with_preallocated_budgets();
        assert!(!state.spawn_pile_smash_debris_fx([f32::NAN, 0.0, 0.0], pile_kind));
        assert!(!state.spawn_pile_smash_debris_fx([0.0, f32::INFINITY, 0.0], pile_kind));
        assert!(state.is_empty());

        assert!(state.spawn_pile_smash_debris_fx([50.0, 20.0, 24.0], pile_kind));
        let snap = state.budget_snapshot();
        assert!(snap.burst_rings >= 1);
        assert!(snap.sparks >= 14);
        assert!(snap.combat_alpha_particles >= 8);

        let (bytes, quads) =
            build_vfx_vertices([0.0, -280.0, 140.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], &state)
                .expect("pile smash vertices");
        assert!(quads > 0 && quads <= MAX_VFX_QUADS);
        assert_all_vertex_floats_finite(&bytes);
        pile_means.push(mean_rgb(&extract_vertex_rgbs(&bytes)));
        state.step(2.0);
        assert!(state.is_empty(), "pile smash debris ({pile_kind}) must expire cleanly");
    }
    // Ice (0) is blue-cyan dominant; bone (1) is brighter ivory than rock (2); 255 falls back to rock (2).
    assert!(
        pile_means[0][2] > pile_means[0][0] * 1.5,
        "ice pile smash must be blue-cyan dominant, got {:?}",
        pile_means[0]
    );
    assert!(
        pile_means[1][0] > pile_means[2][0] + 0.3,
        "bone pile smash ({:?}) must be brighter ivory than rock ({:?})",
        pile_means[1],
        pile_means[2]
    );

    // Suicide Psycho pulsing red-orange warning sparks.
    let mut fuse = VfxState::with_preallocated_budgets();
    assert!(!fuse.spawn_suicide_psycho_fuse_fx([f32::NAN, 0.0, 0.0]));
    assert!(!fuse.spawn_suicide_psycho_fuse_fx([0.0, 0.0, f32::NEG_INFINITY]));
    assert!(fuse.is_empty());

    assert!(fuse.spawn_suicide_psycho_fuse_fx([0.0, 0.0, 72.0]));
    let f_snap = fuse.budget_snapshot();
    assert!(f_snap.burst_rings >= 1);
    assert!(f_snap.sparks >= 11);
    assert!(f_snap.combat_alpha_particles >= 4);

    let (f_bytes, f_quads) =
        build_vfx_vertices([0.0, -260.0, 120.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], &fuse)
            .expect("suicide psycho fuse vertices");
    assert!(f_quads > 0 && f_quads <= MAX_VFX_QUADS);
    assert_all_vertex_floats_finite(&f_bytes);
    let f_mean = mean_rgb(&extract_vertex_rgbs(&f_bytes));
    assert!(
        f_mean[0] > f_mean[1] * 2.0 && f_mean[0] > f_mean[2] * 5.0,
        "suicide psycho fuse must be red-orange warning dominant, got {f_mean:?}"
    );
    fuse.step(2.0);
    assert!(fuse.is_empty(), "suicide psycho fuse VFX must expire cleanly");
}

#[test]
fn wave20_spam_storm_strictly_obeys_all_pool_caps() {
    let mut state = VfxState::with_preallocated_budgets();
    let elems = [
        VfxElement::Fire,
        VfxElement::Shock,
        VfxElement::Corrosive,
        VfxElement::Slag,
        VfxElement::Explosive,
        VfxElement::Kinetic,
    ];

    for i in 0..160usize {
        let x = (i as f32) * 8.0;
        let elem = elems[i % elems.len()];
        assert!(state.spawn_phaselock_orb_fx([x, 0.0, 120.0], 1.5));
        assert!(state.spawn_converge_singularity_fx([x, 40.0, 120.0], 320.0));
        assert!(state.spawn_helios_fireball_fx([x, 80.0, 90.0], 1.2));
        assert!(state.spawn_ruin_tri_element_fx([x, 120.0, 110.0], 1.3));
        assert!(state.spawn_sweet_release_orb_fx([x, 160.0, 80.0], Some([x + 120.0, 160.0, 100.0])));
        assert!(state.spawn_cloud_kill_acid_fx([x, 200.0, 32.0], 180.0));
        assert!(state.spawn_barrel_leak_jet_fx([x, 240.0, 48.0], [1.0, 0.0, 0.3], elem));
        assert!(state.spawn_barrel_detonation_fx([x, 280.0, 48.0], 260.0, elem));
        assert!(state.spawn_pile_smash_debris_fx([x, 320.0, 24.0], (i % 3) as u8));
        assert!(state.spawn_suicide_psycho_fuse_fx([x, 360.0, 72.0]));
        assert_caps_respected(&state);
    }

    let (bytes, quads) =
        build_vfx_vertices([640.0, -480.0, 320.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], &state)
            .expect("storm build_vfx_vertices");
    let (alpha_bytes, alpha_quads) = build_combat_alpha_vfx_vertices(
        [640.0, -480.0, 320.0],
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
