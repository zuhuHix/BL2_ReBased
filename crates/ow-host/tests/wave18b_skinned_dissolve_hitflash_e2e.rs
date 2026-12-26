//! Wave 18B #1 E2E & WGSL validation tests for per-instance GPU procedural elemental death
//! dissolve (`set_death_dissolve`) and transient hit-flash / crit-flash (`set_hit_flash`) in
//! `ow_host::anim::gpu::SkinnedMesh`.
//!
//! AI-assisted (Antigravity / remote zuhuPC worker).

use ow_host::anim::gpu::{
    SKINNED_GLOBALS_BYTES, SkinnedMesh, bind_normals, sanitize_dissolve_params,
    sanitize_hit_flash_params, skinned_shader_wgsl,
};

#[test]
fn skinned_wgsl_passes_naga_validation_with_exact_globals_layout_and_zero_extra_bind_groups() {
    let source = skinned_shader_wgsl();
    let module = wgpu::naga::front::wgsl::parse_str(source)
        .unwrap_or_else(|err| panic!("SkinnedMesh WGSL failed Naga parse:\n{}", err.emit_to_string(source)));

    let mut validator = wgpu::naga::valid::Validator::new(
        wgpu::naga::valid::ValidationFlags::all(),
        wgpu::naga::valid::Capabilities::default(),
    );
    validator
        .validate(&module)
        .unwrap_or_else(|err| panic!("SkinnedMesh WGSL failed Naga validation:\n{}", err.emit_to_string(source)));

    // Confirm all three pipeline entry points exist with the expected stages.
    let mut has_cs = false;
    let mut has_vs = false;
    let mut has_fs = false;
    for ep in &module.entry_points {
        match (ep.name.as_str(), ep.stage) {
            ("cs_main", wgpu::naga::ShaderStage::Compute) => has_cs = true,
            ("vs_main", wgpu::naga::ShaderStage::Vertex) => has_vs = true,
            ("fs_main", wgpu::naga::ShaderStage::Fragment) => has_fs = true,
            _ => {}
        }
    }
    assert!(has_cs, "expected compute entry point cs_main");
    assert!(has_vs, "expected vertex entry point vs_main");
    assert!(has_fs, "expected fragment entry point fs_main");

    // Confirm ZERO extra bind groups: every global resource binding stays within @group(0) or @group(1).
    for (_, gv) in module.global_variables.iter() {
        if let Some(binding) = &gv.binding {
            assert!(
                binding.group <= 1,
                "unexpected bind group {} on global {:?}; Wave 18B must add zero extra bind groups",
                binding.group,
                gv.name
            );
        }
    }

    // Confirm Naga's computed `Globals` struct size and 16-byte uniform alignment match Rust `SKINNED_GLOBALS_BYTES`.
    assert_eq!(SKINNED_GLOBALS_BYTES, 416);
    assert_eq!(SKINNED_GLOBALS_BYTES % 16, 0);

    let globals_ty = module
        .types
        .iter()
        .find_map(|(_, ty)| {
            if ty.name.as_deref() == Some("Globals") {
                Some(ty)
            } else {
                None
            }
        })
        .expect("expected struct Globals in SkinnedMesh WGSL");

    match &globals_ty.inner {
        wgpu::naga::TypeInner::Struct { members, span } => {
            assert_eq!(
                u64::from(*span),
                SKINNED_GLOBALS_BYTES,
                "Naga Globals span ({span}) must match SKINNED_GLOBALS_BYTES ({SKINNED_GLOBALS_BYTES})"
            );
            assert_eq!(*span % 16, 0, "Globals struct span must be 16-byte aligned");

            let offset_of = |name: &str| -> u32 {
                members
                    .iter()
                    .find(|m| m.name.as_deref() == Some(name))
                    .unwrap_or_else(|| panic!("missing Globals member `{name}`"))
                    .offset
            };
            assert_eq!(offset_of("actor_status_tint"), 352);
            assert_eq!(offset_of("actor_fresnel_rim"), 368);
            assert_eq!(offset_of("actor_death_dissolve"), 384);
            assert_eq!(offset_of("actor_hit_flash"), 400);
        }
        other => panic!("expected Globals to be a Struct, got {other:?}"),
    }

    // Confirm identity fast-path guards exist in the WGSL fragment shader.
    assert!(
        source.contains("if (dissolve_progress > 0.001)"),
        "expected dissolve_progress > 0.001 identity guard in WGSL"
    );
    assert!(
        source.contains("if (hit_flash_alpha > 0.0)"),
        "expected hit_flash_alpha > 0.0 identity guard in WGSL"
    );
    assert!(
        source.contains("fn eval_dissolve_noise("),
        "expected deterministic procedural dissolve noise helper in WGSL"
    );
}

#[test]
fn dissolve_and_hit_flash_sanitizers_clamp_nan_inf_and_range_cleanly() {
    // Identity defaults.
    assert_eq!(sanitize_dissolve_params(0.0, [0.0, 0.0, 0.0]), [0.0; 4]);
    assert_eq!(sanitize_hit_flash_params(0.0, [0.0, 0.0, 0.0]), [0.0; 4]);

    // Elemental death-dissolve presets (orange ash, cyan electric, neon acid green, violet slag).
    let ash = sanitize_dissolve_params(0.45, [2.4, 0.65, 0.10]);
    assert_eq!(ash, [2.4, 0.65, 0.10, 0.45]);
    let shock = sanitize_dissolve_params(0.75, [0.20, 1.45, 2.40]);
    assert_eq!(shock, [0.20, 1.45, 2.40, 0.75]);
    let acid = sanitize_dissolve_params(0.30, [0.55, 2.10, 0.15]);
    assert_eq!(acid, [0.55, 2.10, 0.15, 0.30]);
    let slag = sanitize_dissolve_params(0.90, [1.40, 0.20, 2.20]);
    assert_eq!(slag, [1.40, 0.20, 2.20, 0.90]);

    // Hit-flash / crit-flash presets (white impact, gold crit).
    let white_hit = sanitize_hit_flash_params(0.65, [1.0, 1.0, 1.0]);
    assert_eq!(white_hit, [1.0, 1.0, 1.0, 0.65]);
    let gold_crit = sanitize_hit_flash_params(1.0, [1.8, 1.35, 0.35]);
    assert_eq!(gold_crit, [1.8, 1.35, 0.35, 1.0]);

    // NaN / +/-Inf / negative / overflow guards.
    assert_eq!(
        sanitize_dissolve_params(f32::NAN, [f32::NAN, f32::INFINITY, f32::NEG_INFINITY]),
        [0.0, 0.0, 0.0, 0.0]
    );
    assert_eq!(
        sanitize_dissolve_params(f32::INFINITY, [-5.0, 25.0, 0.5]),
        [0.0, 16.0, 0.5, 0.0]
    );
    assert_eq!(
        sanitize_dissolve_params(-0.25, [-1.0, -2.0, -3.0]),
        [0.0, 0.0, 0.0, 0.0]
    );
    assert_eq!(
        sanitize_dissolve_params(3.75, [0.8, 0.4, 0.2]),
        [0.8, 0.4, 0.2, 1.0]
    );

    assert_eq!(
        sanitize_hit_flash_params(f32::NAN, [f32::NEG_INFINITY, f32::NAN, f32::INFINITY]),
        [0.0, 0.0, 0.0, 0.0]
    );
    assert_eq!(
        sanitize_hit_flash_params(f32::NEG_INFINITY, [32.0, -0.5, 1.25]),
        [16.0, 0.0, 1.25, 0.0]
    );
    assert_eq!(
        sanitize_hit_flash_params(2.2, [1.0, 0.9, 0.2]),
        [1.0, 0.9, 0.2, 1.0]
    );
}

#[test]
fn skinned_mesh_dissolve_and_hit_flash_state_updates_and_uploads_cleanly() {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = pollster_block(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::LowPower,
        compatible_surface: None,
        force_fallback_adapter: false,
        ..Default::default()
    }))
    .or_else(|_| {
        pollster_block(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: None,
            force_fallback_adapter: true,
            ..Default::default()
        }))
    });
    let Ok(adapter) = adapter else {
        // Pure CPU environments without any Vulkan/GL/software adapter still pass Naga & sanitizer tests above.
        return;
    };
    let Ok((device, queue)) = pollster_block(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("wave18b dissolve test device"),
        ..Default::default()
    })) else {
        return;
    };

    let bones = vec![ow_assets::skeletal::Bone::new(
        "Root",
        None,
        ow_assets::skeletal::BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0; 3]),
    )];
    let vertices = vec![
        ow_assets::skeletal::SkinVertex::new(
            [-10.0, 0.0, -10.0],
            [0.0, 0.0],
            0,
            vec![ow_assets::skeletal::Influence::new(0, 1.0)],
        ),
        ow_assets::skeletal::SkinVertex::new(
            [10.0, 0.0, -10.0],
            [1.0, 0.0],
            1,
            vec![ow_assets::skeletal::Influence::new(0, 1.0)],
        ),
        ow_assets::skeletal::SkinVertex::new(
            [0.0, 0.0, 10.0],
            [0.5, 1.0],
            2,
            vec![ow_assets::skeletal::Influence::new(0, 1.0)],
        ),
    ];
    let sections = vec![ow_assets::skeletal::SkinSection::new(0, 0, 1)];
    let mesh = ow_assets::skeletal::SkeletalMesh::new(
        bones,
        vertices,
        vec![0, 1, 2],
        sections,
        vec!["Mat0".into()],
    );
    let normals = bind_normals(&mesh);

    let mut skinned = SkinnedMesh::new(&device, wgpu::TextureFormat::Rgba8UnormSrgb, &mesh, &normals)
        .expect("SkinnedMesh::new should compile Wave 18B shader and allocate 416-byte Globals");

    // Identity defaults on construction.
    assert_eq!(skinned.death_dissolve(), [0.0; 4]);
    assert_eq!(skinned.hit_flash(), [0.0; 4]);

    // Set elemental death dissolve & crit hit-flash, then upload via `set_view`.
    skinned.set_death_dissolve(0.55, [2.4, 0.65, 0.10]);
    assert_eq!(skinned.death_dissolve(), [2.4, 0.65, 0.10, 0.55]);

    skinned.set_hit_flash(0.85, [1.6, 1.25, 0.35]);
    assert_eq!(skinned.hit_flash(), [1.6, 1.25, 0.35, 0.85]);

    let lighting = ow_host::render::Lighting::viewer();
    let vp = ow_host::frame::Mat4::IDENTITY;
    skinned.set_view(&queue, &vp, &lighting);

    // Non-finite inputs clamp safely without panicking and upload cleanly.
    skinned.set_death_dissolve(f32::NAN, [f32::INFINITY, -3.0, 20.0]);
    assert_eq!(skinned.death_dissolve(), [0.0, 0.0, 16.0, 0.0]);

    skinned.set_hit_flash(4.0, [f32::NEG_INFINITY, 0.5, f32::NAN]);
    assert_eq!(skinned.hit_flash(), [0.0, 0.5, 0.0, 1.0]);

    skinned.set_view(&queue, &vp, &lighting);

    // Reset back to identity neutral.
    skinned.set_death_dissolve(0.0, [0.0; 3]);
    skinned.set_hit_flash(0.0, [0.0; 3]);
    assert_eq!(skinned.death_dissolve(), [0.0; 4]);
    assert_eq!(skinned.hit_flash(), [0.0; 4]);
    skinned.set_view(&queue, &vp, &lighting);
}

fn pollster_block<F: std::future::Future>(fut: F) -> F::Output {
    use std::pin::pin;
    use std::task::{Context, Poll, Waker};

    let waker = Waker::noop();
    let mut cx = Context::from_waker(waker);
    let mut fut = pin!(fut);
    loop {
        if let Poll::Ready(out) = fut.as_mut().poll(&mut cx) {
            return out;
        }
        std::thread::yield_now();
    }
}
