    //! Lane WF4 unit tests for dynamic light GPU packing, WGSL shading constants, and frame-light merging
    //! (AI-assisted: Antigravity / Gemini 4 Neon).

    use super::*;
    use crate::lighting::{
        DEFAULT_FALLOFF_EXPONENT, MAX_FALLOFF_EXPONENT, MIN_FALLOFF_EXPONENT, TransientLightPool,
        merge_frame_dynamic_lights,
    };

    #[test]
    fn pack_dynamic_lights_packs_spot_point_falloff_and_16byte_alignment() {
        assert_eq!(GPU_LIGHT_BYTES, 64);
        assert_eq!(GPU_LIGHT_BYTES % 16, 0);
        assert_eq!(LIGHTS_BUFFER_BYTES, (16 + MAX_DYNAMIC_LIGHTS * GPU_LIGHT_BYTES) as u64);

        let lights = vec![
            DynamicLight::point("Pt.CustomFalloff", [12.0, -34.0, 56.0], [1.0, 0.5, 0.25], 2.0, 250.0)
                .with_falloff_exponent(1.5),
            DynamicLight::spot(
                "Spot.CustomFalloff",
                [100.0, 200.0, 300.0],
                [0.0, 0.0, -4.0],
                [0.2, 0.6, 1.0],
                4.0,
                500.0,
                10.0,
                30.0,
            )
            .with_falloff_exponent(3.25),
            // Out-of-bounds falloff (valid > 0, > MAX_FALLOFF_EXPONENT) is clamped cleanly during pack.
            DynamicLight::point("Pt.HighFalloff", [0.0; 3], [0.5, 0.5, 0.5], 1.0, 100.0)
                .with_falloff_exponent(99.0),
            // Too-small positive falloff clamped to MIN_FALLOFF_EXPONENT.
            DynamicLight::point("Pt.LowFalloff", [0.0; 3], [0.5, 0.5, 0.5], 0.5, 100.0)
                .with_falloff_exponent(0.01),
            // Invalid lights skipped cleanly.
            DynamicLight::point("Pt.NanFalloff", [0.0; 3], [1.0; 3], 1.0, 100.0)
                .with_falloff_exponent(f32::NAN),
            DynamicLight::point("Pt.NegRadius", [0.0; 3], [1.0; 3], 1.0, -50.0),
        ];
        let (bytes, active) = pack_dynamic_lights(&lights);
        assert_eq!(bytes.len(), LIGHTS_BUFFER_BYTES as usize);
        assert_eq!(active, 4);
        assert_eq!(u32::from_le_bytes(bytes[0..4].try_into().unwrap()), 4);

        let read_f32 = |off: usize| f32::from_le_bytes(bytes[off..off + 4].try_into().unwrap());
        // Slot 0: Spot.CustomFalloff (score = 4.0 * 500 = 2000)
        let s0 = 16;
        assert_eq!([read_f32(s0), read_f32(s0 + 4), read_f32(s0 + 8)], [100.0, 200.0, 300.0]);
        assert!((read_f32(s0 + 12) - (1.0 / 500.0)).abs() < 1e-6);
        assert!((read_f32(s0 + 16) - 0.8).abs() < 1e-5);
        assert!((read_f32(s0 + 20) - 2.4).abs() < 1e-5);
        assert!((read_f32(s0 + 24) - 4.0).abs() < 1e-5);
        assert_eq!(read_f32(s0 + 28), 1.0); // spot kind
        assert!((read_f32(s0 + 40) - (-1.0)).abs() < 1e-5); // normalized -Z direction
        let expected_cos_outer = ow_core::num::cos_f64(30.0f64 * std::f64::consts::PI / 180.0) as f32;
        let expected_cos_inner = ow_core::num::cos_f64(10.0f64 * std::f64::consts::PI / 180.0) as f32;
        assert!((read_f32(s0 + 44) - expected_cos_outer).abs() < 1e-5);
        assert!((read_f32(s0 + 48) - expected_cos_inner).abs() < 1e-5);
        assert_eq!(read_f32(s0 + 52), 3.25); // cone_params.y = falloff_exponent

        // Slot 1: Pt.CustomFalloff (score = 2.0 * 250 = 500)
        let s1 = 16 + GPU_LIGHT_BYTES;
        assert_eq!([read_f32(s1), read_f32(s1 + 4), read_f32(s1 + 8)], [12.0, -34.0, 56.0]);
        assert!((read_f32(s1 + 12) - 0.004).abs() < 1e-6);
        assert_eq!(read_f32(s1 + 28), 0.0); // point kind
        assert_eq!(read_f32(s1 + 52), 1.5); // cone_params.y = falloff_exponent

        // Slot 2: Pt.HighFalloff (clamped to MAX_FALLOFF_EXPONENT)
        let s2 = 16 + 2 * GPU_LIGHT_BYTES;
        assert_eq!(read_f32(s2 + 52), MAX_FALLOFF_EXPONENT);

        // Slot 3: Pt.LowFalloff (clamped to MIN_FALLOFF_EXPONENT)
        let s3 = 16 + 3 * GPU_LIGHT_BYTES;
        assert_eq!(read_f32(s3 + 52), MIN_FALLOFF_EXPONENT);

        // Every packed float across all active entries is finite.
        for i in 0..active {
            let base = 16 + i * GPU_LIGHT_BYTES;
            for f_idx in 0..16 {
                assert!(read_f32(base + f_idx * 4).is_finite());
            }
        }
        assert_eq!(DEFAULT_FALLOFF_EXPONENT, 2.0);
    }

    #[test]
    fn scene_wgsl_shader_defines_smooth_point_spot_attenuation_and_aligned_structs() {
        assert!(SHADER.contains("struct GpuLight"));
        assert!(SHADER.contains("struct LightBuffer"));
        assert!(SHADER.contains("array<GpuLight, 128>"));
        assert!(SHADER.contains("pos_inv_radius: vec4<f32>"));
        assert!(SHADER.contains("color_kind: vec4<f32>"));
        assert!(SHADER.contains("dir_cos_outer: vec4<f32>"));
        assert!(SHADER.contains("cone_params: vec4<f32>"));
        assert!(SHADER.contains("1.0 - clamp(norm_d_sq, 0.0, 1.0)"));
        assert!(SHADER.contains("clamp(dl.cone_params.y, 0.25, 16.0)"));
        assert!(SHADER.contains("pow(max(base_atten, 1e-6), falloff)"));
        assert!(SHADER.contains("let cos_theta = dot(l_dir, -spot_dir);"));
        assert!(SHADER.contains("spot_atten = s * s;"));
        assert!(SHADER.contains("let reflect_dir = reflect(-view_dir, shaded_n);"));
        assert!(SHADER.contains("if (inv_r > 0.0 && dist_sq > 1e-8)"));
        assert!(SHADER.contains("if (spot_dir_len > 1e-6)"));
        assert!(!SHADER.contains("rim_out"), "host-invented rim_out must be removed from BasePass SHADER");
    }

    #[test]
    fn merge_frame_dynamic_lights_integrates_cleanly_with_pack_dynamic_lights() {
        // 160 static lights scattered across the level (> MAX_DYNAMIC_LIGHTS).
        let mut static_lights = Vec::with_capacity(160);
        for i in 0..160 {
            static_lights.push(DynamicLight::point(
                format!("Map.Lamp_{i:03}"),
                [(i as f32) * 150.0, 0.0, 120.0],
                [1.0, 0.85, 0.6],
                2.0,
                400.0,
            ));
        }
        let mut pool = TransientLightPool::new();
        pool.set_phaselock_orb_light(Some([100.0, 20.0, 80.0]));
        assert!(pool.spawn_muzzle_flash([5.0, 0.0, 60.0], [1.0, 0.75, 0.25], 160.0, 0.08));
        assert!(pool.spawn_elemental_burst([60.0, -20.0, 50.0], [0.2, 1.0, 0.3], 280.0, 3.5, 0.3));
        let transient = pool.active_lights();
        assert_eq!(transient.len(), 3);

        let merged = merge_frame_dynamic_lights(&static_lights, &transient, [0.0, 0.0, 60.0], MAX_DYNAMIC_LIGHTS);
        assert_eq!(merged.len(), MAX_DYNAMIC_LIGHTS);
        // Transient combat lights occupy the first 3 priority slots.
        assert!(merged[0].path.starts_with("Transient."));
        assert!(merged[1].path.starts_with("Transient."));
        assert!(merged[2].path.starts_with("Transient."));

        // Pack into GPU uniform buffer: every merged light (<= 128) is preserved and finite.
        let (bytes, active) = pack_dynamic_lights(&merged);
        assert_eq!(active, MAX_DYNAMIC_LIGHTS);
        assert_eq!(u32::from_le_bytes(bytes[0..4].try_into().unwrap()) as usize, MAX_DYNAMIC_LIGHTS);
        let read_f32 = |off: usize| f32::from_le_bytes(bytes[off..off + 4].try_into().unwrap());
        let mut found_phaselock = false;
        let mut found_muzzle = false;
        for i in 0..active {
            let base = 16 + i * GPU_LIGHT_BYTES;
            let pos = [read_f32(base), read_f32(base + 4), read_f32(base + 8)];
            if pos == [100.0, 20.0, 80.0] {
                found_phaselock = true;
            }
            if pos == [5.0, 0.0, 60.0] {
                found_muzzle = true;
            }
            for f_idx in 0..16 {
                assert!(read_f32(base + f_idx * 4).is_finite());
            }
        }
        assert!(found_phaselock, "Phaselock orb light missing from packed GPU buffer");
        assert!(found_muzzle, "Muzzle flash light missing from packed GPU buffer");
    }
