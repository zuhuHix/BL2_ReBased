//! Wave 18B #2 E2E tests: Borderlands 2 rarity-differentiated loot beam spectacle,
//! WGSL validation for `LOOT_BEAM_FX_SHADER`, and deterministic finite-guarded hover/spin
//! pickup polish (`pickup_hover_spin_offset`).
//!
//! Synthetic fixtures only (`AGENTS.md` rule 9). All host beam ratios, heights, alphas,
//! shimmer/pulse frequencies, and hover/spin amplitudes are **UNVERIFIED** host calibrations.
//! AI-assisted (Antigravity / remote zuhuPC worker).

use std::sync::{Arc, Mutex};

use ow_host::frame::Mat4;
use ow_host::gear_visuals::{GearSlotKind, GearVisualSpec};
use ow_host::loadout::{GestaltParts, LoadoutSlot, WeaponFamily};
use ow_host::loot::{
    LOOT_BEAM_COLOR_AMMO, LOOT_BEAM_COLOR_CASH, LOOT_BEAM_COLOR_COMMON, LOOT_BEAM_COLOR_ERIDIUM,
    LOOT_BEAM_COLOR_ETECH, LOOT_BEAM_COLOR_HEALTH, LOOT_BEAM_COLOR_LEGENDARY,
    LOOT_BEAM_COLOR_PEARLESCENT, LOOT_BEAM_COLOR_RARE, LOOT_BEAM_COLOR_SERAPH,
    LOOT_BEAM_COLOR_UNCOMMON, LOOT_BEAM_COLOR_VERY_RARE, LootBeamVisual, LootPickup3dKind,
    LootPickup3dVisual, LootPickupKind, LootWorldState,
};
use ow_host::loot_meshes::{
    LOOT_BEAM_FX_SHADER, LootBeamRarityTier, WorldPickupMeshLayer,
    classify_pickup_beam_fx_profile, eval_loot_beam_base_pool_mask, eval_loot_beam_crown_mask,
    eval_loot_beam_spire_mask, pickup_hover_spin_offset,
};
use ow_host::render::{DEPTH_FORMAT, Lighting};
use ow_host::weapon::WeaponStats;

fn synthetic_weapon_kind(rarity: &str) -> LootPickup3dKind {
    LootPickup3dKind::Weapon {
        slot: Box::new(LoadoutSlot::new(
            format!("Synth {rarity} Rifle"),
            "SynthVladof",
            WeaponFamily::AssaultRifle,
            rarity,
            12,
            WeaponStats::new(42.0, 0.12, Some(1.0), Some(4200.0)),
            GestaltParts::default(),
        )),
    }
}

fn synthetic_beam(label: &str, color_rgb: [f32; 3]) -> LootBeamVisual {
    let mut world = LootWorldState::empty();
    world.spawn_pickup([120.0, -40.0, 24.0], LootPickupKind::Cash { amount: 10 }, None);
    let mut beam = world.loot_beams()[0].clone();
    beam.position = [120.0, -40.0, 24.0];
    beam.color_rgb = color_rgb;
    beam.height = 120.0;
    beam.radius = 3.2;
    beam.rarity_label = label.to_string();
    beam
}

fn synthetic_pickup_visual(
    id: u64,
    position: [f32; 3],
    kind: LootPickup3dKind,
    beam: Option<LootBeamVisual>,
) -> LootPickup3dVisual {
    let mut world = LootWorldState::empty();
    world.spawn_pickup(position, LootPickupKind::Cash { amount: 10 }, None);
    let mut vis = world.pickup_3d_visuals()[0].clone();
    vis.id = id;
    vis.position = position;
    vis.yaw_deg = 0.0;
    vis.pitch_deg = 0.0;
    vis.orientation = None;
    vis.scale = 1.0;
    vis.kind = kind;
    vis.beam = beam;
    vis
}

fn headless_wgpu_device() -> Option<(wgpu::Device, wgpu::Queue, Arc<Mutex<Vec<String>>>)> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = pollster_block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::LowPower,
        compatible_surface: None,
        force_fallback_adapter: false,
        ..Default::default()
    }))
    .ok()
    .or_else(|| {
        pollster_block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: None,
            force_fallback_adapter: true,
            ..Default::default()
        }))
        .ok()
    })?;
    let (device, queue) =
        pollster_block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()?;
    let errors: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let errors_cb = Arc::clone(&errors);
    device.on_uncaptured_error(Arc::new(move |err| {
        if let Ok(mut list) = errors_cb.lock() {
            list.push(format!("{err}"));
        }
    }));
    Some((device, queue, errors))
}

/// Minimal single-future executor so this integration test requires zero extra dev-dependencies.
fn pollster_block_on<F: std::future::Future>(fut: F) -> F::Output {
    use std::task::{Context, Poll, Wake, Waker};

    struct NoopWake;
    impl Wake for NoopWake {
        fn wake(self: Arc<Self>) {}
    }

    let waker = Waker::from(Arc::new(NoopWake));
    let mut cx = Context::from_waker(&waker);
    let mut fut = std::pin::pin!(fut);
    loop {
        if let Poll::Ready(v) = fut.as_mut().poll(&mut cx) {
            return v;
        }
        std::thread::yield_now();
    }
}

#[test]
fn rarity_spectacle_progresses_monotonically_from_common_to_pearlescent() {
    let tiers: [(&str, [f32; 3], LootBeamRarityTier); 8] = [
        ("Common", LOOT_BEAM_COLOR_COMMON, LootBeamRarityTier::Common),
        ("Uncommon", LOOT_BEAM_COLOR_UNCOMMON, LootBeamRarityTier::Uncommon),
        ("Rare", LOOT_BEAM_COLOR_RARE, LootBeamRarityTier::Rare),
        ("Epic", LOOT_BEAM_COLOR_VERY_RARE, LootBeamRarityTier::Epic),
        ("E-Tech", LOOT_BEAM_COLOR_ETECH, LootBeamRarityTier::ETech),
        ("Legendary", LOOT_BEAM_COLOR_LEGENDARY, LootBeamRarityTier::Legendary),
        ("Seraph", LOOT_BEAM_COLOR_SERAPH, LootBeamRarityTier::Seraph),
        ("Pearlescent", LOOT_BEAM_COLOR_PEARLESCENT, LootBeamRarityTier::Pearlescent),
    ];

    let mut profiles = Vec::with_capacity(tiers.len());
    for (label, color, expected_tier) in tiers {
        let kind = synthetic_weapon_kind(label);
        let beam = synthetic_beam(label, color);
        let prof = classify_pickup_beam_fx_profile(&kind, &beam);
        assert_eq!(prof.rarity_tier, expected_tier, "tier mismatch for {label}");
        assert!(prof.height_scale.is_finite() && prof.height_scale > 0.0);
        assert!(prof.base_pool_radius_uu.is_finite() && prof.base_pool_radius_uu <= 6.0);
        assert!(prof.spire_half_width_uu.is_finite() && prof.spire_half_width_uu <= 3.0);
        assert!(prof.base_pool_alpha.is_finite() && prof.base_pool_alpha <= 0.50);
        assert!(prof.spire_alpha.is_finite() && prof.spire_alpha <= 1.0);
        assert!(prof.shimmer_intensity.is_finite() && prof.shimmer_intensity >= 0.0);
        assert!(prof.pulse_freq_hz.is_finite() && prof.pulse_freq_hz >= 0.0);
        profiles.push((label, prof));
    }

    // Check restrained Common vs electric Legendary/Seraph/Pearlescent calibration ranges (UNVERIFIED).
    let common = profiles[0].1;
    assert!((0.70..=0.85).contains(&common.height_scale));
    assert!((0.50..=0.64).contains(&common.spire_alpha));
    assert!(!common.emit_top_sparkle && !common.crown_double_glint);

    for &(label, prof) in &profiles[5..] {
        assert!(
            (1.45..=1.60).contains(&prof.height_scale),
            "{label} height_scale should sit in iconic 1.45..=1.60 beacon range: {:?}",
            prof.height_scale
        );
        assert!(prof.emit_top_sparkle, "{label} must emit top crown sparkle");
        assert!(prof.crown_double_glint, "{label} must enable double-glint crown");
    }

    // Strict monotonic progression across all 8 rarity tiers.
    for pair in profiles.windows(2) {
        let (lo_name, lo) = pair[0];
        let (hi_name, hi) = pair[1];
        assert!(
            lo.rarity_tier < hi.rarity_tier,
            "tier order: {lo_name} vs {hi_name}"
        );
        assert!(
            lo.height_scale < hi.height_scale,
            "height_scale must increase strictly: {lo_name}={} vs {hi_name}={}",
            lo.height_scale,
            hi.height_scale
        );
        assert!(
            lo.spire_alpha < hi.spire_alpha,
            "spire_alpha must increase strictly: {lo_name}={} vs {hi_name}={}",
            lo.spire_alpha,
            hi.spire_alpha
        );
        assert!(
            lo.base_pool_alpha < hi.base_pool_alpha,
            "base_pool_alpha must increase strictly: {lo_name}={} vs {hi_name}={}",
            lo.base_pool_alpha,
            hi.base_pool_alpha
        );
        assert!(
            lo.base_pool_radius_uu < hi.base_pool_radius_uu,
            "base_pool_radius_uu must increase strictly: {lo_name}={} vs {hi_name}={}",
            lo.base_pool_radius_uu,
            hi.base_pool_radius_uu
        );
        assert!(
            lo.spire_half_width_uu < hi.spire_half_width_uu,
            "spire_half_width_uu must increase strictly: {lo_name}={} vs {hi_name}={}",
            lo.spire_half_width_uu,
            hi.spire_half_width_uu
        );
        assert!(
            lo.shimmer_intensity < hi.shimmer_intensity,
            "shimmer_intensity must increase strictly: {lo_name}={} vs {hi_name}={}",
            lo.shimmer_intensity,
            hi.shimmer_intensity
        );
        assert!(
            lo.pulse_freq_hz < hi.pulse_freq_hz,
            "pulse_freq_hz must increase strictly: {lo_name}={} vs {hi_name}={}",
            lo.pulse_freq_hz,
            hi.pulse_freq_hz
        );
    }

    // Color aliases & Gear pickups match canonical rarity tiers; blank label falls back to weapon slot rarity.
    let aliases = [
        ("White", LootBeamRarityTier::Common),
        ("Green", LootBeamRarityTier::Uncommon),
        ("Blue", LootBeamRarityTier::Rare),
        ("Purple", LootBeamRarityTier::Epic),
        ("VeryRare", LootBeamRarityTier::Epic),
        ("Magenta", LootBeamRarityTier::ETech),
        ("Orange", LootBeamRarityTier::Legendary),
        ("Pink", LootBeamRarityTier::Seraph),
        ("Cyan", LootBeamRarityTier::Pearlescent),
    ];
    for (alias, expected) in aliases {
        let gear_kind = LootPickup3dKind::Gear {
            kind: GearSlotKind::Shield,
            spec: GearVisualSpec::cash_pickup(),
            rarity_color: LOOT_BEAM_COLOR_LEGENDARY,
        };
        let prof = classify_pickup_beam_fx_profile(&gear_kind, &synthetic_beam(alias, LOOT_BEAM_COLOR_LEGENDARY));
        assert_eq!(prof.rarity_tier, expected, "alias {alias} mismatch");
    }
    let fallback_wep = synthetic_weapon_kind("Legendary");
    let blank_label_prof = classify_pickup_beam_fx_profile(&fallback_wep, &synthetic_beam("  ", LOOT_BEAM_COLOR_LEGENDARY));
    assert_eq!(blank_label_prof.rarity_tier, LootBeamRarityTier::Legendary);
    assert!(blank_label_prof.crown_double_glint);
}

#[test]
fn currency_eridium_health_and_ammo_profiles_are_distinct_and_crisp() {
    let static_kind = |spec: GearVisualSpec, col: [f32; 3]| LootPickup3dKind::StaticPickup {
        spec,
        rarity_color: col,
    };

    let eridium = classify_pickup_beam_fx_profile(
        &static_kind(GearVisualSpec::eridium_bar(), LOOT_BEAM_COLOR_ERIDIUM),
        &synthetic_beam("Eridium", LOOT_BEAM_COLOR_ERIDIUM),
    );
    let health = classify_pickup_beam_fx_profile(
        &static_kind(GearVisualSpec::health_vial(), LOOT_BEAM_COLOR_HEALTH),
        &synthetic_beam("Health", LOOT_BEAM_COLOR_HEALTH),
    );
    let cash = classify_pickup_beam_fx_profile(
        &static_kind(GearVisualSpec::cash_pickup(), LOOT_BEAM_COLOR_CASH),
        &synthetic_beam("Cash", LOOT_BEAM_COLOR_CASH),
    );
    let ammo = classify_pickup_beam_fx_profile(
        &static_kind(GearVisualSpec::ammo_pickup(WeaponFamily::Pistol, false), LOOT_BEAM_COLOR_AMMO),
        &synthetic_beam("Ammo", LOOT_BEAM_COLOR_AMMO),
    );

    // Eridium: purple-violet shimmer + top sparkle.
    assert_eq!(eridium.rarity_tier, LootBeamRarityTier::Eridium);
    assert!(eridium.emit_top_sparkle);
    assert!(eridium.shimmer_intensity > cash.shimmer_intensity);
    assert!(eridium.spire_alpha > health.spire_alpha);

    // Health: crimson pulse rhythm faster than cash/ammo.
    assert!(!health.emit_top_sparkle);
    assert!(health.pulse_freq_hz > cash.pulse_freq_hz);
    assert!(health.spire_alpha > cash.spire_alpha);

    // Cash: crisp green-gold glint brighter/shimmerier than ammo.
    assert!(!cash.emit_top_sparkle);
    assert!(cash.shimmer_intensity > ammo.shimmer_intensity);
    assert!(cash.pulse_freq_hz > ammo.pulse_freq_hz);
    assert!(cash.spire_alpha > ammo.spire_alpha);

    // Ammo: restrained steady shaft.
    assert!(!ammo.emit_top_sparkle);
    assert_eq!(ammo.pulse_freq_hz, 0.0);
}

#[test]
fn hover_spin_offset_and_masks_are_deterministic_and_guard_nan_and_inf() {
    let eridium = LootPickup3dKind::StaticPickup {
        spec: GearVisualSpec::eridium_bar(),
        rarity_color: LOOT_BEAM_COLOR_ERIDIUM,
    };
    let health = LootPickup3dKind::StaticPickup {
        spec: GearVisualSpec::health_vial(),
        rarity_color: LOOT_BEAM_COLOR_HEALTH,
    };
    let cash = LootPickup3dKind::StaticPickup {
        spec: GearVisualSpec::cash_pickup(),
        rarity_color: LOOT_BEAM_COLOR_CASH,
    };
    let ammo = LootPickup3dKind::StaticPickup {
        spec: GearVisualSpec::ammo_pickup(WeaponFamily::Shotgun, false),
        rarity_color: LOOT_BEAM_COLOR_AMMO,
    };
    let weapon = synthetic_weapon_kind("Legendary");
    let gear = LootPickup3dKind::Gear {
        kind: GearSlotKind::Shield,
        spec: GearVisualSpec::cash_pickup(),
        rarity_color: LOOT_BEAM_COLOR_RARE,
    };

    // Weapons and Gear remain grounded (zero hover/spin).
    for kind in [&weapon, &gear] {
        let off = pickup_hover_spin_offset(kind, 3.25, 99);
        assert_eq!(off.hover_z_uu, 0.0);
        assert_eq!(off.spin_yaw_deg, 0.0);
    }

    // Small pickups produce bounded, finite, deterministic hover/spin offsets.
    for kind in [&eridium, &health, &cash, &ammo] {
        let a = pickup_hover_spin_offset(kind, 1.75, 42);
        let b = pickup_hover_spin_offset(kind, 1.75, 42);
        assert_eq!(a, b, "hover/spin must be deterministic");
        assert!(a.hover_z_uu.is_finite() && a.hover_z_uu >= 0.0 && a.hover_z_uu <= 3.0);
        assert!(a.spin_yaw_deg.is_finite() && (0.0..360.0).contains(&a.spin_yaw_deg));

        // Non-finite time inputs sanitize cleanly to zero.
        for bad_t in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let safe = pickup_hover_spin_offset(kind, bad_t, 42);
            assert_eq!(safe.hover_z_uu, 0.0);
            assert_eq!(safe.spin_yaw_deg, 0.0);
        }

        // Negative and very large finite timestamps stay finite and bounded.
        for extreme_t in [-123.45_f32, 0.0, 1_000_000.0, 1e9_f32] {
            let ext = pickup_hover_spin_offset(kind, extreme_t, 777);
            assert!(ext.hover_z_uu.is_finite() && ext.hover_z_uu >= 0.0);
            assert!(ext.spin_yaw_deg.is_finite() && (0.0..360.0).contains(&ext.spin_yaw_deg));
        }
    }

    // Distinct phase seeds desync hover/spin across sibling pickups.
    let e_seed1 = pickup_hover_spin_offset(&eridium, 0.5, 1);
    let e_seed2 = pickup_hover_spin_offset(&eridium, 0.5, 197);
    assert_ne!(e_seed1, e_seed2);

    // Double-glint crown mask boosts diagonal rays over single 4-point diamond and sanitizes NaN/Inf.
    let diag_single = eval_loot_beam_crown_mask(0.28, 0.28, false);
    let diag_double = eval_loot_beam_crown_mask(0.28, 0.28, true);
    assert!(
        diag_double > diag_single,
        "double-glint crown must brighten diagonal rays: single={diag_single} double={diag_double}"
    );
    assert_eq!(eval_loot_beam_crown_mask(f32::NAN, 0.0, true), 0.0);
    assert_eq!(eval_loot_beam_crown_mask(0.0, f32::INFINITY, true), 0.0);
    assert_eq!(eval_loot_beam_crown_mask(1.0, 0.0, true), 0.0);
    assert_eq!(eval_loot_beam_spire_mask(f32::NAN, f32::INFINITY), 0.0);
    assert_eq!(eval_loot_beam_base_pool_mask(f32::NEG_INFINITY, f32::NAN), 0.0);

    // WorldPickupMeshLayer clock setter sanitizes NaN/Inf and wraps huge values.
    let mut layer = WorldPickupMeshLayer::new();
    layer.set_beam_fx_elapsed_s(f32::NAN);
    assert_eq!(layer.beam_fx_elapsed_s(), 0.0);
    layer.set_beam_fx_elapsed_s(f32::INFINITY);
    assert_eq!(layer.beam_fx_elapsed_s(), 0.0);
    layer.set_beam_fx_elapsed_s(3605.5);
    assert!((layer.beam_fx_elapsed_s() - 5.5).abs() < 1e-3);
}

#[test]
fn loot_beam_fx_wgsl_shader_guards_pow_and_compiles_cleanly_in_wgpu() {
    // 1. Static WGSL invariant: every pow() guards its base with max(..., 1e-6).
    let pow_chunks: Vec<&str> = LOOT_BEAM_FX_SHADER.split("pow(").skip(1).collect();
    assert!(!pow_chunks.is_empty(), "expected pow() calls in LOOT_BEAM_FX_SHADER");
    for (idx, chunk) in pow_chunks.iter().enumerate() {
        assert!(
            chunk.starts_with("max(") && chunk.contains("1e-6"),
            "LOOT_BEAM_FX_SHADER pow() #{idx} must guard base with max(..., 1e-6): {chunk:?}"
        );
    }

    // 2. Real headless wgpu/Naga shader compilation + pipeline execution across rarity tiers.
    let Some((device, queue, errors)) = headless_wgpu_device() else {
        return;
    };
    let _module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("wave18b loot beam fx wgsl validation"),
        source: wgpu::ShaderSource::Wgsl(LOOT_BEAM_FX_SHADER.into()),
    });

    let mut layer = WorldPickupMeshLayer::new();
    layer.set_beam_fx_elapsed_s(4.25);
    let fmt = wgpu::TextureFormat::Rgba16Float;
    let color_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("wave18b beam color"),
        size: wgpu::Extent3d {
            width: 32,
            height: 32,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: fmt,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("wave18b beam depth"),
        size: wgpu::Extent3d {
            width: 32,
            height: 32,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: DEPTH_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let color_view = color_tex.create_view(&Default::default());
    let depth_view = depth_tex.create_view(&Default::default());

    // Legendary (18 verts: base + spire + double-glint crown) + Common (12 verts: base + spire)
    // + Eridium (18 verts: base + spire + 4-point sparkle) = 48 verts total.
    let pickups = [
        synthetic_pickup_visual(
            1,
            [120.0, 0.0, 20.0],
            synthetic_weapon_kind("Legendary"),
            Some(synthetic_beam("Legendary", LOOT_BEAM_COLOR_LEGENDARY)),
        ),
        synthetic_pickup_visual(
            2,
            [140.0, 20.0, 20.0],
            synthetic_weapon_kind("Common"),
            Some(synthetic_beam("Common", LOOT_BEAM_COLOR_COMMON)),
        ),
        synthetic_pickup_visual(
            3,
            [160.0, -20.0, 20.0],
            LootPickup3dKind::StaticPickup {
                spec: GearVisualSpec::eridium_bar(),
                rarity_color: LOOT_BEAM_COLOR_ERIDIUM,
            },
            Some(synthetic_beam("Eridium", LOOT_BEAM_COLOR_ERIDIUM)),
        ),
    ];

    let mut enc = device.create_command_encoder(&Default::default());
    layer.prepare_nonblocking(
        &device,
        &queue,
        &mut enc,
        fmt,
        None,
        &Mat4::IDENTITY,
        [0.0, 0.0, 40.0],
        &Lighting::viewer(),
        &pickups,
    );
    assert_eq!(layer.last_beam_fx_vertex_count(), 48);
    {
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("wave18b beam render pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &color_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &depth_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        layer.draw(&mut pass);
    }
    queue.submit([enc.finish()]);
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    assert!(
        errors.lock().map(|e| e.is_empty()).unwrap_or(false),
        "expected zero wgpu validation errors, got: {:?}",
        errors.lock()
    );
}
